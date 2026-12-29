//! FerIDE beta v5.4 — tek çalıştırılabilir dosya.
//!
//! `feride`               masaüstü uygulaması
//! `feride serve`         başsız sunucu (tarayıcıdan bağlanılır)
//! `feride doctor`        bağımlılık ve donanım tanısı
//! `feride setup [id…]`   eksik bağımlılıkları kurar
//! `feride install`       kurulum sihirbazı (program ve veri klasörü seçimi)
//! `feride uninstall`     FerIDE'yi kaldırır
//! `feride update`        GitHub'daki yeni sürümü indirip kurar
//! `feride mcp`           MCP sunucusu (stdio): Claude Code gibi istemciler açık FerIDE'ye iş verir

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod installer;
#[cfg(any(all(feature = "desktop", windows), test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod nebula;
mod rpc;
mod server;
#[cfg(feature = "desktop")]
mod desktop;
#[cfg(all(feature = "desktop", windows))]
mod webhost;

use clap::{Parser, Subcommand};
use std::io::Write;
use std::sync::Arc;

use feride_core::paths::Paths;
use feride_core::Core;

/// Her yerden çağırma kısayolu açık mı (ayardan okunur; bkz. `desktop::run`).
pub(crate) type SummonEnabled = Arc<dyn Fn() -> bool + Send + Sync>;

/// Her yerden çağırma kısayolunun durumu (arayüz `app.hotkey` ile okur): kayıtlı kısayolun adı ("" = kayıtlı
/// değil) ve ayar açık olduğu halde hiçbir seçeneğin alınamadığı (hepsi başka uygulamalarda) bilgisi.
pub(crate) static SUMMON_KEY: std::sync::Mutex<(String, bool)> = std::sync::Mutex::new((String::new(), false));

/// Tepside gizli duran pencere: FerIDE arka planda (`--background`) başladı ya da pencere X ile kapatıldı.
pub(crate) enum HiddenWindow {
    /// Gizli pencere yok: pencere açık ya da FerIDE penceresiz çalışıyor.
    None,
    /// Pencere hazırlanıyor (bilgisayar açılırken birkaç saniye sürebilir). `true`: bu sırada gösterilmesi istendi.
    Starting(bool),
    /// Gizli; işlev pencereyi gösterir.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    Ready(Box<dyn Fn() + Send>),
}
pub(crate) static HIDDEN_WINDOW: std::sync::Mutex<HiddenWindow> = std::sync::Mutex::new(HiddenWindow::None);

pub(crate) fn set_hidden_window(w: HiddenWindow) -> HiddenWindow {
    std::mem::replace(&mut *HIDDEN_WINDOW.lock().unwrap_or_else(|e| e.into_inner()), w)
}

/// Pencere tepside gizli mi? (Arayüz bildirimleri Windows'a gönderir.)
pub(crate) fn window_hidden() -> bool {
    !matches!(*HIDDEN_WINDOW.lock().unwrap_or_else(|e| e.into_inner()), HiddenWindow::None)
}

/// Gizli pencereyi gösterir (hazırlanıyorsa hazır olunca); gizli pencere yoksa `false`.
pub(crate) fn show_hidden_window() -> bool {
    match &mut *HIDDEN_WINDOW.lock().unwrap_or_else(|e| e.into_inner()) {
        HiddenWindow::None => return false,
        HiddenWindow::Starting(show) => *show = true,
        HiddenWindow::Ready(show) => show(),
    }
    true
}

#[derive(Parser)]
#[command(name = "feride", version = feride_core::VERSION, about = "FerIDE — yerel yapay zeka geliştirme ortamı")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    /// Güncellemeden sonra yeniden başlarken: önceki süreç kapanana kadar bekle.
    #[arg(long, hide = true, global = true)]
    restart_after: Option<u32>,
    /// Pencereyi açmadan, yalnızca sistem tepsisinde başla (bilgisayar açılınca böyle başlatılır).
    #[arg(long)]
    background: bool,
}

