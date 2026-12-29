//! Durum bulutsusu: FerIDE'nin penceresi açık değilken (tepside ya da simge durumunda) ekranın üst ortasında beliren,
//! bulutsuya benzeyen yuvarlak ışık. Rengi Feride'nin ne yaptığını gösterir: dinliyor (yeşil), çalışıyor (mor),
//! konuşuyor (beyaz), boşta (mavi), ulaşılamıyor (kırmızı).
//!
//! Sürekli görünmez: boştayken birkaç saniye, uzun işte ilk saniyelerde görünüp solar. Tıklamaları ve odağı almaz.
//! Durumu arayüz bildirir (`window.ipc.postMessage('orb:…')`, bkz. `ui/js/views/live.js`). Çizim işlemcide, küçük bir
//! ızgarada yapılır; yalnızca görünürken çalışır.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Listening,
    Working,
    Speaking,
    Error,
}

impl State {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "idle" => Self::Idle,
            "listening" => Self::Listening,
            "working" => Self::Working,
            "speaking" => Self::Speaking,
            "error" => Self::Error,
            _ => return None,
        })
    }

    /// Bu durumda ne kadar görünür kalır? `None`: durum sürdükçe (konuşma sürüyor).
    fn hold(self) -> Option<Duration> {
        match self {
            Self::Listening | Self::Speaking => None,
            Self::Idle => Some(Duration::from_secs(4)),
            Self::Working => Some(Duration::from_secs(12)),
            Self::Error => Some(Duration::from_secs(8)),
        }
    }

    /// Dış gaz, iç gaz ve çekirdek renkleri (0..1).
    fn colors(self) -> [[f32; 3]; 3] {
        match self {
            Self::Idle => [[0.05, 0.16, 0.62], [0.10, 0.48, 1.00], [0.70, 0.92, 1.00]],
            Self::Listening => [[0.00, 0.34, 0.26], [0.08, 0.86, 0.48], [0.82, 1.00, 0.84]],
            Self::Working => [[0.24, 0.05, 0.55], [0.64, 0.24, 1.00], [0.96, 0.80, 1.00]],
            Self::Speaking => [[0.42, 0.48, 0.66], [0.86, 0.91, 1.00], [1.00, 1.00, 1.00]],
            Self::Error => [[0.42, 0.02, 0.05], [1.00, 0.16, 0.14], [1.00, 0.80, 0.68]],
        }
    }

    /// Gazın dönme ve kaynama hızı.
    fn speed(self) -> f32 {
        match self {
            Self::Idle => 0.5,
            Self::Listening => 0.9,
            Self::Working => 1.7,
            Self::Speaking => 1.2,
            Self::Error => 0.7,
        }
    }
}

const FADE_IN: f32 = 0.35;
const FADE_OUT: f32 = 0.9;

/// Bulutsunun ne zaman, hangi renkle ve ne kadar parlak görüneceği (pencereden bağımsız: denenebilir).
pub struct Show {
    /// FerIDE'nin penceresi açık değil: bulutsu görünebilir.
    away: bool,
    /// Bu durum gösterilmeyecek (seçenek kapalı ya da tam ekran uygulama); sonraki durum değişikliğine kadar.
    skipped: bool,
    state: State,
    since: Instant,
    last: Instant,
    pub opacity: f32,
    pub colors: [[f32; 3]; 3],
    speed: f32,
    /// Gazın zamanı: hız değişince sıçramasın diye biriktirilir.
    pub phase: f32,
    pub level: f32,
}

impl Show {
    pub fn new(now: Instant) -> Self {
        let s = State::Idle;
        Self { away: false, skipped: false, state: s, since: now, last: now, opacity: 0.0, colors: s.colors(), speed: s.speed(), phase: 0.0, level: 0.0 }
    }

    pub fn set_state(&mut self, s: State, now: Instant) {
        self.state = s;
        self.since = now;
        self.skipped = false;
        if self.opacity <= 0.0 {
            self.colors = s.colors(); // görünmezken renk geçişi gerekmez
        }
    }

    pub fn set_away(&mut self, away: bool, now: Instant) {
        if away && !self.away {
            self.since = now;
            self.skipped = false;
        }
        self.away = away;
    }

    /// Bu durumu göstermez; görünüyorsa hemen kaybolur.
    fn skip(&mut self) {
        self.skipped = true;
        self.opacity = 0.0;
    }

    fn wanted(&self, now: Instant) -> bool {
        self.away && !self.skipped && self.state.hold().is_none_or(|h| now.duration_since(self.since) < h)
    }

