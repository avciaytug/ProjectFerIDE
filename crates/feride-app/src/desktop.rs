//! Masaüstü penceresi (tao + wry). Arayüz yerel sunucudan yüklenir; WebView kendi
//! süreçlerinde çizer, bu yüzden arayüzdeki bir çökme çekirdeği (ajan, model) düşürmez.

use std::sync::Arc;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, Window, WindowBuilder};
use wry::{WebContext, WebView, WebViewBuilder};

use crate::SummonEnabled;

pub enum UserEvent {
    Quit,
    /// Her yerden çağırma kısayolu (ör. Ctrl+Alt+Boşluk) basıldı: arayüz dinlemeye geçer.
    #[cfg_attr(not(windows), allow(dead_code))] // kısayol yalnızca Windows'ta kaydedilir
    Summon,
    /// Arayüz pencerenin öne gelmesini istedi (`window.ipc.postMessage('show')`).
    Show,
    /// Gömülü tarayıcı komutu (bkz. `webhost`).
    #[cfg(windows)]
    Browser(feride_core::browser::embedded::HostCmd),
}

/// Pencere başlığı ve boyutları (ana uygulama ya da kurulum sihirbazı).
pub struct WindowSpec {
    pub title: String,
    pub size: (f64, f64),
    pub min_size: (f64, f64),
}

impl WindowSpec {
    pub fn main() -> Self {
        Self { title: format!("FerIDE {}", feride_core::DISPLAY_VERSION), size: (1440.0, 900.0), min_size: (900.0, 600.0) }
    }
    pub fn installer() -> Self {
        Self { title: "FerIDE kurulumu".into(), size: (900.0, 780.0), min_size: (640.0, 560.0) }
    }
}

