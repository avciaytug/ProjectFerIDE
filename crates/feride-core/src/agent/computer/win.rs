//! Windows: pencereler, ekran görüntüsü (GDI), uygulama öğeleri (UI Automation), fare ve klavye (SendInput).
//! Koordinatlar fiziksel ekran pikselidir (iş parçacığı ekran başına DPI farkında).

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse as km;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

/// FerIDE'nin gönderdiği fare/klavye olaylarının işareti (`dwExtraInfo`).
pub const MAGIC: usize = 0x00FE_21DE;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl Rect {
    pub fn w(&self) -> i32 {
        self.r - self.l
    }
    pub fn h(&self) -> i32 {
        self.b - self.t
    }
    pub fn center(&self) -> (i32, i32) {
        ((self.l + self.r) / 2, (self.t + self.b) / 2)
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.l && x < self.r && y >= self.t && y < self.b
    }
    fn from(r: &RECT) -> Self {
        Rect { l: r.left, t: r.top, r: r.right, b: r.bottom }
    }
}

#[derive(Clone, Debug)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    pub exe: String,
    pub pid: u32,
    pub minimized: bool,
    pub rect: Rect,
}

impl Win {
    pub fn own(&self) -> bool {
        self.pid == std::process::id()
    }
}

#[derive(Clone, Debug)]
pub struct Elem {
    pub role: &'static str,
    pub name: String,
    pub rect: Rect,
    pub enabled: bool,
    pub password: bool,
    pub focused: bool,
}

/// Bu iş parçacığını ekran başına DPI farkında yap (koordinatlar fiziksel piksel olsun).
pub fn dpi_aware() {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn window_text(h: HWND) -> String {
    unsafe {
        let n = wm::GetWindowTextLengthW(h);
        if n <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; n as usize + 1];
        let got = wm::GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

fn exe_name(pid: u32) -> String {
    unsafe {
        let hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if hp.is_null() {
            return String::new();
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(hp);
        if ok == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/']).next().unwrap_or("").to_string()
    }
}

fn window_rect(h: HWND) -> Rect {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        wm::GetWindowRect(h, &mut r);
        Rect::from(&r)
    }
}

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        wm::GetWindowThreadProcessId(h, &mut pid);
    }
    pid
}

/// Görev çubuğunda görünen üst düzey pencereler, öndekinden arkadakine.
pub fn windows() -> Vec<Win> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let v = &mut *(lp as *mut Vec<Win>);
        if wm::IsWindowVisible(h) == 0 || !wm::GetWindow(h, wm::GW_OWNER).is_null() {
            return 1;
        }
        let ex = wm::GetWindowLongPtrW(h, wm::GWL_EXSTYLE) as u32;
        if ex & wm::WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        // Gizlenmiş (cloaked) pencereler: askıdaki mağaza uygulamaları, başka masaüstündekiler.
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(h, DWMWA_CLOAKED as _, &mut cloaked as *mut u32 as *mut c_void, 4);
        if cloaked != 0 {
            return 1;
        }
        let title = window_text(h);
        if title.trim().is_empty() || title == "Program Manager" {
            return 1;
        }
        let pid = pid_of(h);
        v.push(Win { hwnd: h as isize, title, exe: exe_name(pid), pid, minimized: wm::IsIconic(h) != 0, rect: window_rect(h) });
        1
    }
    let mut v: Vec<Win> = vec![];
    unsafe {
        wm::EnumWindows(Some(cb), &mut v as *mut Vec<Win> as LPARAM);
    }
    v
}

pub fn foreground() -> isize {
    unsafe { wm::GetForegroundWindow() as isize }
}

/// Noktanın altındaki pencere FerIDE'nin mi? (WebView2 alt pencereleri de FerIDE'nin üst penceresine bağlıdır.)
pub fn own_at(x: i32, y: i32) -> bool {
    unsafe {
        let h = wm::WindowFromPoint(POINT { x, y });
        !h.is_null() && pid_of(wm::GetAncestor(h, wm::GA_ROOT)) == std::process::id()
    }
}

/// Noktanın altındaki üst düzey pencere (yoksa 0).
pub fn root_at(x: i32, y: i32) -> isize {
    unsafe {
        let h = wm::WindowFromPoint(POINT { x, y });
        if h.is_null() {
            0
        } else {
            wm::GetAncestor(h, wm::GA_ROOT) as isize
        }
    }
}

