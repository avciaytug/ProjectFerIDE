//! Ekran üstü katman: ajan bilgisayarı kullanırken ekranın üstünde ne yaptığını söyleyen panel ("Durdur" düğmesiyle)
//! ve hedefi gösteren daireler. Katman tıklamaları geçirir ve ekran görüntülerine girmez. Esc'e iki kez basmak ya da
//! paneldeki "Durdur"a tıklamak ajanı durdurur; kullanıcının fare/klavye kullanması algılanır (ajan bekler).
//!
//! Kendi iş parçacığında, Windows mesaj döngüsüyle çalışır; düşük düzey fare/klavye kancaları yalnızca katman
//! görünürken takılıdır.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};
use std::time::Instant;

use tokio_util::sync::CancellationToken;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

#[derive(Clone, Debug)]
pub struct Mark {
    pub x: i32,
    pub y: i32,
    pub r: i32,
    pub label: String,
}

struct Shared {
    status: Mutex<String>,
    marks: Mutex<Vec<Mark>>,
    cancel: Mutex<Option<CancellationToken>>,
    busy: AtomicBool,
    last_agent: AtomicU64,
    hold_until: AtomicU64,
    user: AtomicU64,
    esc: AtomicU64,
    hwnd: AtomicIsize,
    visible: AtomicBool,
    swallow_up: AtomicBool,
    /// "Durdur" düğmesinin ekrandaki yeri.
    button: Mutex<(i32, i32, i32, i32)>,
}

static SH: OnceLock<Shared> = OnceLock::new();
static START: Once = Once::new();
static T0: OnceLock<Instant> = OnceLock::new();
static KB_HOOK: AtomicIsize = AtomicIsize::new(0);
static MS_HOOK: AtomicIsize = AtomicIsize::new(0);

const WM_REFRESH: u32 = wm::WM_APP + 1;
const KEY: u32 = 0x00FF_00FF; // saydam renk (magenta)
const ORANGE: u32 = rgb(255, 138, 0);
const DARK: u32 = rgb(24, 24, 27);
const RED: u32 = rgb(220, 38, 38);
const WHITE: u32 = rgb(255, 255, 255);

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

pub fn now_ms() -> u64 {
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

fn sh() -> &'static Shared {
    let s = SH.get_or_init(|| Shared {
        status: Mutex::new(String::new()),
        marks: Mutex::new(vec![]),
        cancel: Mutex::new(None),
        busy: AtomicBool::new(false),
        last_agent: AtomicU64::new(0),
        hold_until: AtomicU64::new(0),
        user: AtomicU64::new(0),
        esc: AtomicU64::new(0),
        hwnd: AtomicIsize::new(0),
        visible: AtomicBool::new(false),
        swallow_up: AtomicBool::new(false),
        button: Mutex::new((0, 0, 0, 0)),
    });
    START.call_once(|| {
        let _ = std::thread::Builder::new().name("feride-overlay".into()).spawn(run);
    });
    s
}

fn refresh() {
    let h = sh().hwnd.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            wm::PostMessageW(h as HWND, WM_REFRESH, 0, 0);
        }
    }
}

/// Ajan bir işleme başlıyor: katmanı göster, durdurma ajanın bu görevini iptal etsin.
pub fn begin(status: &str, cancel: &CancellationToken) {
    let s = sh();
    *s.status.lock().unwrap() = status.to_string();
    *s.cancel.lock().unwrap() = Some(cancel.clone());
    s.marks.lock().unwrap().clear();
    s.busy.store(true, Ordering::SeqCst);
    s.last_agent.store(now_ms(), Ordering::SeqCst);
    refresh();
}

pub fn set_status(status: &str) {
    *sh().status.lock().unwrap() = status.to_string();
    refresh();
}

pub fn set_marks(marks: Vec<Mark>) {
    *sh().marks.lock().unwrap() = marks;
    refresh();
}

/// İşlem bitti; katman birkaç saniye sonra kendiliğinden kaybolur (`hold_ms`: işaretler en az bu kadar kalsın).
pub fn end(hold_ms: u64) {
    let s = sh();
    s.busy.store(false, Ordering::SeqCst);
    s.last_agent.store(now_ms(), Ordering::SeqCst);
    s.hold_until.store(now_ms() + hold_ms, Ordering::SeqCst);
    refresh();
}