    /// Bir kare ilerletir. `false`: görünmüyor ve görünmesi de gerekmiyor (çizim durabilir).
    pub fn step(&mut self, now: Instant, level: f32) -> bool {
        let dt = now.duration_since(self.last).as_secs_f32().min(0.1);
        self.last = now;
        let wanted = self.wanted(now);
        self.opacity = if wanted { (self.opacity + dt / FADE_IN).min(1.0) } else { (self.opacity - dt / FADE_OUT).max(0.0) };
        let k = 1.0 - (-dt * 6.0).exp();
        for (c, to) in self.colors.iter_mut().flatten().zip(self.state.colors().iter().flatten()) {
            *c += (to - *c) * k;
        }
        self.speed += (self.state.speed() - self.speed) * k;
        self.phase += dt * self.speed;
        let level = if matches!(self.state, State::Listening | State::Speaking) { level.clamp(0.0, 1.0) } else { 0.0 };
        self.level += (level - self.level) * (1.0 - (-dt * 12.0).exp());
        wanted || self.opacity > 0.0
    }
}

// ------------------------------------------------------------------ çizim

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn noise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (u, v) = (smooth(x - xi), smooth(y - yi));
    let (xi, yi) = (xi as i32, yi as i32);
    let top = hash(xi, yi) * (1.0 - u) + hash(xi + 1, yi) * u;
    let bottom = hash(xi, yi + 1) * (1.0 - u) + hash(xi + 1, yi + 1) * u;
    top * (1.0 - v) + bottom * v
}

fn clouds(mut x: f32, mut y: f32) -> f32 {
    let (mut sum, mut amp) = (0.0, 0.5);
    for _ in 0..4 {
        sum += amp * noise(x, y);
        (x, y) = (x * 1.6 - y * 1.2 + 3.1, x * 1.2 + y * 1.6 + 7.7); // döndürerek büyütme: ızgara izi kalmaz
        amp *= 0.5;
    }
    sum
}

fn ramp(a: f32, b: f32, x: f32) -> f32 {
    smooth(((x - a) / (b - a)).clamp(0.0, 1.0))
}

/// `n` × `n` piksellik kareyi önçarpımlı BGRA olarak çizer.
pub fn render(out: &mut Vec<[f32; 4]>, n: usize, s: &Show) {
    out.clear();
    let t = s.phase;
    let breath = 1.0 + 0.035 * (t * 1.9).sin() + 0.16 * s.level;
    let (rs, rc) = (t * 0.22).sin_cos();
    for j in 0..n {
        for i in 0..n {
            let px = ((i as f32 + 0.5) / n as f32 * 2.0 - 1.0) / breath;
            let py = ((j as f32 + 0.5) / n as f32 * 2.0 - 1.0) / breath;
            let r = (px * px + py * py).sqrt();
            if r > 1.25 {
                out.push([0.0; 4]);
                continue;
            }
            // Merkeze yaklaştıkça daha çok dönen sarmal, içinde kendi kendini büken bulut.
            let (ss, sc) = (1.9 * (1.0 - r)).sin_cos();
            let (x, y) = (px * rc - py * rs, px * rs + py * rc);
            let (x, y) = ((x * sc - y * ss) * 2.3, (x * ss + y * sc) * 2.3);
            let wx = clouds(x + t * 0.10, y - t * 0.07);
            let wy = clouds(x - t * 0.08 + 5.2, y + t * 0.09 + 1.3);
            let gas = clouds(x + 2.6 * wx + t * 0.12, y + 2.6 * wy - t * 0.10);
            // Kenar düzgün bir daire değil, bulut gibi dağılır.
            let edge = r + (gas - 0.47) * 0.75;
            let body = 1.0 - ramp(0.28, 0.86, edge);
            let wisps = ramp(0.36, 0.70, gas);
            let core = (-(r * r) * (11.0 - 4.0 * s.level)).exp();
            let halo = (-(r * r) * 3.4).exp() * 0.22;
            // Tek tük yıldız: çok ince ızgarada en parlak hücreler, kendi hızlarında göz kırpar.
            let (gx, gy) = ((x * 7.0).floor() as i32, (y * 7.0).floor() as i32);
            let star = hash(gx, gy + 91);
            let (fx, fy) = ((x * 7.0).fract().abs() - 0.5, (y * 7.0).fract().abs() - 0.5);
            let star = if star > 0.93 { (-(fx * fx + fy * fy) * 26.0).exp() * (0.55 + 0.45 * (t * 3.0 + star * 400.0).sin()) * body } else { 0.0 };
            let [far, mid, hot] = s.colors;
            let glow = (wisps * 0.85 + core * 0.9).min(1.0);
            let mut c = [0.0f32; 3];
            for k in 0..3 {
                let base = far[k] + (mid[k] - far[k]) * glow;
                c[k] = (base + (hot[k] - base) * (core * 0.85 + wisps * wisps * 0.35).min(1.0) + star * 0.9).min(1.0);
            }
            // Karenin kenarında iz kalmasın.
            let a = ((body * (0.42 + 0.58 * glow) + halo + star).min(1.0) * (1.0 - ramp(0.82, 1.0, r * breath))) * s.opacity;
            out.push([c[2] * a, c[1] * a, c[0] * a, a]);
        }
    }
}