#[derive(Subcommand)]
enum Cmd {
    /// Başsız sunucu: arayüze tarayıcıdan bağlanılır.
    Serve {
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Dinlenecek adres. Varsayılan yalnızca bu bilgisayar (127.0.0.1).
        #[arg(long, default_value = "127.0.0.1")]
        listen: String,
        /// Adresi varsayılan tarayıcıda aç.
        #[arg(long)]
        open: bool,
    },
    /// Bağımlılık ve donanım durumunu yazdırır.
    Doctor,
    /// Eksik bağımlılıkları kurar (kimlik verilmezse yalnızca zorunlular).
    Setup { ids: Vec<String> },
    /// FerIDE'yi kurar ya da günceller. Seçenek verilmezse kurulum sihirbazı açılır.
    Install {
        /// Program klasörü (feride.exe buraya kopyalanır).
        #[arg(long)]
        dir: Option<std::path::PathBuf>,
        /// Veri klasörü: modeller, araçlar, ses paketi, sohbetler, ayarlar.
        #[arg(long)]
        data: Option<std::path::PathBuf>,
        /// Sihirbazı açmadan kur (verilmeyen klasörler için varsayılanlar).
        #[arg(long)]
        yes: bool,
        /// FerIDE zaten kuruluysa sormadan yerinde güncelle.
        #[arg(long)]
        update: bool,
        /// Masaüstü ve menü kısayolu oluşturma.
        #[arg(long)]
        no_shortcuts: bool,
        /// Komut satırı (PATH) kaydı yapma.
        #[arg(long)]
        no_path: bool,
        /// Kurulumdan sonra FerIDE'yi açma.
        #[arg(long)]
        no_launch: bool,
        /// Pencere açmadan sihirbaz adresini yazdır.
        #[arg(long, hide = true)]
        print_url: bool,
    },
    /// FerIDE'yi kaldırır (kısayollar, kayıt ve program dosyaları; isteğe bağlı olarak veriler).
    Uninstall {
        /// Sormadan kaldır.
        #[arg(long)]
        yes: bool,
        /// Modelleri, sohbetleri, indirilen araçları ve ayarları da sil.
        #[arg(long)]
        purge: bool,
        #[arg(long, hide = true)]
        wait_pid: Option<u32>,
        #[arg(long, hide = true)]
        notify: bool,
        /// Geçici klasördeki kaldırıcı kopyası için: kaldırılacak program klasörü.
        #[arg(long, hide = true)]
        from_dir: Option<std::path::PathBuf>,
    },
    /// GitHub'da yeni sürüm varsa indirip kurar (açık FerIDE yeniden başlatılınca geçerli olur).
    Update {
        /// Yalnızca denetle, kurma.
        #[arg(long)]
        check: bool,
    },
    /// MCP sunucusu (stdio): Claude Code gibi MCP istemcileri açık FerIDE'ye görev verir ve soru sorar.
    /// İstemcinin yapılandırmasına komut olarak yazılır; elle çalıştırılmaz.
    Mcp,
    /// Kurulum'daki yönetici adımı: FerIDE bunu kendisini yönetici olarak (UAC onayıyla) açarak çalıştırır.
    #[command(hide = true)]
    AdminSetup {
        /// Kurulacak Visual C++ çalışma zamanı (vc_redist).
        #[arg(long)]
        vcredist: Option<std::path::PathBuf>,
        /// Windows'ta uzun yolları aç.
        #[arg(long)]
        longpaths: bool,
        /// Sonuçların yazılacağı dosya.
        #[arg(long)]
        result: std::path::PathBuf,
    },
}