/// Pencereyi açar ve kapanana kadar bekler. WebView açılamazsa `Err` döner
/// (çağıran taraf arayüzü varsayılan tarayıcıda açar). `browser` verilirse (ana pencere) tarayıcı sekmeleri bu
/// pencerenin içinde açılır (Windows). `summon` verilirse her yerden çağırma kısayolu (Windows) etkin olur.
#[allow(clippy::too_many_arguments)]
pub fn run(
    url: String,
    origin: String,
    data_dir: std::path::PathBuf,
    spec: WindowSpec,
    browser: Option<Arc<feride_core::browser::BrowserManager>>,
    summon: Option<SummonEnabled>,
    quit: Arc<tokio::sync::Notify>,
    on_exit: impl FnOnce() + 'static,
) -> anyhow::Result<()> {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    // Arayüzden "Kapat" gelirse pencereyi kapat.
    std::thread::spawn({
        let quit = quit.clone();
        move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(quit.notified());
            let _ = proxy.send_event(UserEvent::Quit);
        }
    });

    let mut wb = WindowBuilder::new()
        .with_title(spec.title)
        .with_inner_size(LogicalSize::new(spec.size.0, spec.size.1))
        .with_min_inner_size(LogicalSize::new(spec.min_size.0, spec.min_size.1))
        .with_window_icon(Some(app_icon()));
    // Test kancası: pencere ekranın dışında, odaksız ve görev çubuğunda simgesiz açılır (otomatik denemeler kullanıcının
    // çalışmasını bölmesin). tao ekran dışındaki bir başlangıç konumunu yok sayıp pencereyi ekrana koyar; bu yüzden
    // pencere gizli oluşturulur, taşındıktan sonra gösterilir.
    let offscreen = std::env::var("FERIDE_TEST_WINDOW").as_deref() == Ok("offscreen");
    if offscreen {
        wb = wb.with_visible(false).with_focused(false);
        #[cfg(windows)]
        {
            wb = tao::platform::windows::WindowBuilderExtWindows::with_skip_taskbar(wb, true);
        }
    }
    let window = wb.build(&event_loop)?;
    if offscreen {
        window.set_outer_position(tao::dpi::PhysicalPosition::new(-10000, -10000));
        window.set_visible(true);
        #[cfg(windows)]
        never_activate(&window);
    }

    let mut ctx = WebContext::new(Some(data_dir));
    // Sesler (ör. "Hey Feride" duyulunca verilen yanıt) pencereye tıklanmadan da çalabilmeli. Aynı veri klasörünü
    // farklı tarayıcı ayarlarıyla kullanan başka bir FerIDE penceresi açıksa (ör. güncelleme sırasında eski sürüm)
    // WebView2 ortamı kurulamaz: o zaman bu ayar olmadan yeniden denenir.
    // WebView2 açılırken odağı kendisi alır; denemede almaz (önde açık olan oyunun tuşları deneme penceresine gidiyordu).
    let builder = webview_builder(&mut ctx, &url, &origin, true, event_loop.create_proxy()).with_focused(!offscreen);
    let webview = match build_webview(&window, builder) {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!("WebView açılamadı ({e}); kendiliğinden ses çalma izni olmadan yeniden deneniyor");
            let builder = webview_builder(&mut ctx, &url, &origin, false, event_loop.create_proxy()).with_focused(!offscreen);
            build_webview(&window, builder)?
        }
    };
    // Mikrofon: FerIDE'nin kendi sayfası için izin sorulmadan verilir (yerel sunucunun bağlantı noktası her açılışta
    // değiştiğinden WebView2 her seferinde yeniden soruyordu; "Hey Feride" pencere görünmezken de başlayabilmeli).
    #[cfg(windows)]
    allow_microphone(&webview, &origin);
    #[cfg(windows)]
    if let Some(enabled) = summon {
        summon_hotkey(event_loop.create_proxy(), enabled);
    }
    #[cfg(not(windows))]
    drop(summon);

    // Tarayıcı sekmeleri bu pencerenin içinde (Windows: WebView2).
    #[cfg(windows)]
    let mut tabs = browser.map(|mgr| {
        mgr.set_host(Arc::new(crate::webhost::BrowserHost::new(event_loop.create_proxy())));
        crate::webhost::Tabs::new(mgr)
    });
    #[cfg(not(windows))]
    drop(browser);

    let mut on_exit = Some(on_exit);
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let _keep = (&webview, &ctx, &window);
        match event {
            #[cfg(windows)]
            Event::UserEvent(UserEvent::Browser(cmd)) => {
                if let Some(t) = tabs.as_mut() {
                    t.handle(&window, cmd);
                }
            }
            Event::UserEvent(UserEvent::Summon) => {
                // Pencere öne getirilmez: kullanıcı başka bir uygulamadayken Feride arka planda dinler ve konuşur.
                let _ = webview.evaluate_script("window.FerideSummon && window.FerideSummon()");
            }
            Event::UserEvent(UserEvent::Show) if !offscreen => {
                window.set_visible(true);
                window.set_minimized(false);
                window.set_focus();
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } | Event::UserEvent(UserEvent::Quit) => {
                // Temizlik (modelin okuduğu sohbetin diske yazılması dahil) birkaç saniye sürebilir: pencere donmuş görünmesin.
                window.set_visible(false);
                if let Some(f) = on_exit.take() {
                    f();
                }
                // Temizlik bitti (alt süreçler kapatıldı, kilit dosyası silindi). Pencere/WebView
                // sökümü sırasında tao'nun "cannot move state from Destroyed" paniğine düşmemek için
                // süreç doğrudan sonlandırılır.
                *control_flow = ControlFlow::Exit;
                std::process::exit(0);
            }
            _ => {}
        }
    });
}