/// Küçük ızgarayı `size` × `size` ekran pikseline yumuşatarak büyütür (önçarpımlı BGRA baytları).
pub fn upscale(src: &[[f32; 4]], n: usize, dst: &mut [u32], size: usize) {
    let k = n as f32 / size as f32;
    for y in 0..size {
        let fy = ((y as f32 + 0.5) * k - 0.5).clamp(0.0, (n - 1) as f32);
        let (y0, v) = (fy as usize, fy.fract());
        let y1 = (y0 + 1).min(n - 1);
        for x in 0..size {
            let fx = ((x as f32 + 0.5) * k - 0.5).clamp(0.0, (n - 1) as f32);
            let (x0, u) = (fx as usize, fx.fract());
            let x1 = (x0 + 1).min(n - 1);
            let mut p = 0u32;
            for c in 0..4 {
                let top = src[y0 * n + x0][c] * (1.0 - u) + src[y0 * n + x1][c] * u;
                let bottom = src[y1 * n + x0][c] * (1.0 - u) + src[y1 * n + x1][c] * u;
                p |= (((top * (1.0 - v) + bottom * v) * 255.0 + 0.5) as u32) << (8 * c);
            }
            dst[y * size + x] = p;
        }
    }
}

// ------------------------------------------------------------------ ekrandaki pencere (Windows)

#[cfg(windows)]
pub use win::{announce, set_away, set_level, set_state, start};