/// Yönetici olarak açılan FerIDE'nin yaptığı tek seferlik sistem ayarları. Sonuçlar `result` dosyasına
/// "ad=çıkış_kodu" satırları olarak yazılır (0: başarılı).
fn admin_setup(vcredist: Option<std::path::PathBuf>, longpaths: bool, result: &std::path::Path) -> i32 {
    let mut log: Vec<String> = vec![];
    if let Some(v) = vcredist {
        let run = |mode: &str| {
            std::process::Command::new(&v)
                .args([mode, "/quiet", "/norestart"])
                .status()
                .ok()
                .and_then(|s| s.code())
                .unwrap_or(-1)
        };
        let mut code = run("/install");
        // Kayıtlarda kurulu görünüp dosyaları eksik ya da eskiyse (başka bir program üzerine yazmış) kurucu bir şey
        // yapmaz; onarım dosyaları yeniler. 3010/1641: yeniden başlatma bekleniyor.
        if !matches!(code, 3010 | 1641) && !feride_core::deps::vcruntime_installed() {
            code = run("/repair");
        }
        log.push(format!("vcredist={code}"));
    }
    if longpaths {
        #[cfg(windows)]
        let code = match feride_core::winint::enable_long_paths() {
            Ok(()) => 0,
            Err(e) => e.raw_os_error().unwrap_or(-1),
        };
        #[cfg(not(windows))]
        let code = 0;
        log.push(format!("longpaths={code}"));
    }
    let _ = std::fs::write(result, log.join("\n"));
    0
}

fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn init_logging(paths: &Paths, to_stderr: bool, file_name: &str) -> tracing_appender::non_blocking::WorkerGuard {
    use tracing_subscriber::{fmt, prelude::*, EnvFilter};
    let file = tracing_appender::rolling::daily(paths.logs(), file_name);
    let (nb, guard) = tracing_appender::non_blocking(file);
    let filter = EnvFilter::try_from_env("FERIDE_LOG").unwrap_or_else(|_| EnvFilter::new("info,hyper=warn,reqwest=warn"));
    let reg = tracing_subscriber::registry().with(filter).with(fmt::layer().with_writer(nb).with_ansi(false));
    if to_stderr {
        reg.with(fmt::layer().with_writer(std::io::stderr)).init();
    } else {
        reg.init();
    }
    guard
}

/// Tek örnek kilidi: aynı anda iki FerIDE çekirdeği aynı verileri yazmasın.
fn instance_lock(paths: &Paths) -> Option<std::fs::File> {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(paths.run().join("instance.lock"))
        .ok()?;
    match f.try_lock() {
        Ok(()) => Some(f),
        Err(_) => None,
    }
}

fn instance_file(paths: &Paths) -> std::path::PathBuf {
    paths.run().join("instance.json")
}

fn write_instance(paths: &Paths, port: u16, token: &str) {
    let data = serde_json::json!({"port": port, "token": token, "pid": std::process::id()});
    let _ = feride_core::util::write_atomic(&instance_file(paths), data.to_string().as_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(instance_file(paths), std::fs::Permissions::from_mode(0o600));
    }
}