/// Pencerenin programı (ör. "chrome.exe") ve başlığı.
pub fn program_and_title(h: isize) -> (String, String) {
    if h == 0 {
        return Default::default();
    }
    (exe_name(pid_of(h as HWND)), window_text(h as HWND))
}

pub fn is_own(h: isize) -> bool {
    h != 0 && unsafe { pid_of(wm::GetAncestor(h as HWND, wm::GA_ROOT)) } == std::process::id()
}

/// Pencerenin bulunduğu ekran (pencere yoksa birincil ekran).
pub fn monitor_of(h: isize) -> Rect {
    unsafe {
        let m = if h != 0 {
            gdi::MonitorFromWindow(h as HWND, gdi::MONITOR_DEFAULTTONEAREST)
        } else {
            gdi::MonitorFromPoint(POINT { x: 0, y: 0 }, gdi::MONITOR_DEFAULTTOPRIMARY)
        };
        let mut mi: gdi::MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<gdi::MONITORINFO>() as u32;
        gdi::GetMonitorInfoW(m, &mut mi);
        Rect::from(&mi.rcMonitor)
    }
}

/// Ekranın bir bölgesinin görüntüsü: BGRA, satır satır, üstten alta.
pub fn capture(r: Rect) -> Option<Vec<u8>> {
    let (w, h) = (r.w(), r.h());
    if w <= 0 || h <= 0 {
        return None;
    }
    unsafe {
        let screen = gdi::GetDC(null_mut());
        let mem = gdi::CreateCompatibleDC(screen);
        let mut bmi: gdi::BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<gdi::BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = gdi::BI_RGB;
        let mut bits: *mut c_void = null_mut();
        let bmp = gdi::CreateDIBSection(screen, &bmi, gdi::DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut out = None;
        if !bmp.is_null() && !bits.is_null() {
            let old = gdi::SelectObject(mem, bmp);
            if gdi::BitBlt(mem, 0, 0, w, h, screen, r.l, r.t, gdi::SRCCOPY | gdi::CAPTUREBLT) != 0 {
                out = Some(std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec());
            }
            gdi::SelectObject(mem, old);
            gdi::DeleteObject(bmp);
        }
        gdi::DeleteDC(mem);
        gdi::ReleaseDC(null_mut(), screen);
        out
    }
}

/// UI Automation denetim türü → Türkçe ad. Listelenmeyen türler (kap, bölme, kaydırma çubuğu…) `None`.
fn role_name(ct: i32) -> Option<&'static str> {
    Some(match ct {
        50000 | 50031 => "düğme",
        50002 => "onay kutusu",
        50003 => "açılır liste",
        50004 => "yazı alanı",
        50005 => "bağlantı",
        50007 => "liste öğesi",
        50011 => "menü öğesi",
        50013 => "seçenek",
        50015 => "kaydırıcı",
        50016 => "sayı kutusu",
        50019 => "sekme",
        50020 => "metin",
        50024 => "ağaç öğesi",
        50029 => "hücre",
        50030 => "belge",
        50035 => "sütun başlığı",
        _ => return None,
    })
}

fn uia() -> Result<windows::Win32::UI::Accessibility::IUIAutomation, String> {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&windows::Win32::UI::Accessibility::CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("UI Automation açılamadı: {e}"))
    }
}