fn webview_builder<'a>(ctx: &'a mut WebContext, url: &str, origin: &str, autoplay: bool, proxy: EventLoopProxy<UserEvent>) -> WebViewBuilder<'a> {
    let origin_nav = origin.to_string();
    let builder = WebViewBuilder::new_with_web_context(ctx)
        .with_url(url)
        .with_devtools(cfg!(debug_assertions))
        .with_autoplay(autoplay)
        // Arayüzden pencereye kısa istekler (yalnızca FerIDE'nin kendi sayfası bu pencerede açılır).
        .with_ipc_handler(move |req: wry::http::Request<String>| {
            if req.body() == "show" {
                let _ = proxy.send_event(UserEvent::Show);
            }
        })
        .with_navigation_handler(move |target: String| {
            // Yalnızca FerIDE'nin kendi adresi pencerede açılır; dış bağlantılar sistem tarayıcısında.
            if target.starts_with(&origin_nav) || target.starts_with("about:") || target.starts_with("data:") || target.starts_with("blob:") {
                true
            } else {
                if target.starts_with("http://") || target.starts_with("https://") {
                    let _ = open::that_detached(&target);
                }
                false
            }
        })
        .with_new_window_req_handler(move |target: String, _features| {
            if target.starts_with("http://") || target.starts_with("https://") {
                let _ = open::that_detached(&target);
            }
            wry::NewWindowResponse::Deny
        });
    // WebView2'nin tarayıcı kısayolları kapalı: Ctrl+J (indirilenler), Ctrl+P (yazdır), F5 (yenile), Alt+← (geri)…
    // FerIDE'nin kendi kısayollarıyla çakışıyordu. Ctrl+J sohbet odak modunu açarken WebView2 arkada indirilenler
    // penceresini de açıp klavye odağını alıyordu; yazılanlar sohbete gitmiyordu. Tuşlar arayüze yine ulaşır.
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows;
        builder.with_browser_accelerator_keys(false)
    };
    builder
}

/// Deneme penceresi hiç etkinleşmez ve Alt+Tab listesinde görünmez. Yoksa kullanıcının önündeki program kapanınca Windows sıradaki
/// pencere olarak onu etkinleştiriyor, tuşlar görünmeyen pencereye gidiyordu.
#[cfg(windows)]
fn never_activate(window: &Window) {
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };
    let hwnd = window.hwnd() as windows_sys::Win32::Foundation::HWND;
    // SAFETY: pencere bu iş parçacığında oluşturuldu ve açık.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize);
    }
}

fn build_webview(window: &Window, builder: WebViewBuilder) -> anyhow::Result<WebView> {
    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(window)?;
    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().ok_or_else(|| anyhow::anyhow!("GTK kutusu yok"))?;
        builder.build_gtk(vbox)?
    };
    Ok(webview)
}

/// FerIDE'nin kendi sayfasının mikrofon isteğine izin verir (başka izinler ve başka adresler WebView2'nin olağan
/// davranışıyla sorulur).
#[cfg(windows)]
fn allow_microphone(webview: &WebView, origin: &str) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    };
    use webview2_com::{take_pwstr, PermissionRequestedEventHandler};
    use windows::core::PWSTR;
    use wry::WebViewExtWindows;
    let origin = origin.to_string();
    // SAFETY: WebView2 nesneleri yalnızca bu (arayüz) iş parçacığında kullanılır.
    let r: windows::core::Result<()> = unsafe {
        webview.controller().CoreWebView2().and_then(|core| {
            let handler = PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                args.PermissionKind(&mut kind)?;
                let mut uri = PWSTR::null();
                args.Uri(&mut uri)?;
                let uri = take_pwstr(uri);
                if kind == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE && (uri == origin || uri.starts_with(&format!("{origin}/"))) {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
                }
                Ok(())
            }));
            let mut token = 0i64;
            core.add_PermissionRequested(&handler, &mut token)
        })
    };
    if let Err(e) = r {
        tracing::warn!("mikrofon izni ayarlanamadı: {e}");
    }
}