fn main() {
    // Alt süreçlerde (llama-server, ses motorları) Windows hata pencereleri açılmasın; hata çıkış koduna dönüşür.
    feride_core::winsec::suppress_error_dialogs();
    let cli = Cli::parse();
    // MCP sunucusunun standart girdi/çıktısı istemciye bağlı borulardır: konsola bağlanılmaz, günlük yalnızca dosyaya.
    let mcp = matches!(cli.cmd, Some(Cmd::Mcp));
    if cli.cmd.is_some() && !mcp {
        attach_console();
    }
    if let Some(pid) = cli.restart_after {
        // Eski sürüm kapanıp tek örnek kilidini bırakana kadar bekle.
        feride_core::update::wait_for_exit(pid, std::time::Duration::from_secs(60));
    }
    // Yönetici adımı: yalnızca istenen sistem ayarını yapıp çıkar (günlük, sunucu, pencere yok).
    if let Some(Cmd::AdminSetup { vcredist, longpaths, result }) = &cli.cmd {
        std::process::exit(admin_setup(vcredist.clone(), *longpaths, result));
    }
    // Kurulum ve kaldırma veri klasörüne dokunmadan çalışır (kullanıcı henüz yer seçmemiş olabilir).
    match cli.cmd {
        Some(Cmd::Install { dir, data, yes, update, no_shortcuts, no_path, no_launch, print_url }) => {
            let _g = installer::init_logging();
            std::process::exit(installer::cli_install(installer::InstallArgs {
                dir,
                data,
                yes,
                update,
                no_shortcuts,
                no_path,
                no_launch,
                print_url,
            }));
        }
        Some(Cmd::Uninstall { yes, purge, wait_pid, notify, from_dir }) => {
            let _g = installer::init_logging();
            std::process::exit(installer::cli_uninstall(installer::UninstallArgs { yes, purge, wait_pid, notify, from_dir }));
        }
        None if installer::should_offer_install() => {
            // Kurulmamış bir kopya açıldı (ör. indirilenlerden): önce kurulum sihirbazı.
            let _g = installer::init_logging();
            std::process::exit(installer::run_wizard(false, false, false));
        }
        _ => {}
    }
    let paths = Paths::detect();
    let _guard = init_logging(&paths, cli.cmd.is_some() && !mcp, if mcp { "feride-mcp.log" } else { "feride.log" });
    std::panic::set_hook(Box::new(|info| {
        tracing::error!("beklenmedik hata: {info}");
        eprintln!("FerIDE beklenmedik bir hatayla karşılaştı: {info}");
    }));
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("feride").build().expect("çalışma zamanı");

    match cli.cmd {
        Some(Cmd::Install { .. }) | Some(Cmd::Uninstall { .. }) => unreachable!("yukarıda işlendi"),
        Some(Cmd::Doctor) => rt.block_on(doctor(paths)),
        Some(Cmd::Update { check }) => std::process::exit(rt.block_on(update_cmd(paths, check))),
        Some(Cmd::AdminSetup { .. }) => unreachable!("yukarıda işlendi"),
        Some(Cmd::Setup { ids }) => rt.block_on(setup(paths, ids)),
        Some(Cmd::Mcp) => {
            let cfg = feride_core::mcp_server::Config::detect(&paths);
            tracing::info!("MCP sunucusu başladı; FerIDE aranacak veri klasörleri: {:?}", cfg.data_dirs);
            let code = match rt.block_on(feride_core::mcp_server::serve_stdio(cfg)) {
                Ok(()) => 0,
                Err(e) => {
                    tracing::error!("MCP sunucusu: {e:#}");
                    1
                }
            };
            // Süren araç çağrıları beklenmez (FerIDE'deki görevler FerIDE'de sürer).
            rt.shutdown_timeout(std::time::Duration::from_millis(500));
            drop(_guard);
            std::process::exit(code);
        }
        Some(Cmd::Serve { port, listen, open }) => {
            let Some(_lock) = instance_lock(&paths) else {
                eprintln!("FerIDE zaten çalışıyor.");
                std::process::exit(1);
            };
            if listen != "127.0.0.1" && listen != "localhost" {
                eprintln!("UYARI: FerIDE {listen} adresinde dinliyor; jetona sahip herkes bu bilgisayarda komut çalıştırabilir.");
            }
            std::thread::spawn(feride_core::install::after_update);
            rt.block_on(async move {
                let core = Core::new(paths.clone());
                core.start_background(false);
                let s = server::start(core.clone(), &listen, port, false).await.expect("sunucu başlatılamadı");
                write_instance(&paths, s.port, &s.token);
                let url = format!("http://127.0.0.1:{}/#token={}", s.port, s.token);
                println!("FerIDE {} hazır: {url}", feride_core::DISPLAY_VERSION);
                let _ = std::io::stdout().flush();
                if open {
                    let _ = open::that_detached(&url);
                }
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = s.quit.notified() => {}
                }
                let _ = std::fs::remove_file(instance_file(&paths));
                core.shutdown();
            });
        }
        None => run_desktop(rt, paths, cli.background),
    }
}