/// Panel şu an ekranda mı? (Ajan hiç bilgisayar kullanmadıysa katmanı başlatmaz.)
pub fn visible() -> bool {
    SH.get().is_some_and(|s| s.visible.load(Ordering::SeqCst))
}

/// Kullanıcının fareyi ya da klavyeyi en son kullandığı an (`now_ms` ölçeğinde; hiç kullanmadıysa 0).
pub fn last_user() -> u64 {
    sh().user.load(Ordering::SeqCst)
}

fn stop() {
    let s = sh();
    if let Some(t) = s.cancel.lock().unwrap().take() {
        t.cancel();
    }
    *s.status.lock().unwrap() = "Durduruldu".into();
    s.marks.lock().unwrap().clear();
    s.busy.store(false, Ordering::SeqCst);
    s.hold_until.store(now_ms() + 1500, Ordering::SeqCst);
    refresh();
}

unsafe extern "system" fn kb_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = &*(lp as *const wm::KBDLLHOOKSTRUCT);
        let down = wp == wm::WM_KEYDOWN as WPARAM || wp == wm::WM_SYSKEYDOWN as WPARAM;
        if down && k.flags & wm::LLKHF_INJECTED == 0 {
            let s = sh();
            let now = now_ms();
            if k.vkCode == 0x1B {
                if now.saturating_sub(s.esc.load(Ordering::SeqCst)) < 700 {
                    stop();
                }
                s.esc.store(now, Ordering::SeqCst);
            } else {
                s.user.store(now, Ordering::SeqCst);
            }
        }
    }
    wm::CallNextHookEx(null_mut(), code, wp, lp)
}

unsafe extern "system" fn ms_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let m = &*(lp as *const wm::MSLLHOOKSTRUCT);
        if m.flags & wm::LLMHF_INJECTED == 0 {
            let s = sh();
            s.user.store(now_ms(), Ordering::SeqCst);
            let (l, t, r, b) = *s.button.lock().unwrap();
            let on_button = s.visible.load(Ordering::SeqCst) && m.pt.x >= l && m.pt.x < r && m.pt.y >= t && m.pt.y < b;
            if wp == wm::WM_LBUTTONDOWN as WPARAM && on_button {
                s.swallow_up.store(true, Ordering::SeqCst);
                stop();
                return 1;
            }
            if wp == wm::WM_LBUTTONUP as WPARAM && s.swallow_up.swap(false, Ordering::SeqCst) {
                return 1;
            }
        }
    }
    wm::CallNextHookEx(null_mut(), code, wp, lp)
}

fn virtual_screen() -> (i32, i32, i32, i32) {
    unsafe {
        (
            wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN),
            wm::GetSystemMetrics(wm::SM_YVIRTUALSCREEN),
            wm::GetSystemMetrics(wm::SM_CXVIRTUALSCREEN),
            wm::GetSystemMetrics(wm::SM_CYVIRTUALSCREEN),
        )
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn run() {
    super::win::dpi_aware();
    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls = wide("FerIDEBilgisayarKatmani");
        let mut wc: wm::WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<wm::WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = hinst;
        wc.lpszClassName = cls.as_ptr();
        wm::RegisterClassExW(&wc);
        let (vx, vy, vw, vh) = virtual_screen();
        let title = wide("FerIDE");
        let ex = wm::WS_EX_LAYERED | wm::WS_EX_TRANSPARENT | wm::WS_EX_TOPMOST | wm::WS_EX_TOOLWINDOW | wm::WS_EX_NOACTIVATE;
        let hwnd = wm::CreateWindowExW(ex, cls.as_ptr(), title.as_ptr(), wm::WS_POPUP, vx, vy, vw, vh, null_mut(), null_mut(), hinst, null());
        if hwnd.is_null() {
            return;
        }
        wm::SetLayeredWindowAttributes(hwnd, KEY, 255, wm::LWA_COLORKEY);
        // Ajanın ekran görüntülerine girmesin (Windows 10 2004 ve sonrası).
        wm::SetWindowDisplayAffinity(hwnd, wm::WDA_EXCLUDEFROMCAPTURE);
        sh().hwnd.store(hwnd as isize, Ordering::SeqCst);
        wm::SetTimer(hwnd, 1, 250, None);
        let mut msg: wm::MSG = std::mem::zeroed();
        while wm::GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            wm::TranslateMessage(&msg);
            wm::DispatchMessageW(&msg);
        }
    }
}