#[cfg(windows)]
mod win {
    use super::{render, upscale, Show, State};
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Condvar, Mutex, OnceLock};
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
    use windows_sys::Win32::Graphics::Gdi as gdi;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;

    /// Bulutsunun çizildiği ızgara ve ekrandaki boyu (%100 ölçekte piksel).
    const GRID: usize = 72;
    const SIZE_DIP: u32 = 140;
    const FRAME_MS: u32 = 40;

    type Enabled = Arc<dyn Fn() -> bool + Send + Sync>;
    static SHOW: OnceLock<(Mutex<Show>, Condvar)> = OnceLock::new();
    static LEVEL: AtomicU32 = AtomicU32::new(0);

    /// Çizim iş parçacığını başlatır. `enabled`: Ayarlar'daki seçenek.
    pub fn start(enabled: Enabled) {
        let mut first = false;
        SHOW.get_or_init(|| {
            first = true;
            (Mutex::new(Show::new(Instant::now())), Condvar::new())
        });
        if first {
            let _ = std::thread::Builder::new().name("feride-nebula".into()).spawn(move || run(enabled));
        }
    }

    fn change(f: impl FnOnce(&mut Show, Instant)) {
        if let Some((show, wake)) = SHOW.get() {
            f(&mut show.lock().unwrap_or_else(|e| e.into_inner()), Instant::now());
            wake.notify_one();
        }
    }

    pub fn set_state(s: State) {
        change(|show, now| show.set_state(s, now));
    }

    /// FerIDE'nin penceresi açık değil mi (tepside ya da simge durumunda)?
    pub fn set_away(away: bool) {
        change(|show, now| show.set_away(away, now));
    }

    /// Konuşanın ses düzeyi (0..1): bulutsu sesle birlikte kabarır.
    pub fn set_level(v: f32) {
        LEVEL.store(v.to_bits(), Ordering::Relaxed);
    }

    /// FerIDE oturum açılırken başladı: masaüstü görünür görünmez bulutsu bir kez belirir.
    pub fn announce() {
        std::thread::spawn(|| {
            let taskbar: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
            for _ in 0..300 {
                // SAFETY: yalnızca görev çubuğu penceresinin var olup olmadığına bakılır.
                if !unsafe { wm::FindWindowW(taskbar.as_ptr(), null()) }.is_null() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            change(|show, now| {
                if show.state == State::Idle {
                    show.set_state(State::Idle, now);
                }
            });
        });
    }

    fn run(enabled: Enabled) {
        // SAFETY: yalnızca bu iş parçacığının ölçek davranışı ayarlanır.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let (show, wake) = SHOW.get().expect("start");
        loop {
            {
                let mut s = show.lock().unwrap_or_else(|e| e.into_inner());
                while !s.step(Instant::now(), 0.0) {
                    s = wake.wait(s).unwrap_or_else(|e| e.into_inner());
                }
                // Tam ekran oyun, film ya da sunumda kendiliğinden belirmez; konuşurken belirir.
                if !enabled() || (s.state == State::Idle && full_screen()) {
                    s.skip();
                    continue;
                }
            }
            // SAFETY: pencere ve çizim nesneleri bu iş parçacığında oluşturulur, kullanılır ve serbest bırakılır.
            unsafe { appear(show) };
        }
    }

    fn full_screen() -> bool {
        let mut st = 0;
        // SAFETY: yalnızca bir durum değeri okunur.
        unsafe { SHQueryUserNotificationState(&mut st) == 0 && matches!(st, QUNS_BUSY | QUNS_PRESENTATION_MODE | QUNS_RUNNING_D3D_FULL_SCREEN) }
    }

    /// Bulutsu görünür olduğu sürece penceresini açık tutar ve çizer. (Görünmezken pencere yoktur: ileti beklemez, yer
    /// kaplamaz.)
    unsafe fn appear(show: &Mutex<Show>) {
        let class: Vec<u16> = "FerIDEBulutsu\0".encode_utf16().collect();
        let title: Vec<u16> = "FerIDE durumu\0".encode_utf16().collect();
        let instance = GetModuleHandleW(null());
        let mut wc: wm::WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<wm::WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(wm::DefWindowProcW);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        wm::RegisterClassExW(&wc); // ikinci kez kaydedilemez, var olan kullanılır

        // Kullanıcının o an çalıştığı ekranın (farenin olduğu) üst ortası.
        let mut p = POINT { x: 0, y: 0 };
        wm::GetCursorPos(&mut p);
        let monitor = gdi::MonitorFromPoint(p, gdi::MONITOR_DEFAULTTONEAREST);
        let mut mi: gdi::MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<gdi::MONITORINFO>() as u32;
        gdi::GetMonitorInfoW(monitor, &mut mi);
        let (mut dpi, mut dpi_y) = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let size = (SIZE_DIP * dpi / 96) as i32;
        let at = POINT { x: (mi.rcWork.left + mi.rcWork.right - size) / 2, y: mi.rcWork.top };

        // Tıklamaları geçirir, odak almaz, görev çubuğunda ve Alt+Tab'da görünmez.
        let ex = wm::WS_EX_LAYERED | wm::WS_EX_TRANSPARENT | wm::WS_EX_TOPMOST | wm::WS_EX_TOOLWINDOW | wm::WS_EX_NOACTIVATE;
        let hwnd = wm::CreateWindowExW(ex, class.as_ptr(), title.as_ptr(), wm::WS_POPUP, at.x, at.y, size, size, null_mut(), null_mut(), instance, null());
        if hwnd.is_null() {
            tracing::warn!("durum bulutsusu açılamadı: {}", std::io::Error::last_os_error());
            show.lock().unwrap_or_else(|e| e.into_inner()).skip();
            return;
        }
        let screen = gdi::GetDC(null_mut());
        let dc = gdi::CreateCompatibleDC(screen);
        let mut bi: gdi::BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<gdi::BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = size;
        bi.bmiHeader.biHeight = -size; // yukarıdan aşağıya
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bitmap = gdi::CreateDIBSection(dc, &bi, gdi::DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bitmap.is_null() && !bits.is_null() {
            let old = gdi::SelectObject(dc, bitmap);
            let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
            draw_loop(show, hwnd, screen, dc, pixels, size, at);
            gdi::SelectObject(dc, old);
        }
        gdi::DeleteObject(bitmap);
        gdi::DeleteDC(dc);
        gdi::ReleaseDC(null_mut(), screen);
        wm::DestroyWindow(hwnd);
    }

    unsafe fn draw_loop(show: &Mutex<Show>, hwnd: HWND, screen: gdi::HDC, dc: gdi::HDC, pixels: &mut [u32], size: i32, at: POINT) {
        let mut grid = Vec::with_capacity(GRID * GRID);
        let mut shown = false;
        loop {
            {
                let mut s = show.lock().unwrap_or_else(|e| e.into_inner());
                if !s.step(Instant::now(), f32::from_bits(LEVEL.load(Ordering::Relaxed))) {
                    return;
                }
                // Ajan bilgisayarı kullanırken ekranın üstünde onun paneli durur; bulutsu paneli ve ekran görüntüsünü örtmesin.
                if feride_core::agent::computer::panel_visible() {
                    s.opacity = 0.0;
                }
                render(&mut grid, GRID, &s);
            }
            upscale(&grid, GRID, pixels, size as usize);
            let blend = gdi::BLENDFUNCTION { BlendOp: gdi::AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: gdi::AC_SRC_ALPHA as u8 };
            wm::UpdateLayeredWindow(hwnd, screen, &at, &SIZE { cx: size, cy: size }, dc, &POINT { x: 0, y: 0 }, 0, &blend, wm::ULW_ALPHA);
            if !shown {
                shown = true;
                wm::ShowWindow(hwnd, wm::SW_SHOWNOACTIVATE);
            }
            wm::MsgWaitForMultipleObjects(0, null(), 0, FRAME_MS, wm::QS_ALLINPUT);
            let mut msg: wm::MSG = std::mem::zeroed();
            while wm::PeekMessageW(&mut msg, null_mut(), 0, 0, wm::PM_REMOVE) != 0 {
                wm::DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verilen süreyi 40 ms'lik karelerle ilerletir; en son görünürlüğü döner.
    fn run(s: &mut Show, now: &mut Instant, secs: f32) -> f32 {
        for _ in 0..(secs / 0.04) as usize {
            *now += Duration::from_millis(40);
            s.step(*now, 0.5);
        }
        s.opacity
    }

    #[test]
    fn it_appears_only_while_the_window_is_away_and_never_stays_for_nothing() {
        let mut now = Instant::now();
        let mut s = Show::new(now);
        s.set_state(State::Listening, now);
        assert_eq!(run(&mut s, &mut now, 2.0), 0.0, "pencere açıkken görünmez");
        s.set_away(true, now);
        assert_eq!(run(&mut s, &mut now, 60.0), 1.0, "dinlerken durur");
        s.set_state(State::Speaking, now);
        assert_eq!(run(&mut s, &mut now, 60.0), 1.0, "konuşurken durur");
        for (state, secs) in [(State::Idle, 4.0), (State::Working, 12.0), (State::Error, 8.0)] {
            s.set_state(state, now);
            assert_eq!(run(&mut s, &mut now, secs - 1.0), 1.0, "{state:?} görünmeli");
            assert_eq!(run(&mut s, &mut now, 2.5), 0.0, "{state:?} solmalı");
            assert!(!s.step(now, 0.0), "{state:?}: çizim durmalı");
        }
        s.set_state(State::Speaking, now);
        assert_eq!(run(&mut s, &mut now, 1.0), 1.0);
        s.set_away(false, now);
        assert_eq!(run(&mut s, &mut now, 1.5), 0.0, "pencere açılınca kaybolur");
        s.set_away(true, now);
        s.skip();
        assert_eq!(run(&mut s, &mut now, 1.0), 0.0, "atlanan durum görünmez");
        s.set_state(State::Listening, now);
        assert_eq!(run(&mut s, &mut now, 1.0), 1.0, "sonraki durum görünür");
    }

    #[test]
    fn colors_follow_the_state() {
        let n = 32;
        let mut center = vec![];
        for state in [State::Idle, State::Listening, State::Working, State::Speaking, State::Error] {
            let mut now = Instant::now();
            let mut s = Show::new(now);
            s.set_away(true, now);
            s.set_state(state, now);
            run(&mut s, &mut now, 1.0);
            let mut px = vec![];
            render(&mut px, n, &s);
            assert!(px.iter().all(|p| (0.0..=1.0).contains(&p[3]) && p[..3].iter().all(|c| *c <= p[3] + 1e-4)), "önçarpımlı renk");
            assert!(px[0][3] < 0.01, "köşeler saydam");
            let sum = px.iter().fold([0.0f32; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]]);
            center.push(sum); // mavi, yeşil, kırmızı
        }
        let [idle, listen, work, speak, error] = center[..] else { panic!() };
        assert!(idle[0] > 1.4 * idle[2] && idle[0] > idle[1]);
        assert!(listen[1] > 1.3 * listen[0] && listen[1] > 1.3 * listen[2]);
        assert!(work[0] > 1.3 * work[1] && work[2] > 1.1 * work[1]);
        assert!(speak[1] / speak[0] > 0.85 && speak[2] / speak[0] > 0.8);
        assert!(error[2] > 1.4 * error[0] && error[2] > 1.4 * error[1]);
    }

    #[test]
    fn upscaling_keeps_alpha() {
        let mut dst = vec![0; 10 * 10];
        upscale(&[[0.25, 0.5, 1.0, 1.0]; 16], 4, &mut dst, 10);
        assert!(dst.iter().all(|p| *p == 0xFFFF_8040));
    }
}