fn run_desktop(rt: tokio::runtime::Runtime, paths: Paths, background: bool) {
    // Eski kurulum betiğiyle kurulmuş kopya: install.json ve "Uygulamalar" kaldırma kaydı arka planda eklenir.
    if let Some(info) = feride_core::install::running_installed() {
        if feride_core::install::info_in(&info.install_dir).is_none() {
            std::thread::spawn(move || feride_core::install::adopt_legacy(&info));
        }
    }
    if background {
        tracing::info!("bilgisayar açılışında başlatıldı ({})", feride_core::autostart::BACKGROUND_FLAG);
        feride_core::autostart::note_start(&paths);
    }
    let mut lock = instance_lock(&paths);
    // Kilit dolu ama adres dosyası yok: önceki FerIDE kapanıyor (modelin okuduğu sohbeti diske yazıyor) ya da daha yeni
    // açılıyor. Birincisinde kilidi bırakması, ikincisinde adresini yazması beklenir.
    let since = std::time::Instant::now();
    while lock.is_none() && !instance_file(&paths).exists() && since.elapsed() < std::time::Duration::from_secs(30) {
        std::thread::sleep(std::time::Duration::from_millis(150));
        lock = instance_lock(&paths);
    }
    if lock.is_none() {
        // Zaten açık bir FerIDE var. Bilgisayar açılırken başlatıldıysa yapılacak bir şey yok; penceresi tepside
        // gizliyse o gösterilir, değilse yeni bir pencere açılır.
        if background || rt.block_on(feride_core::mcp_server::call_running(&paths.data, "app.show")).is_ok_and(|v| v == true) {
            return;
        }
        if let Ok(b) = std::fs::read(instance_file(&paths)) {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b) {
                if let (Some(port), Some(token)) = (v["port"].as_u64(), v["token"].as_str()) {
                    let url = format!("http://127.0.0.1:{port}/#token={token}");
                    open_window_or_browser(&paths, url, format!("http://127.0.0.1:{port}"), None, None, None, Arc::new(tokio::sync::Notify::new()), || {});
                }
            }
        }
        return;
    }
    // Uygulama içi güncellemeden sonraki ilk açılış: eski program dosyası silinir, kurulum kaydındaki sürüm yenilenir.
    std::thread::spawn(feride_core::install::after_update);
    std::thread::spawn(feride_core::autostart::upgrade);
    let core = rt.block_on(async {
        let core = Core::new(paths.clone());
        core.start_background(background);
        core
    });
    if background {
        set_hidden_window(HiddenWindow::Starting(false));
    }
    let started = rt.block_on(server::start(core.clone(), "127.0.0.1", 0, true)).expect("yerel sunucu başlatılamadı");
    write_instance(&paths, started.port, &started.token);
    let origin = format!("http://127.0.0.1:{}", started.port);
    let url = format!("{origin}/#token={}", started.token);
    tracing::info!("FerIDE {} başladı ({origin})", feride_core::DISPLAY_VERSION);

    let core_exit = core.clone();
    let quit = started.quit.clone();
    let inst = instance_file(&paths);
    // Pencere döngüsü süreci doğrudan sonlandırır; temizlik burada yapılır.
    let core_hotkey = core.clone();
    let summon: SummonEnabled = Arc::new(move || core_hotkey.settings().voice.summon_hotkey);
    let (core_close, core_nebula) = (core.clone(), core.clone());
    let tray = Tray {
        start_hidden: background,
        keep_on_close: Arc::new(move || core_close.settings().window.close_to_tray),
        nebula: Arc::new(move || core_nebula.settings().window.nebula),
    };
    let used_browser = open_window_or_browser(&paths, url, origin, Some(tray), Some(core.browser.clone()), Some(summon), quit.clone(), move || {
        // Adres dosyası önce silinir: bu sırada açılan bir FerIDE kapanmakta olana bağlanmaz, kapanmasını bekler.
        let _ = std::fs::remove_file(&inst);
        core_exit.shutdown();
    });
    if used_browser {
        // Pencere açılamadı: tarayıcı modunda "Kapat"a basılana kadar çalış.
        rt.block_on(async {
            tokio::select! {
                _ = quit.notified() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        });
        let _ = std::fs::remove_file(instance_file(&paths));
        core.shutdown();
    }
    drop(lock);
    rt.shutdown_timeout(std::time::Duration::from_secs(2));
    std::process::exit(0);
}