unsafe fn show(hwnd: HWND) {
    let s = sh();
    let (vx, vy, vw, vh) = virtual_screen();
    wm::SetWindowPos(hwnd, wm::HWND_TOPMOST, vx, vy, vw, vh, wm::SWP_NOACTIVATE | wm::SWP_SHOWWINDOW);
    if !s.visible.swap(true, Ordering::SeqCst) {
        let hinst = GetModuleHandleW(null());
        KB_HOOK.store(wm::SetWindowsHookExW(wm::WH_KEYBOARD_LL, Some(kb_proc), hinst, 0) as isize, Ordering::SeqCst);
        MS_HOOK.store(wm::SetWindowsHookExW(wm::WH_MOUSE_LL, Some(ms_proc), hinst, 0) as isize, Ordering::SeqCst);
    }
    gdi::InvalidateRect(hwnd, null(), 1);
}

unsafe fn hide(hwnd: HWND) {
    let s = sh();
    if s.visible.swap(false, Ordering::SeqCst) {
        for h in [&KB_HOOK, &MS_HOOK] {
            let v = h.swap(0, Ordering::SeqCst);
            if v != 0 {
                wm::UnhookWindowsHookEx(v as wm::HHOOK);
            }
        }
        *s.button.lock().unwrap() = (0, 0, 0, 0);
        s.marks.lock().unwrap().clear();
        wm::ShowWindow(hwnd, wm::SW_HIDE);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let s = sh();
    match msg {
        WM_REFRESH => {
            if s.busy.load(Ordering::SeqCst) || now_ms() < s.hold_until.load(Ordering::SeqCst) || now_ms() < s.last_agent.load(Ordering::SeqCst) + 4000 {
                show(hwnd);
            }
            0
        }
        wm::WM_TIMER => {
            let idle = !s.busy.load(Ordering::SeqCst)
                && now_ms() > s.hold_until.load(Ordering::SeqCst)
                && now_ms() > s.last_agent.load(Ordering::SeqCst) + 4000;
            if s.visible.load(Ordering::SeqCst) && idle {
                hide(hwnd);
            }
            0
        }
        wm::WM_PAINT => {
            paint(hwnd);
            0
        }
        _ => wm::DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn fill(hdc: gdi::HDC, r: &RECT, color: u32) {
    let b = gdi::CreateSolidBrush(color);
    gdi::FillRect(hdc, r, b);
    gdi::DeleteObject(b);
}

unsafe fn round(hdc: gdi::HDC, r: &RECT, color: u32, radius: i32) {
    let b = gdi::CreateSolidBrush(color);
    let ob = gdi::SelectObject(hdc, b);
    let op = gdi::SelectObject(hdc, gdi::GetStockObject(gdi::NULL_PEN));
    gdi::RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius);
    gdi::SelectObject(hdc, op);
    gdi::SelectObject(hdc, ob);
    gdi::DeleteObject(b);
}

unsafe fn text(hdc: gdi::HDC, s: &str, r: &mut RECT, flags: u32) {
    let w: Vec<u16> = s.encode_utf16().collect();
    gdi::DrawTextW(hdc, w.as_ptr(), w.len() as i32, r, flags);
}

unsafe fn paint(hwnd: HWND) {
    let s = sh();
    let mut ps: gdi::PAINTSTRUCT = std::mem::zeroed();
    let hdc = gdi::BeginPaint(hwnd, &mut ps);
    let (vx, vy, vw, vh) = virtual_screen();
    fill(hdc, &RECT { left: 0, top: 0, right: vw, bottom: vh }, KEY);
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let sc = |v: i32| v * dpi / 96;
    // Yumuşatmasız yazı: saydam rengin (magenta) kenarlarda görünmemesi için.
    let font = gdi::CreateFontW(-sc(15), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 3, 0, wide("Segoe UI").as_ptr());
    let old_font = gdi::SelectObject(hdc, font);
    gdi::SetBkMode(hdc, gdi::TRANSPARENT as _);
    gdi::SetTextColor(hdc, WHITE);

    let marks = s.marks.lock().unwrap().clone();
    let pen = gdi::CreatePen(gdi::PS_SOLID, sc(4), ORANGE);
    let op = gdi::SelectObject(hdc, pen);
    let ob = gdi::SelectObject(hdc, gdi::GetStockObject(gdi::NULL_BRUSH));
    for m in &marks {
        let (cx, cy, r) = (m.x - vx, m.y - vy, m.r.max(sc(14)));
        gdi::Ellipse(hdc, cx - r, cy - r, cx + r, cy + r);
    }
    gdi::SelectObject(hdc, ob);
    gdi::SelectObject(hdc, op);
    gdi::DeleteObject(pen);
    for m in marks.iter().filter(|m| !m.label.trim().is_empty()) {
        let (cx, cy, r) = (m.x - vx, m.y - vy, m.r.max(sc(14)));
        let mut calc = RECT { left: 0, top: 0, right: sc(420), bottom: 0 };
        text(hdc, &m.label, &mut calc, gdi::DT_CALCRECT | gdi::DT_WORDBREAK);
        let (w, h) = (calc.right + sc(20), calc.bottom + sc(12));
        let mut x = cx + r + sc(8);
        if x + w > vw {
            x = cx - r - sc(8) - w;
        }
        let y = (cy - h / 2).clamp(0, (vh - h).max(0));
        let box_ = RECT { left: x, top: y, right: x + w, bottom: y + h };
        round(hdc, &box_, DARK, sc(10));
        let mut tr = RECT { left: x + sc(10), top: y + sc(6), right: x + w - sc(10), bottom: y + h - sc(6) };
        text(hdc, &m.label, &mut tr, gdi::DT_WORDBREAK);
    }

    // Üstte ortada durum paneli (birincil ekran).
    let prim = super::win::monitor_of(0);
    let (pw, ph) = (sc(600), sc(44));
    let px = (prim.l + prim.r) / 2 - pw / 2 - vx;
    let py = prim.t + sc(10) - vy;
    round(hdc, &RECT { left: px, top: py, right: px + pw, bottom: py + ph }, DARK, sc(16));
    let dot = gdi::CreateSolidBrush(ORANGE);
    let odot = gdi::SelectObject(hdc, dot);
    let onp = gdi::SelectObject(hdc, gdi::GetStockObject(gdi::NULL_PEN));
    gdi::Ellipse(hdc, px + sc(14), py + ph / 2 - sc(5), px + sc(24), py + ph / 2 + sc(5));
    gdi::SelectObject(hdc, onp);
    gdi::SelectObject(hdc, odot);
    gdi::DeleteObject(dot);
    let bw = sc(150);
    let status = s.status.lock().unwrap().clone();
    let mut tr = RECT { left: px + sc(34), top: py, right: px + pw - bw - sc(14), bottom: py + ph };
    text(hdc, &format!("FerIDE bilgisayarı kullanıyor · {status}"), &mut tr, gdi::DT_SINGLELINE | gdi::DT_VCENTER | gdi::DT_END_ELLIPSIS);
    let btn = RECT { left: px + pw - bw - sc(8), top: py + sc(7), right: px + pw - sc(8), bottom: py + ph - sc(7) };
    round(hdc, &btn, RED, sc(12));
    let mut bt = btn;
    text(hdc, "Durdur · Esc Esc", &mut bt, gdi::DT_SINGLELINE | gdi::DT_VCENTER | gdi::DT_CENTER);
    *s.button.lock().unwrap() = (btn.left + vx, btn.top + vy, btn.right + vx, btn.bottom + vy);

    gdi::SelectObject(hdc, old_font);
    gdi::DeleteObject(font);
    gdi::EndPaint(hwnd, &ps);
}