/// Her yerden çağırma kısayolu. Seçenekler sırayla denenir ve ilk boştaki kullanılır (Ctrl+Alt+Boşluk başka bir
/// uygulamada kayıtlıysa Windows+Alt+Boşluk, o da doluysa Ctrl+Shift+Alt+F). Kendi iş parçacığında Windows
/// kısayolu olarak kaydedilir; ayar kapatılınca bırakılır (başka uygulamalar kullanabilsin). Hiçbiri alınamazsa
/// ara ara yeniden denenir.
#[cfg(windows)]
fn summon_hotkey(proxy: EventLoopProxy<UserEvent>, enabled: SummonEnabled) {
    let _ = std::thread::Builder::new().name("feride-hotkey".into()).spawn(move || {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_SPACE,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjects, PeekMessageW, MSG, PM_REMOVE, QS_ALLINPUT, WM_HOTKEY};
        const ID: i32 = 0x4645;
        const KEYS: [(u32, u32, &str); 3] = [
            (MOD_CONTROL | MOD_ALT, VK_SPACE as u32, "Ctrl+Alt+Boşluk"),
            (MOD_WIN | MOD_ALT, VK_SPACE as u32, "Windows+Alt+Boşluk"),
            (MOD_CONTROL | MOD_SHIFT | MOD_ALT, 0x46, "Ctrl+Shift+Alt+F"),
        ];
        let set = |key: &str, taken: bool| {
            if let Ok(mut k) = crate::SUMMON_KEY.lock() {
                *k = (key.to_string(), taken);
            }
        };
        let mut registered = false;
        let mut warned = false;
        let mut next_try = std::time::Instant::now();
        loop {
            let want = enabled();
            // SAFETY: kısayol bu iş parçacığına kaydedilir ve iletileri yine bu iş parçacığında okunur.
            unsafe {
                if want && !registered && std::time::Instant::now() >= next_try {
                    for (mods, vk, name) in KEYS {
                        if RegisterHotKey(std::ptr::null_mut(), ID, mods | MOD_NOREPEAT, vk) != 0 {
                            registered = true;
                            set(name, false);
                            tracing::info!("her yerden çağırma kısayolu: {name}");
                            break;
                        }
                    }
                    if !registered {
                        set("", true);
                        next_try = std::time::Instant::now() + std::time::Duration::from_secs(30);
                        if !warned {
                            warned = true;
                            tracing::warn!("her yerden çağırma kısayolu alınamadı: seçeneklerin hepsi başka uygulamalarda kayıtlı");
                        }
                    }
                } else if !want && (registered || warned) {
                    if registered {
                        UnregisterHotKey(std::ptr::null_mut(), ID);
                    }
                    registered = false;
                    warned = false;
                    next_try = std::time::Instant::now();
                    set("", false);
                }
                MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 1000, QS_ALLINPUT);
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_HOTKEY && msg.wParam == ID as usize && proxy.send_event(UserEvent::Summon).is_err() {
                        return;
                    }
                }
            }
        }
    });
}

/// Uygulama simgesi (çalışma zamanında çizilir: mor-turkuaz degrade üzerinde "F").
fn app_icon() -> Icon {
    const N: u32 = 64;
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 / N as f32, y as f32 / N as f32);
            let r = 8.0 / 64.0;
            let inside = {
                let cx = fx.clamp(r, 1.0 - r);
                let cy = fy.clamp(r, 1.0 - r);
                ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt() <= r
            };
            if !inside {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let t = (fx + fy) / 2.0;
            let mut c = [(124.0 * (1.0 - t) + 34.0 * t) as u8, (92.0 * (1.0 - t) + 211.0 * t) as u8, (255.0 * (1.0 - t) + 238.0 * t) as u8, 255];
            // "F" harfi
            let in_stem = (0.30..0.42).contains(&fx) && (0.22..0.80).contains(&fy);
            let in_top = (0.30..0.72).contains(&fx) && (0.22..0.33).contains(&fy);
            let in_mid = (0.30..0.64).contains(&fx) && (0.46..0.56).contains(&fy);
            if in_stem || in_top || in_mid {
                c = [255, 255, 255, 255];
            }
            rgba.extend_from_slice(&c);
        }
    }
    Icon::from_rgba(rgba, N, N).expect("simge")
}