/// Sistem tepsisindeki (saatin yanı) simge. Kurulum sihirbazında ve açık FerIDE'ye bağlanan ikinci pencerede yoktur.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub(crate) struct Tray {
    /// Pencere kullanıcı isteyene kadar açılmaz.
    pub start_hidden: bool,
    /// Pencere X ile kapatılınca FerIDE tepside çalışmayı sürdürsün mü (ayardan okunur)?
    pub keep_on_close: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Pencere açık değilken durum bulutsusu gösterilsin mi (ayardan okunur)?
    pub nebula: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// Pencereyi açar; açamazsa arayüzü tarayıcıda açar ve `true` döner.
#[allow(unused_variables, clippy::too_many_arguments)]
fn open_window_or_browser(
    paths: &Paths,
    url: String,
    origin: String,
    tray: Option<Tray>,
    browser: Option<Arc<feride_core::browser::BrowserManager>>,
    summon: Option<SummonEnabled>,
    quit: Arc<tokio::sync::Notify>,
    on_exit: impl FnOnce() + 'static,
) -> bool {
    #[cfg(feature = "desktop")]
    {
        match desktop::run(url.clone(), origin, paths.cache().join("webview"), desktop::WindowSpec::main(tray), browser, summon, quit, on_exit) {
            Ok(()) => return false,
            Err(e) => tracing::error!("pencere açılamadı ({e}); arayüz tarayıcıda açılıyor"),
        }
    }
    set_hidden_window(HiddenWindow::None);
    let _ = open::that_detached(&url);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_request_is_not_lost_while_the_hidden_window_is_starting() {
        assert!(!window_hidden() && !show_hidden_window(), "gizli pencere yokken yeni pencere açılmalı");
        set_hidden_window(HiddenWindow::Starting(false));
        assert!(window_hidden() && show_hidden_window());
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(matches!(set_hidden_window(HiddenWindow::Ready(Box::new(move || tx.send(()).unwrap()))), HiddenWindow::Starting(true)));
        assert!(show_hidden_window() && rx.try_recv().is_ok());
        set_hidden_window(HiddenWindow::None);
        assert!(!show_hidden_window());
    }
}

async fn update_cmd(paths: Paths, check_only: bool) -> i32 {
    use feride_core::update::{is_newer, Updater};
    let up = Updater::new(paths, feride_core::events::EventBus::new());
    let st = up.status();
    println!("FerIDE {}", st.current);
    if !st.updatable {
        println!("{}", st.message.unwrap_or_default());
        return 1;
    }
    let c = match up.latest().await {
        Ok(Some(c)) => c,
        Ok(None) => {
            println!("Bu platform için yayınlanmış bir sürüm bulunamadı.");
            return 0;
        }
        Err(e) => {
            println!("Denetlenemedi: {e}");
            return 1;
        }
    };
    if !is_newer(&c.version, &st.current) {
        println!("Güncel (GitHub'daki en yeni sürüm {}).", c.version);
        return 0;
    }
    println!("Yeni sürüm: {} — {}", c.version, c.page_url);
    if check_only {
        return 0;
    }
    println!("İndiriliyor, doğrulanıyor ve kuruluyor…");
    up.run_once().await;
    let s = up.status();
    if s.state == "ready" {
        println!("FerIDE {} kuruldu. Açık bir FerIDE varsa yeniden başlatınca geçerli olur.", c.version);
        0
    } else {
        println!("{}", s.message.unwrap_or_else(|| "Kurulamadı.".into()));
        1
    }
}