/// Pencerenin görünür öğeleri (düğme, alan, menü, metin…), en fazla `limit` tane.
pub fn elements(h: isize, limit: usize) -> Result<Vec<Elem>, String> {
    use windows::Win32::UI::Accessibility::*;
    let ua = uia()?;
    let e = |x: windows::core::Error| x.to_string();
    unsafe {
        let root = ua.ElementFromHandle(windows::Win32::Foundation::HWND(h as *mut c_void)).map_err(e)?;
        let cache = ua.CreateCacheRequest().map_err(e)?;
        for p in [
            UIA_NamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsEnabledPropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_IsPasswordPropertyId,
            UIA_HasKeyboardFocusPropertyId,
        ] {
            cache.AddProperty(p).map_err(e)?;
        }
        let cond = ua.CreateTrueCondition().map_err(e)?;
        let all = root.FindAllBuildCache(TreeScope_Descendants, &cond, &cache).map_err(e)?;
        let n = all.Length().map_err(e)?;
        let mut out: Vec<Elem> = vec![];
        for i in 0..n.min(5000) {
            let Ok(el) = all.GetElement(i) else { continue };
            let Some(role) = el.CachedControlType().ok().and_then(|c| role_name(c.0)) else { continue };
            if el.CachedIsOffscreen().map(|b| b.as_bool()).unwrap_or(false) {
                continue;
            }
            let Ok(r) = el.CachedBoundingRectangle() else { continue };
            let rect = Rect { l: r.left, t: r.top, r: r.right, b: r.bottom };
            if rect.w() < 3 || rect.h() < 3 {
                continue;
            }
            let name: String = el.CachedName().map(|b| b.to_string()).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
            // Adsız metin ve aynı adlı bir öğenin içindeki metin (düğme etiketi) gereksiz.
            if role == "metin" && (name.is_empty() || out.iter().any(|o| o.name == name && o.rect.contains(rect.center().0, rect.center().1))) {
                continue;
            }
            out.push(Elem {
                role,
                name,
                rect,
                enabled: el.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
                password: el.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(false),
                focused: el.CachedHasKeyboardFocus().map(|b| b.as_bool()).unwrap_or(false),
            });
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }
}

/// Noktadaki öğe: (ad, tür, parola alanı mı).
pub fn element_at(x: i32, y: i32) -> Option<(String, &'static str, bool)> {
    let ua = uia().ok()?;
    unsafe {
        let el = ua.ElementFromPoint(windows::Win32::Foundation::POINT { x, y }).ok()?;
        let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
        let role = el.CurrentControlType().ok().and_then(|c| role_name(c.0)).unwrap_or("öğe");
        Some((name, role, el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false)))
    }
}

/// Klavye odağındaki öğe: (ad, tür, parola alanı mı).
pub fn focused() -> Option<(String, &'static str, bool)> {
    let ua = uia().ok()?;
    unsafe {
        let el = ua.GetFocusedElement().ok()?;
        let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
        let role = el.CurrentControlType().ok().and_then(|c| role_name(c.0)).unwrap_or("öğe");
        Some((name, role, el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false)))
    }
}

fn send(inputs: &[km::INPUT]) {
    unsafe {
        km::SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<km::INPUT>() as i32);
    }
}

fn mouse(flags: u32, dx: i32, dy: i32, data: i32) -> km::INPUT {
    km::INPUT {
        r#type: km::INPUT_MOUSE,
        Anonymous: km::INPUT_0 { mi: km::MOUSEINPUT { dx, dy, mouseData: data as _, dwFlags: flags, time: 0, dwExtraInfo: MAGIC } },
    }
}

fn key(vk: u16, scan: u16, flags: u32) -> km::INPUT {
    km::INPUT {
        r#type: km::INPUT_KEYBOARD,
        Anonymous: km::INPUT_0 { ki: km::KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: MAGIC } },
    }
}

pub fn cursor() -> (i32, i32) {
    unsafe {
        let mut p = POINT { x: 0, y: 0 };
        wm::GetCursorPos(&mut p);
        (p.x, p.y)
    }
}

/// İmleci ekrandaki noktaya götürür (SendInput: kullanıcının fare hareketlerinden ayırt edilir).
pub fn move_to(x: i32, y: i32) {
    unsafe {
        let vx = wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN);
        let vy = wm::GetSystemMetrics(wm::SM_YVIRTUALSCREEN);
        let vw = wm::GetSystemMetrics(wm::SM_CXVIRTUALSCREEN).max(2);
        let vh = wm::GetSystemMetrics(wm::SM_CYVIRTUALSCREEN).max(2);
        let nx = ((x - vx) as i64 * 65535 / (vw - 1) as i64) as i32;
        let ny = ((y - vy) as i64 * 65535 / (vh - 1) as i64) as i32;
        send(&[mouse(km::MOUSEEVENTF_MOVE | km::MOUSEEVENTF_ABSOLUTE | km::MOUSEEVENTF_VIRTUALDESK, nx, ny, 0)]);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
}

pub fn button(b: Button, down: bool) {
    let f = match (b, down) {
        (Button::Left, true) => km::MOUSEEVENTF_LEFTDOWN,
        (Button::Left, false) => km::MOUSEEVENTF_LEFTUP,
        (Button::Right, true) => km::MOUSEEVENTF_RIGHTDOWN,
        (Button::Right, false) => km::MOUSEEVENTF_RIGHTUP,
    };
    send(&[mouse(f, 0, 0, 0)]);
}

/// Tekerlek: `clicks` > 0 yukarı/sağa, < 0 aşağı/sola.
pub fn wheel(horizontal: bool, clicks: i32) {
    let f = if horizontal { km::MOUSEEVENTF_HWHEEL } else { km::MOUSEEVENTF_WHEEL };
    send(&[mouse(f, 0, 0, clicks * 120)]);
}