async fn doctor(paths: Paths) {
    let core = Core::new(paths.clone());
    let s = core.settings();
    println!("FerIDE {} ({})", feride_core::DISPLAY_VERSION, feride_core::VERSION);
    match feride_core::install::running_installed() {
        Some(i) => println!("Program klasörü: {} (kurulu)", i.install_dir.display()),
        None => println!("Program klasörü: {} (kurulmadan çalışıyor)", feride_core::install::current_exe_dir().unwrap_or_default().display()),
    }
    println!("Veri klasörü: {}", paths.data.display());
    println!("Kabuk: {}", feride_core::shell::Shell::detect(&paths, &s.agent.shell).display_name());
    if let Some(sac) = feride_core::winsec::smart_app_control() {
        let label = match sac {
            0 => "kapalı",
            1 => "AÇIK — imzasız bileşenler engellenir",
            2 => "değerlendirme (engellemez)",
            _ => "bilinmiyor",
        };
        println!("Akıllı Uygulama Denetimi: {label}");
        if sac == 1 {
            println!("  {}", feride_core::winsec::SAC_HELP);
        }
    }
    println!("\nBağımlılıklar:");
    for d in core.deps.check(&s) {
        println!(
            "  [{}] {:<34} {}{}",
            if d.installed { "✓" } else if d.required { "✗" } else { " " },
            d.name,
            d.version.clone().unwrap_or_default(),
            if d.needs_admin && !d.installed { "  (yönetici gerekir)" } else { "" }
        );
    }
    let server = feride_core::deps::find_llama_server(&paths, &s);
    let hw = feride_core::hardware::probe(&paths, server.as_deref()).await;
    println!("\nDonanım: {}", hw.describe());
    println!("İşlemci: {}", hw.cpu_name);
    let models = feride_core::llama::scan_models(&core.llama.model_dirs(&s));
    println!("\nModeller ({}):", models.len());
    for m in models {
        println!(
            "  {:<60} {:>9}  {}",
            m.name,
            feride_core::util::human_bytes(m.size_bytes),
            if m.mmproj.is_some() { "görsel ✓" } else { "" }
        );
    }
    println!("\nMCP sunucuları:");
    for st in core.mcp.statuses() {
        println!("  {:<12} {:<9} {}", st.name, st.state, st.missing_runtime.unwrap_or_default());
    }
    println!("\nSkill: {}  •  Hafıza kaydı: {}", core.skills().len(), core.memory.as_ref().map(|m| m.count()).unwrap_or(0));
}

async fn setup(paths: Paths, ids: Vec<String>) {
    let core = Core::new(paths);
    let mut rx = core.events.subscribe();
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if ev.topic == "setup.progress" {
                let d = ev.data;
                let (done, total) = (d["done"].as_u64().unwrap_or(0), d["total"].as_u64().unwrap_or(0));
                if let Some(pct) = (done * 100).checked_div(total) {
                    eprint!("\r  {} … %{pct}      ", d["message"].as_str().unwrap_or(""));
                } else {
                    eprintln!("  {}", d["message"].as_str().unwrap_or(""));
                }
            }
        }
    });
    let s = core.settings();
    for (id, r) in core.deps.install_missing(&s, &ids).await {
        match r {
            Ok(m) => println!("\n✓ {id}: {m}"),
            Err(e) => println!("\n✗ {id}: {e}"),
        }
    }
}