/// Tek bir UTF-16 birimini yazar (klavye düzeninden bağımsız). Satır sonu ve sekme gerçek tuşla basılır.
pub fn type_unit(u: u16) {
    match u {
        0x0A => tap(0x0D, false),
        0x09 => tap(0x09, false),
        0x0D => {}
        _ => send(&[key(0, u, km::KEYEVENTF_UNICODE), key(0, u, km::KEYEVENTF_UNICODE | km::KEYEVENTF_KEYUP)]),
    }
}

fn key_flags(ext: bool, up: bool) -> u32 {
    (if ext { km::KEYEVENTF_EXTENDEDKEY } else { 0 }) | (if up { km::KEYEVENTF_KEYUP } else { 0 })
}

fn tap(vk: u16, ext: bool) {
    send(&[key(vk, 0, key_flags(ext, false)), key(vk, 0, key_flags(ext, true))]);
}

/// Tuş adı → (sanal tuş kodu, genişletilmiş tuş mu).
pub fn vk_of(name: &str) -> Option<(u16, bool)> {
    let n = name.to_lowercase();
    let named = match n.as_str() {
        "enter" | "return" => Some((0x0D, false)),
        "tab" => Some((0x09, false)),
        "esc" | "escape" => Some((0x1B, false)),
        "space" | "spacebar" | "boşluk" => Some((0x20, false)),
        "backspace" => Some((0x08, false)),
        "delete" | "del" => Some((0x2E, true)),
        "insert" | "ins" => Some((0x2D, true)),
        "home" => Some((0x24, true)),
        "end" => Some((0x23, true)),
        "pageup" | "pgup" => Some((0x21, true)),
        "pagedown" | "pgdn" => Some((0x22, true)),
        "up" | "arrowup" => Some((0x26, true)),
        "down" | "arrowdown" => Some((0x28, true)),
        "left" | "arrowleft" => Some((0x25, true)),
        "right" | "arrowright" => Some((0x27, true)),
        "capslock" => Some((0x14, false)),
        "printscreen" | "prtsc" => Some((0x2C, true)),
        "apps" | "menu" | "contextmenu" => Some((0x5D, true)),
        "ctrl" => Some((0x11, false)),
        "shift" => Some((0x10, false)),
        "alt" => Some((0x12, false)),
        "win" => Some((0x5B, true)),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    if let Some(f) = n.strip_prefix('f').and_then(|d| d.parse::<u16>().ok()).filter(|d| (1..=24).contains(d)) {
        return Some((0x70 + f - 1, false));
    }
    let mut chars = n.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return None };
    if c.is_ascii_alphanumeric() {
        return Some((c.to_ascii_uppercase() as u16, false));
    }
    let mut buf = [0u16; 2];
    let u = c.encode_utf16(&mut buf);
    if u.len() != 1 {
        return None;
    }
    let r = unsafe { km::VkKeyScanW(u[0]) };
    if r == -1 {
        return None;
    }
    Some(((r as u16) & 0xFF, false))
}

/// Kısayol: değiştiricileri basılı tutup tuşa basar, sonra bırakır.
pub fn press(mods: &[String], name: &str) -> Result<(), String> {
    let (vk, ext) = vk_of(name).ok_or_else(|| format!("bilinmeyen tuş: {name}"))?;
    let mods: Vec<(u16, bool)> = mods.iter().filter_map(|m| vk_of(m)).collect();
    let mut seq = vec![];
    for &(m, e) in &mods {
        seq.push(key(m, 0, key_flags(e, false)));
    }
    seq.push(key(vk, 0, key_flags(ext, false)));
    seq.push(key(vk, 0, key_flags(ext, true)));
    for &(m, e) in mods.iter().rev() {
        seq.push(key(m, 0, key_flags(e, true)));
    }
    send(&seq);
    Ok(())
}

/// Pencereyi öne getirir. Arka plandaki bir süreç pencere öne getiremez; son giriş olayını gönderen süreç
/// getirebilir: yerinde (0 piksel) bir fare olayı bunu sağlar ve hiçbir şeye dokunmaz.
pub fn focus(h: isize) -> bool {
    let hw = h as HWND;
    unsafe {
        if wm::IsIconic(hw) != 0 {
            wm::ShowWindow(hw, wm::SW_RESTORE);
        }
        send(&[mouse(km::MOUSEEVENTF_MOVE, 0, 0, 0)]);
        wm::SetForegroundWindow(hw);
        for _ in 0..10 {
            if wm::GetForegroundWindow() == hw {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        wm::GetForegroundWindow() == hw
    }
}

/// FerIDE'nin ana penceresi (en büyük görünür penceresi).
pub fn own_main() -> Option<isize> {
    windows().into_iter().filter(|w| w.own() && !w.minimized).max_by_key(|w| w.rect.w() as i64 * w.rect.h() as i64).map(|w| w.hwnd)
}

/// Uygulamayı açar: program adı ("notepad", "excel"), tam yol ya da adres ("ms-settings:").
pub fn open_app(app: &str) -> Result<(), String> {
    let file = wide(app);
    let verb = wide("open");
    let r = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(null_mut(), verb.as_ptr(), file.as_ptr(), null(), null(), wm::SW_SHOWNORMAL)
    };
    if r as isize > 32 {
        Ok(())
    } else {
        Err(format!("\"{app}\" açılamadı (bulunamadı ya da çalıştırılamadı). Tam yolunu ya da başka bir adını dene."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kullanıcı en son ne zaman fare/klavye kullandı (ms önce)?
    fn idle_ms() -> u32 {
        unsafe {
            let mut li = km::LASTINPUTINFO { cbSize: std::mem::size_of::<km::LASTINPUTINFO>() as u32, dwTime: 0 };
            km::GetLastInputInfo(&mut li);
            windows_sys::Win32::System::SystemInformation::GetTickCount().wrapping_sub(li.dwTime)
        }
    }

    /// Gerçek masaüstünde: Not Defteri'nde geçici bir dosya açar, öğelerini okur, yazar, Ctrl+S ile kaydeder, sekmeyi
    /// kapatır. Kullanıcı son 60 sn içinde bilgisayarı kullandıysa hiçbir şey yapmaz.
    /// `cargo test -p feride-core --lib notepad -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn notepad_types_and_saves() {
        dpi_aware();
        if idle_ms() < 60_000 {
            eprintln!("Kullanıcı bilgisayarı kullanıyor ({} ms önce); deneme atlandı.", idle_ms());
            return;
        }
        let before = cursor();
        let dir = std::env::temp_dir().join(format!("feride-bilgisayar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("feride-deneme.txt");
        std::fs::write(&f, "").unwrap();
        std::process::Command::new("notepad.exe").arg(&f).spawn().unwrap();
        let mut np = None;
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            np = windows().into_iter().find(|w| w.title.contains("feride-deneme"));
            if np.is_some() {
                break;
            }
        }
        let np = np.expect("Not Defteri penceresi açılmadı");
        eprintln!("pencere: {:?} ({})", np.title, np.exe);
        assert!(focus(np.hwnd), "Not Defteri öne alınamadı");
        let els = elements(np.hwnd, 180).unwrap();
        eprintln!("{} öğe; ilk 8: {:?}", els.len(), els.iter().take(8).map(|e| format!("{} {:?}", e.role, e.name)).collect::<Vec<_>>());
        assert!(els.iter().any(|e| e.role == "yazı alanı" || e.role == "belge"), "yazı alanı bulunamadı");
        let mon = monitor_of(np.hwnd);
        let shot = capture(mon).unwrap();
        assert_eq!(shot.len(), (mon.w() * mon.h() * 4) as usize);
        let c = np.rect.center();
        move_to(c.0, c.1);
        std::thread::sleep(std::time::Duration::from_millis(100));
        let got = cursor();
        assert!((got.0 - c.0).abs() <= 2 && (got.1 - c.1).abs() <= 2, "imleç {got:?}, beklenen {c:?}");
        // Yazmadan hemen önce yeniden denetle: önde yalnızca deneme penceresi olmalı.
        assert_eq!(foreground(), np.hwnd, "önde başka pencere var; yazılmadı");
        for u in "Merhaba FerIDE ğüşiöç İ\n2. satır".encode_utf16() {
            type_unit(u);
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(foreground(), np.hwnd);
        press(&["ctrl".to_string()], "s").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let text = std::fs::read_to_string(&f).unwrap();
        eprintln!("dosya: {text:?}");
        if foreground() == np.hwnd {
            press(&["ctrl".to_string()], "w").unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        move_to(before.0, before.1);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(text.contains("Merhaba FerIDE ğüşiöç İ"), "{text:?}");
        assert!(text.contains("2. satır"));
    }
}
