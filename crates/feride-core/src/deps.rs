//! Bağımlılık tespiti ve kurulumu (ilk açılış sihirbazı + Ayarlar > Kurulum).
//!
//! Her şey kullanıcı klasörüne kurulur (`~/.feride/bin`, `~/.feride/tools`); yönetici
//! izni gerekmez. Yönetici gerektiren az sayıdaki iş (Windows: VC++ çalışma zamanı,
//! uzun dosya yolları; Linux: sistem paketleri) tek bir betikte toplanır ve TEK onayla
//! çalıştırılır. Sonuç `state.json`'a yazılır; aynı iş bir daha sorulmaz.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use crate::config::Settings;
use crate::events::EventBus;
use crate::paths::Paths;

/// Ses paketi sürümü (işaret dosyasına yazılır). Yeni model ya da bağımlılık eklenince artırılır.
pub const VOICE_PACK: &str = "voice-pack-4";

/// Feride'nin sesi: Ahenk Cep (ozgurguler/ahenk-cep-tr; ağırlıklar CC BY 4.0, kod Apache-2.0), sabit commit.
const AHENK_BASE: &str = "https://huggingface.co/ozgurguler/ahenk-cep-tr/resolve/345c4cbb934815fa96ffd0d5061fd913237544bc";
const AHENK_FILES: [(&str, &str); 3] = [
    ("student.pt", "020e2d31cb51847a9f06376febbb6ba9329ded7c3084a7fdd4f45adada3f23d3"),
    ("decoder.pt", "5caeede49ce987a94e31fc8a58bed569e993c820fe6f1c9b301d6c489d3cbbd1"),
    ("ahenk_cep.py", "01fb2b741b9991888305c9bd9fcadeba1f23025c7a92b738be379f6fcb36b332"),
];
/// Erkek ses: Piper tr_TR-dfki-medium (veri kümesi CC BY-NC-SA 4.0), sabit commit. Eski "fahrettin" sesi
/// 30.12.2025'te ses sahiplerinin isteğiyle Piper deposundan kaldırıldı; artık indirilmez.
const PIPER_BASE: &str =
    "https://huggingface.co/rhasspy/piper-voices/resolve/cf910fb59f1d79ab3b625a63993a108751c6c25d/tr/tr_TR/dfki/medium";
const PIPER_FILES: [(&str, &str); 2] = [
    ("tr_TR-dfki-medium.onnx", "2844717f524ab965d3fe86e60562cbb601d3e456836efcc2196cc3a14112a8fb"),
    ("tr_TR-dfki-medium.onnx.json", "13ebd7810f1b61b5027583cf3131a0a233b6ea81c38f2200ebc4ff41c3cca039"),
];

/// GPU konuşma tanıma: whisper.cpp sunucusu FerIDE'nin kendi CI'ında (Vulkan/Metal) derlenip bu ön sürüme yüklenir.
const WHISPER_GPU_RELEASE: &str = "https://github.com/avciaytug/ProjectFerIDE/releases/download/deps-whisper-v1.9.5";
/// ggerganov/whisper.cpp deposundaki ggml-large-v3-turbo-q8_0.bin dosyasının SHA-256 özeti (LFS).
const GGML_STT_SHA256: &str = "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1";

#[derive(Clone, Debug, Serialize)]
pub struct DepStatus {
    pub id: String,
    pub name: String,
    pub description: String,
    pub required: bool,
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    pub needs_admin: bool,
    pub size_hint: String,
    pub note: Option<String>,
    /// Bu platformda geçerli mi?
    pub applicable: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupState {
    pub first_run_done: bool,
    /// Yönetici betiğiyle tamamlanan işler (bir daha sorulmaz).
    pub admin_done: Vec<String>,
    pub admin_declined_at: Option<String>,
    pub llama_tag: Option<String>,
    pub llama_backend: Option<String>,
    pub resources_version: Option<String>,
    /// Güncelleme için yeniden başlatılırken yüklü olan model: yeni sürüm açılınca yeniden yüklenir.
    pub resume_model: Option<PathBuf>,
    /// llama.cpp kurulamadı ve hemen yeniden denemek işe yaramaz (ağ hatası değil): (FerIDE sürümü, zaman). Kendi kendine onarım aynı
    /// sürümle bir gün geçmeden yeniden denemez; elle kurulum her zaman denenir.
    pub llama_failed: Option<(String, String)>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

pub struct Deps {
    paths: Paths,
    events: EventBus,
    http: reqwest::Client,
    state: Mutex<SetupState>,
    busy: tokio::sync::Mutex<()>,
    /// Bir kurulum dizisi (elle ya da kendi kendine onarım) sürüyor; ikincisi bekler ve durumu yeniden denetler.
    batch: tokio::sync::Mutex<()>,
    /// Kendi kendine onarım sürüyor (kullanıcı başlatmadı): yönetici parolası sorulmaz.
    healing: std::sync::atomic::AtomicBool,
    github_api: String,
}

/// llama-server indirildi ama çalıştırılamadı.
#[derive(Debug)]
struct LaunchError {
    code: Option<i32>,
    /// Windows ilkesi engelledi: başka derleme ya da kitaplık denemek işe yaramaz.
    blocked: bool,
    /// Linux: programın istediği ama bu sistemde bulunmayan kitaplık (ör. `libssl.so.3`).
    missing: Option<String>,
    message: String,
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LaunchError {}

impl LaunchError {
    /// Eksik, eski ya da bozuk Visual C++ çalışma zamanının verdiği kodlar: DLL yok, giriş noktası yok, açılışta çökme.
    fn runtime_suspect(&self) -> bool {
        !self.blocked && matches!(self.code.map(|c| c as u32), Some(0xC000_0135 | 0xC000_0139 | 0xC000_0005))
    }
}

pub fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// Kopan bağlantılarda yeniden denemeden önceki beklemeler.
#[cfg(not(test))]
const RETRY_WAITS: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(8), Duration::from_secs(20)];
#[cfg(test)]
const RETRY_WAITS: [Duration; 3] = [Duration::from_millis(5); 3];

#[derive(Debug)]
struct Stalled;

impl std::fmt::Display for Stalled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("indirme 2 dakikadır ilerlemiyor")
    }
}

impl std::error::Error for Stalled {}

/// Yeniden denemekle geçebilecek ağ hatası mı? (Bağlantı kopması, sunucu hatası, 408/429; 404 gibi yanıtlar değil.)
fn transient(e: &reqwest::Error) -> bool {
    e.status().is_none_or(|s| s.is_server_error() || matches!(s.as_u16(), 408 | 429))
}

/// Windows ROCm derlemeleri: AMD Lemonade projesi (GPU ailesine özel, hipBLAS/rocBLAS dahil).
const LEMONADE_ROCM_REPO: &str = "lemonade-sdk/llamacpp-rocm";

/// llama.cpp kurulurken arşivin açıldığı geçici klasörün son eki.
const STAGING_SUFFIX: &str = ".kuruluyor";

/// Klasörü yeni adına taşır. Windows'ta virüs tarayıcısı yeni açılmış .exe/.dll dosyalarını birkaç saniye
/// kilitleyebildiği için yeniden dener; olmazsa kopyalar (geçici klasör sonra silinmeye çalışılır).
fn move_dir_retry(from: &Path, to: &Path, attempts: u32) -> std::io::Result<()> {
    let mut last = None;
    for i in 0..attempts {
        let _ = std::fs::remove_dir_all(to);
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                tracing::debug!("{} taşınamadı (deneme {}): {e}", from.display(), i + 1);
                last = Some(e);
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
    let e = last.unwrap_or_else(|| std::io::Error::other("taşınamadı"));
    tracing::warn!("{} → {} taşınamadı ({e}); kopyalanıyor", from.display(), to.display());
    let _ = std::fs::remove_dir_all(to);
    copy_dir_all(from, to)?;
    let _ = std::fs::remove_dir_all(from);
    Ok(())
}

fn copy_dir_all(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir_all(&p, &to.join(e.file_name()))?;
        } else {
            std::fs::copy(&p, to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// Kullanılacak llama-server: ayarlardaki yol → FerIDE kurulumu → eski düz kurulum → PATH.
pub fn find_llama_server(paths: &Paths, settings: &Settings) -> Option<PathBuf> {
    if let Some(p) = settings.model.server_path.as_ref().filter(|p| p.is_file()) {
        return Some(p.clone());
    }
    let root = paths.llama_root();
    if let Ok(cur) = std::fs::read_to_string(root.join("current.txt")) {
        let p = root.join(cur.trim()).join(exe("llama-server"));
        if p.is_file() {
            return Some(p);
        }
    }
    let flat = root.join(exe("llama-server"));
    if flat.is_file() {
        return Some(flat);
    }
    // (yarım kalmış kurulum, tamamlanmış olanlardan sonra gelir)
    let mut found: Vec<(bool, std::time::SystemTime, PathBuf)> = vec![];
    for e in ignore::WalkBuilder::new(&root).max_depth(Some(5)).standard_filters(false).build().flatten() {
        if e.file_name().to_string_lossy() == exe("llama-server") {
            let t = e.metadata().ok().and_then(|m| m.modified().ok()).unwrap_or(std::time::UNIX_EPOCH);
            let complete = !e.path().to_string_lossy().contains(STAGING_SUFFIX);
            found.push((complete, t, e.path().to_path_buf()));
        }
    }
    found.sort();
    if let Some((_, _, p)) = found.pop() {
        return Some(p);
    }
    let path_var = crate::proc::child_path(paths, &[]);
    crate::proc::which_in("llama-server", &path_var)
}

/// llama.cpp sürüm varlıklarından platforma uygun olanları seçer
/// (CUDA için Windows'ta ayrıca `cudart` paketi).
pub fn pick_llama_assets(assets: &[Asset], os: &str, arch: &str, backend: &str) -> Vec<Asset> {
    let arch_tag = if arch == "aarch64" { "arm64" } else { "x64" };
    let lower = |a: &Asset| a.name.to_lowercase();
    let main: Vec<&Asset> = assets
        .iter()
        .filter(|a| {
            let n = lower(a);
            n.starts_with("llama-") && n.contains("-bin-") && n.contains(arch_tag) && !n.contains("snapdragon") && !n.contains("adreno")
        })
        .collect();
    let pick = |pred: &dyn Fn(&str) -> bool| -> Option<Asset> {
        let mut c: Vec<&&Asset> = main.iter().filter(|a| pred(&lower(a))).collect();
        // Birden çok CUDA sürümü varsa en geniş uyumlu (en düşük) olanı seç.
        c.sort_by_key(|a| a.name.clone());
        c.first().map(|a| (**a).clone())
    };
    match os {
        "windows" => {
            let is_win = |n: &str| n.contains("-win-") && n.ends_with(".zip");
            let m = match backend {
                "cuda" => pick(&|n| is_win(n) && n.contains("cuda")),
                "cpu" => pick(&|n| is_win(n) && n.contains("-cpu-")),
                "hip" | "rocm" => pick(&|n| is_win(n) && (n.contains("rocm") || n.contains("hip"))),
                _ => pick(&|n| is_win(n) && n.contains("vulkan")),
            };
            let Some(m) = m else { return vec![] };
            let mut v = vec![m.clone()];
            if backend == "cuda" {
                // "…-win-cuda-12.4-x64.zip" → "cudart-llama-bin-win-cuda-12.4-x64.zip"
                let ver = m.name.split("cuda-").nth(1).and_then(|s| s.split('-').next()).unwrap_or("");
                if let Some(rt) = assets.iter().find(|a| {
                    let n = lower(a);
                    n.starts_with("cudart-") && n.contains("-win-") && n.contains(&format!("cuda-{ver}")) && n.contains(arch_tag)
                }) {
                    v.push(rt.clone());
                }
            }
            v
        }
        "macos" => pick(&|n| n.contains("-macos-")).into_iter().collect(),
        _ => {
            let is_lin = |n: &str| n.contains("-ubuntu-") && (n.ends_with(".tar.gz") || n.ends_with(".zip"));
            let m = match backend {
                "cuda" => pick(&|n| is_lin(n) && n.contains("cuda")),
                "hip" | "rocm" => pick(&|n| is_lin(n) && n.contains("rocm")),
                "cpu" => pick(&|n| {
                    is_lin(n) && !["vulkan", "cuda", "rocm", "sycl", "openvino", "zdnn", "s390x"].iter().any(|x| n.contains(x))
                }),
                _ => pick(&|n| is_lin(n) && n.contains("vulkan")),
            };
            m.into_iter().collect()
        }
    }
}

impl Deps {
    pub fn new(paths: Paths, events: EventBus) -> Self {
        let state = std::fs::read(paths.state_file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let http = reqwest::Client::builder()
            .user_agent(concat!("FerIDE/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        Self {
            paths,
            events,
            http,
            state: Mutex::new(state),
            busy: tokio::sync::Mutex::new(()),
            batch: tokio::sync::Mutex::new(()),
            healing: std::sync::atomic::AtomicBool::new(false),
            github_api: "https://api.github.com".into(),
        }
    }

    pub fn state(&self) -> SetupState {
        self.state.lock().unwrap().clone()
    }

    pub fn update_state(&self, f: impl FnOnce(&mut SetupState)) {
        let mut s = self.state.lock().unwrap();
        f(&mut s);
        if let Ok(b) = serde_json::to_vec_pretty(&*s) {
            let _ = crate::util::write_atomic(&self.paths.state_file(), &b);
        }
    }

    fn progress(&self, id: &str, message: &str, done: u64, total: u64) {
        self.events.emit("setup.progress", json!({"id": id, "message": message, "done": done, "total": total}));
    }

    fn version_of(&self, program: &Path, arg: &str) -> Option<String> {
        let out = crate::proc::std_command(&self.paths, program).arg(arg).output().ok()?;
        let s = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        s.lines().find(|l| !l.trim().is_empty()).map(|l| crate::util::truncate_end(l.trim(), 80))
    }

    fn which(&self, name: &str) -> Option<PathBuf> {
        crate::proc::which_in(name, &crate::proc::child_path(&self.paths, &[]))
    }

    /// Tüm bağımlılıkların durumu.
    pub fn check(&self, settings: &Settings) -> Vec<DepStatus> {
        let win = cfg!(windows);
        let st = self.state();
        let mut v = vec![];

        let llama = find_llama_server(&self.paths, settings);
        v.push(DepStatus {
            id: "llama".into(),
            name: "llama.cpp (llama-server)".into(),
            description: "Yerel modelleri çalıştıran motor. GPU için Vulkan (AMD/Intel/NVIDIA), istenirse CUDA veya ROCm.".into(),
            required: true,
            installed: llama.is_some(),
            version: llama.as_ref().and_then(|p| {
                st.llama_tag.clone().or_else(|| self.version_of(p, "--version").map(|v| v.replace("version: ", "")))
            }),
            path: llama.map(|p| p.display().to_string()),
            needs_admin: false,
            size_hint: "40 MB (CUDA: 700 MB)".into(),
            note: None,
            applicable: true,
        });

        let git = self.which("git");
        let bash_ok = !win || crate::shell::Shell::detect(&self.paths, "bash").kind == crate::shell::ShellKind::Bash;
        v.push(DepStatus {
            id: "git".into(),
            name: if win { "Git + Git Bash".into() } else { "Git".into() },
            description: "Ajanın git kullanması ve Windows'ta bash komutlarını çalıştırması için. Taşınabilir sürüm kullanıcı klasörüne kurulur.".into(),
            required: false,
            installed: git.is_some() && bash_ok,
            version: git.as_ref().and_then(|g| self.version_of(g, "--version")),
            path: git.map(|p| p.display().to_string()),
            needs_admin: !win && !cfg!(target_os = "macos"),
            size_hint: "60 MB".into(),
            note: None,
            applicable: true,
        });

        let uv = self.which("uv");
        v.push(DepStatus {
            id: "uv".into(),
            name: "uv (Python yöneticisi)".into(),
            description: "Belge stüdyosu, ses ve Python tabanlı MCP sunucuları için Python'u kendisi indirir; sisteme dokunmaz.".into(),
            required: false,
            installed: uv.is_some(),
            version: uv.as_ref().and_then(|u| self.version_of(u, "--version")),
            path: uv.map(|p| p.display().to_string()),
            needs_admin: false,
            size_hint: "20 MB".into(),
            note: None,
            applicable: true,
        });

        let py = self.paths.pyenv_python();
        let docs_ok = py.is_file() && self.paths.pyenv().join(".feride-docs").exists();
        v.push(DepStatus {
            id: "pydocs".into(),
            name: "Belge ve CAD stüdyosu".into(),
            description: "PDF, Word, Excel, PowerPoint, görsel (OCR), ses ve AutoCAD (.dwg/.dxf) okuma/oluşturma araçları.".into(),
            required: false,
            installed: docs_ok,
            version: None,
            path: docs_ok.then(|| py.display().to_string()),
            needs_admin: false,
            size_hint: "350 MB".into(),
            note: Some("uv gerektirir".into()),
            applicable: true,
        });

        // İşaret dosyası paket sürümünü taşır; eski kurulumlar (kadın sesi bağımlılıkları ve yeni
        // Whisper modelleri olmadan) "güncelleme gerekli" görünür.
        let voice_marker = std::fs::read_to_string(self.paths.pyenv().join(".feride-voice")).unwrap_or_default();
        let voice_ok = py.is_file() && voice_marker.contains(VOICE_PACK);
        v.push(DepStatus {
            id: "voice".into(),
            name: "Ses paketi (Whisper + Feride sesi)".into(),
            description: "Konuşmayı yazıya çevirme, Türkçe sesli yanıt ve canlı sesli sohbet. Tamamen yerel çalışır.".into(),
            required: false,
            installed: voice_ok,
            version: None,
            path: None,
            needs_admin: false,
            size_hint: "4,4 GB".into(),
            note: Some(if !voice_marker.is_empty() && !voice_ok {
                "Güncelleme gerekli: Feride (kadın) sesi ve ekran kartında doğru Türkçe konuşma tanıma".into()
            } else {
                "uv gerektirir".into()
            }),
            applicable: true,
        });

        let node = self.which("node");
        v.push(DepStatus {
            id: "node".into(),
            name: "Node.js (LTS)".into(),
            description: "npx ile çalışan MCP sunucuları için (dosya sistemi, hafıza grafiği, GitHub…).".into(),
            required: false,
            installed: node.is_some(),
            version: node.as_ref().and_then(|n| self.version_of(n, "--version")),
            path: node.map(|p| p.display().to_string()),
            needs_admin: false,
            size_hint: "30 MB".into(),
            note: None,
            applicable: true,
        });

        if win {
            let wv = webview2_version();
            v.push(DepStatus {
                id: "webview2".into(),
                name: "Microsoft Edge WebView2".into(),
                description: "Arayüzün çizildiği bileşen (Windows 11'de hazır gelir).".into(),
                required: true,
                installed: wv.is_some(),
                version: wv,
                path: None,
                needs_admin: false,
                size_hint: "2 MB indirici".into(),
                note: None,
                applicable: true,
            });
            let vc = vcruntime_installed();
            let vc_old = (!vc).then(vcruntime_version).flatten();
            v.push(DepStatus {
                id: "vcredist".into(),
                name: "Visual C++ çalışma zamanı".into(),
                description: match vc_old {
                    Some((a, b)) => format!(
                        "Bu bilgisayardaki sürüm eski ({a}.{b}); llama.cpp en az {}.{} ister, eskisiyle açılmadan çöker. Güncellenecek.",
                        MIN_VCRUNTIME.0, MIN_VCRUNTIME.1
                    ),
                    None => "llama.cpp ve Python paketlerinin ihtiyaç duyduğu Microsoft kitaplıkları.".into(),
                },
                required: true,
                installed: vc,
                version: None,
                path: None,
                needs_admin: true,
                size_hint: "25 MB".into(),
                note: None,
                applicable: true,
            });
            let lp = long_paths_enabled();
            v.push(DepStatus {
                id: "longpaths".into(),
                name: "Uzun dosya yolları".into(),
                description: "260 karakterden uzun yollar (derin node_modules, Python paketleri) için Windows ayarı.".into(),
                required: false,
                installed: lp,
                version: None,
                path: None,
                needs_admin: true,
                size_hint: "—".into(),
                note: None,
                applicable: true,
            });
        }
        if cfg!(target_os = "linux") {
            let vk = linux_has_vulkan();
            v.push(DepStatus {
                id: "vulkan".into(),
                name: "Vulkan çalışma zamanı".into(),
                description: "GPU hızlandırma için (libvulkan + Mesa sürücüleri).".into(),
                required: false,
                installed: vk,
                version: None,
                path: None,
                needs_admin: true,
                size_hint: "—".into(),
                note: None,
                applicable: true,
            });
        }
        v
    }

    /// GitHub API isteği; geçici ağ hatalarında yeniden denenir.
    async fn github<T: serde::de::DeserializeOwned>(&self, path: &str) -> anyhow::Result<T> {
        let url = format!("{}/repos/{path}", self.github_api);
        let mut wait = RETRY_WAITS.iter();
        loop {
            let r = async { self.http.get(&url).send().await?.error_for_status()?.json::<T>().await }.await;
            match (r, wait.next()) {
                (Ok(v), _) => return Ok(v),
                (Err(e), Some(w)) if transient(&e) => {
                    tracing::warn!("GitHub'a ulaşılamadı, yeniden denenecek: {e}");
                    tokio::time::sleep(*w).await;
                }
                (Err(e), _) => return Err(e.into()),
            }
        }
    }

    /// Denenecek llama.cpp derlemeleri: en yenisi ve (o çalışmazsa) listedeki en eskisi, yaklaşık bir gün öncesi.
    async fn llama_releases(&self) -> anyhow::Result<Vec<Release>> {
        // Not: llama.cpp derlemeleri "ön sürüm" olarak yayınlanıyor; /releases/latest artık
        // derleme döndürmüyor. Listeyi alıp varlıkları olan "bNNNN" etiketlerini seçiyoruz.
        let mut list: Vec<Release> = self.github("ggml-org/llama.cpp/releases?per_page=10").await?;
        list.retain(|r| r.tag_name.starts_with('b') && r.assets.iter().any(|a| a.name.contains("-bin-")));
        if list.is_empty() {
            anyhow::bail!("llama.cpp sürümü bulunamadı");
        }
        if list.len() > 2 {
            list.drain(1..list.len() - 1);
        }
        Ok(list)
    }

    async fn github_latest(&self, repo: &str) -> anyhow::Result<Release> {
        self.github(&format!("{repo}/releases/latest")).await
    }

    /// Dosyayı ilerleme bildirerek indirir; bağlantı koparsa yeniden dener.
    pub async fn download(&self, id: &str, url: &str, dest: &Path, label: &str) -> anyhow::Result<()> {
        let mut wait = RETRY_WAITS.iter();
        loop {
            let Err(e) = self.download_once(id, url, dest, label).await else { return Ok(()) };
            // Disk dolu, 404 gibi hatalar yeniden denemekle düzelmez.
            let retry = e.downcast_ref::<reqwest::Error>().is_some_and(transient) || e.is::<Stalled>();
            match wait.next().filter(|_| retry) {
                Some(w) => {
                    tracing::warn!("{label} indirilemedi, yeniden denenecek: {e}");
                    self.progress(id, &format!("{label}: bağlantı koptu, yeniden deneniyor"), 0, 0);
                    tokio::time::sleep(*w).await;
                }
                None => return Err(e),
            }
        }
    }

    async fn download_once(&self, id: &str, url: &str, dest: &Path, label: &str) -> anyhow::Result<()> {
        use futures::StreamExt;
        use tokio::io::AsyncWriteExt;
        if let Some(p) = dest.parent() {
            tokio::fs::create_dir_all(p).await?;
        }
        let resp = self.http.get(url).send().await?.error_for_status()?;
        let total = resp.content_length().unwrap_or(0);
        let tmp = dest.with_extension("indiriliyor");
        let mut f = tokio::fs::File::create(&tmp).await?;
        let mut done = 0u64;
        let mut last = std::time::Instant::now();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = tokio::time::timeout(Duration::from_secs(120), stream.next())
            .await
            .map_err(|_| Stalled)?
        {
            let chunk = chunk?;
            f.write_all(&chunk).await?;
            done += chunk.len() as u64;
            if last.elapsed() > Duration::from_millis(250) {
                self.progress(id, &format!("{label} indiriliyor"), done, total);
                last = std::time::Instant::now();
            }
        }
        f.flush().await?;
        drop(f);
        tokio::fs::rename(&tmp, dest).await?;
        self.progress(id, &format!("{label} indirildi"), done, done);
        Ok(())
    }

    pub async fn install(&self, id: &str, settings: &Settings) -> anyhow::Result<String> {
        let _g = self.busy.lock().await;
        let r = match id {
            "llama" => self.install_llama(&settings.model.backend).await,
            "git" => self.install_git().await,
            "uv" => self.install_uv().await,
            "node" => self.install_node().await,
            "pydocs" => self.install_python_pack("docs").await,
            "voice" => self.install_python_pack("voice").await,
            "webview2" => self.install_webview2().await,
            other => Err(anyhow::anyhow!("'{other}' tek başına kurulamaz; yönetici gerektiren işler birlikte kurulur.")),
        };
        match &r {
            Ok(m) => self.events.emit("setup.done", json!({"id": id, "ok": true, "message": m})),
            Err(e) => {
                tracing::warn!("kurulum başarısız ({id}): {e}");
                self.events.emit("setup.done", json!({"id": id, "ok": false, "message": e.to_string()}));
            }
        }
        r
    }

    /// Eksik olanları kurar; yönetici gerektirenler TEK onayla yapılır (bkz. `admin_first`).
    pub async fn install_missing(&self, settings: &Settings, ids: &[String]) -> Vec<(String, Result<String, String>)> {
        self.install_selected(settings, ids, false).await
    }

    /// `force`: istenen bileşenler kurulu olsa da yeniden kurulur ("Kur / güncelle" düğmesi; yoksa kurulu llama.cpp
    /// atlanır ve seçilen derleme hiç kurulmazdı).
    pub async fn install_selected(&self, settings: &Settings, ids: &[String], force: bool) -> Vec<(String, Result<String, String>)> {
        let r = self.install_batch(settings, ids, force).await;
        self.update_state(|s| s.first_run_done = true);
        r
    }

    /// Şu anda bir kurulum dizisi sürüyor mu?
    pub fn installing(&self) -> bool {
        self.batch.try_lock().is_err()
    }

    async fn install_batch(&self, settings: &Settings, ids: &[String], force: bool) -> Vec<(String, Result<String, String>)> {
        // Durum kilitten sonra denetlenir: bekleyen ikinci istek, birincinin kurduklarını yeniden kurmaz.
        let _g = self.batch.lock().await;
        let status = self.check(settings);
        let wanted = |d: &DepStatus| ids.is_empty() && d.required || ids.contains(&d.id);
        let mut results = vec![];
        let order = ["vcredist", "longpaths", "vulkan", "webview2", "llama", "git", "uv", "node", "pydocs", "voice"];
        let todo = |id: &str| {
            status.iter().find(|d| d.id == id).filter(|d| wanted(d) && (!d.installed || (force && ids.contains(&d.id))))
        };
        let mut admin_ids: Vec<String> =
            order.iter().filter(|id| todo(id).is_some_and(|d| d.needs_admin)).map(|id| id.to_string()).collect();
        // llama.cpp, Visual C++ çalışma zamanı eksik ya da eskiyken çalışmaz: yalnızca llama.cpp istense de eklenir.
        let vc_missing = status.iter().any(|d| d.id == "vcredist" && !d.installed);
        if vc_missing && todo("llama").is_some() && !admin_ids.iter().any(|i| i == "vcredist") {
            admin_ids.insert(0, "vcredist".into());
        }
        let admin_first = admin_first(&admin_ids);
        if admin_first {
            results.push(("admin".to_string(), self.install_admin(&admin_ids).await));
        }
        for id in order {
            if todo(id).is_none_or(|d| d.needs_admin) {
                continue;
            }
            if (id == "pydocs" || id == "voice") && self.which("uv").is_none() {
                let r = self.install("uv", settings).await.map_err(|e| e.to_string());
                results.push(("uv".to_string(), r));
            }
            let r = self.install(id, settings).await.map_err(|e| e.to_string());
            results.push((id.to_string(), r));
        }
        if !admin_ids.is_empty() && !admin_first {
            results.push(("admin".to_string(), self.install_admin(&admin_ids).await));
        }
        results
    }

    /// Kendi kendine onarım (açılışta, model başlatılmadan önce): modelleri çalıştıran llama.cpp eksikse ya da
    /// açılmıyorsa kullanıcı bir şey yapmadan kurar; gerekiyorsa önce Visual C++ çalışma zamanını yeniler. Yönetici izni
    /// daha önce reddedildiyse yeniden sormaz. Kullanıcının kendi llama-server'ına dokunmaz.
    pub async fn self_heal(&self, settings: &Settings) {
        // İnternet henüz yoksa (bilgisayar yeni açıldı) birkaç dakika içinde yeniden denenir.
        for wait in [0, 60, 300] {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            if self.heal_once(settings).await {
                return;
            }
        }
    }

    /// `true`: yapılacak bir şey kalmadı (sağlam, onarıldı ya da yeniden denemek işe yaramaz).
    async fn heal_once(&self, settings: &Settings) -> bool {
        if crate::winsec::engine_blocked() || self.installing() {
            return true;
        }
        let server = find_llama_server(&self.paths, settings);
        let broken = match &server {
            None => None,
            Some(p) if !p.starts_with(self.paths.llama_root()) => return true,
            Some(p) => {
                let mut r = self.try_llama_server(p).await;
                if r.is_err() {
                    // Virüs taraması ya da açılıştaki yoğunluk geçici olabilir; sağlam kurulumu boşuna yenileme.
                    tokio::time::sleep(Duration::from_secs(if cfg!(test) { 0 } else { 5 })).await;
                    r = self.try_llama_server(p).await;
                }
                match r {
                    Ok(()) => return true,
                    Err(e) if e.blocked => return true,
                    Err(e) => Some(e),
                }
            }
        };
        let st = self.state();
        if recently_failed(&st, chrono::Utc::now()) {
            return true;
        }
        let need_vc = !vcruntime_installed();
        if need_vc && st.admin_declined_at.is_some() {
            return true;
        }
        tracing::warn!(
            "kendi kendine onarım: llama.cpp {}",
            broken.as_ref().map_or("kurulu değil".to_string(), |e| format!("çalışmıyor ({e})"))
        );
        self.events.emit("setup.auto", json!({}));
        let mut results = vec![];
        // Çalışan bir derleme çöküyorsa ve kitaplık eskimişse yalnızca kitaplığı yenilemek yeter.
        let mut fixed = false;
        if let (Some(p), true) = (&server, need_vc) {
            results = self.install_batch(settings, &["vcredist".to_string()], false).await;
            fixed = self.try_llama_server(p).await.is_ok();
        }
        if !fixed && (!need_vc || server.is_none() || vcruntime_installed()) {
            self.healing.store(true, std::sync::atomic::Ordering::SeqCst);
            results.extend(self.install_batch(settings, &["llama".to_string()], broken.is_some()).await);
            self.healing.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        let ok = results.iter().all(|(_, r)| r.is_ok());
        self.events.emit("setup.finished", json!({"auto": true, "results": results_json(&results)}));
        // İndirilip çalıştırılamadıysa ya da izin verilmediyse hemen yeniden denemek aynı sonucu verir.
        let st = self.state();
        ok || recently_failed(&st, chrono::Utc::now()) || !vcruntime_installed()
    }

    async fn install_admin(&self, ids: &[String]) -> Result<String, String> {
        self.run_admin_batch(ids).await.map_err(|e| {
            tracing::warn!("yönetici adımı başarısız ({}): {e}", ids.join(", "));
            e.to_string()
        })
    }

    // ------------------------------------------------------------------ llama.cpp
    /// Önceki bir llama.cpp kurulumu arşiv açıldıktan sonra son adımda (klasörü yerine taşırken) yarıda kaldıysa
    /// onu tamamlar. Yoksa FerIDE geçici klasördeki sunucuyu kullanır, kurulum "yok" sayılır ve her güncelleme
    /// çalışan sunucunun klasörünü silmeye çalışır. Açılışta çağrılır; çalışan sürüm olduğunda dokunmaz.
    pub fn recover_staged_llama(&self) {
        let root = self.paths.llama_root();
        if let Ok(cur) = std::fs::read_to_string(root.join("current.txt")) {
            if root.join(cur.trim()).join(exe("llama-server")).is_file() {
                return;
            }
        }
        let Ok(rd) = std::fs::read_dir(&root) else { return };
        let mut staged: Vec<(std::time::SystemTime, PathBuf)> = rd
            .flatten()
            .filter(|e| e.path().is_dir() && e.file_name().to_string_lossy().ends_with(STAGING_SUFFIX))
            .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
            .collect();
        staged.sort();
        let Some((_, staging)) = staged.pop() else { return };
        let Some(server) = find_file(&staging, &exe("llama-server")) else { return };
        if self.version_of(&server, "--version").is_none() {
            return;
        }
        let name = staging.file_name().unwrap().to_string_lossy().trim_end_matches(STAGING_SUFFIX).to_string();
        let target = root.join(&name);
        let rel_dir = server.parent().unwrap().strip_prefix(&staging).unwrap_or(Path::new("")).to_path_buf();
        // Çalışan bir sunucu klasörü kilitliyorsa (yalnızca Windows) kopyalamaz; bir sonraki açılışta denenir.
        let mut moved = false;
        for _ in 0..6 {
            let _ = std::fs::remove_dir_all(&target);
            if std::fs::rename(&staging, &target).is_ok() {
                moved = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if !moved {
            tracing::warn!("yarım kalan llama.cpp kurulumu tamamlanamadı: {} kullanımda", staging.display());
            return;
        }
        let current = PathBuf::from(&name).join(rel_dir);
        if crate::util::write_atomic(&root.join("current.txt"), current.to_string_lossy().as_bytes()).is_err() {
            return;
        }
        let (tag, backend) = name.split_once('-').map(|(t, b)| (t.to_string(), b.to_string())).unwrap_or((name.clone(), String::new()));
        self.update_state(|s| {
            s.llama_tag = Some(tag);
            s.llama_backend = (!backend.is_empty()).then_some(backend);
        });
        tracing::info!("yarım kalan llama.cpp kurulumu tamamlandı: {name}");
    }

    /// FerIDE'nin llama.cpp klasöründe kullanılandan daha yeni, tamamlanmış bir derleme duruyorsa (ör. elle açılmış)
    /// ona geçer: yeni model mimarileri ve kelime bölücüleri (Qwen4: "qwen4") yalnızca yeni sürümlerde var. Aynı arka
    /// uç (vulkan, cuda…) olmalı, `--version` derleme numarasını söylemeli ve GPU derlemesi GPU'yu görmeli. Çalışmayan
    /// derleme bir daha denenmez (Akıllı Uygulama Denetimi her denemede bildirim gösterirdi). Açılışta, model
    /// başlatılmadan önce çağrılır.
    pub async fn adopt_newest_llama(&self) {
        let root = self.paths.llama_root();
        let Ok(cur) = std::fs::read_to_string(root.join("current.txt")) else { return };
        let cur_dir = cur.trim().split(['/', '\\']).next().unwrap_or("").to_string();
        let Some((cur_build, backend)) = parse_build_dir(&cur_dir) else { return };
        let Ok(rd) = std::fs::read_dir(&root) else { return };
        let mut best: Option<(u64, String)> = None;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !e.path().is_dir() || name.ends_with(STAGING_SUFFIX) {
                continue;
            }
            match parse_build_dir(&name) {
                Some((b, be)) if be == backend && b > cur_build && best.as_ref().is_none_or(|(bb, _)| b > *bb) => {
                    best = Some((b, name));
                }
                _ => {}
            }
        }
        let Some((build, name)) = best else { return };
        let skip = self.paths.cache().join("llama-calismayan-derleme");
        if std::fs::read_to_string(&skip).is_ok_and(|s| s.trim() == name) {
            return;
        }
        let dir = root.join(&name);
        let Some(server) = find_file(&dir, &exe("llama-server")) else { return };
        let run = |args: &[&str]| {
            let mut cmd = crate::proc::command(
                &self.paths,
                &server.to_string_lossy(),
                &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
            );
            async move {
                match crate::proc::run_capture(&mut cmd, std::time::Duration::from_secs(30)).await {
                    Ok((Some(0), out, err, false)) => Some(format!("{out}\n{err}")),
                    _ => None,
                }
            }
        };
        if !run(&["--version"]).await.is_some_and(|v| v.contains(&build.to_string())) {
            tracing::warn!("daha yeni llama.cpp derlemesi çalışmıyor, kullanılmadı: {name}");
            let _ = std::fs::create_dir_all(self.paths.cache());
            let _ = std::fs::write(&skip, name.as_bytes());
            return;
        }
        if backend != "cpu" {
            let out = run(&["--list-devices"]).await.unwrap_or_default();
            let gpus = crate::hardware::parse_list_devices(&out);
            if !gpus.iter().any(|g| !g.name.to_lowercase().contains("llvmpipe")) {
                // (sürücü o an meşgul olabilir: bir sonraki açılışta yeniden denenir)
                tracing::warn!("daha yeni llama.cpp derlemesi GPU'yu görmedi, kullanılmadı: {name}");
                return;
            }
        }
        let rel_dir = server.parent().and_then(|p| p.strip_prefix(&dir).ok()).unwrap_or(Path::new("")).to_path_buf();
        let current = PathBuf::from(&name).join(rel_dir);
        if crate::util::write_atomic(&root.join("current.txt"), current.to_string_lossy().as_bytes()).is_err() {
            return;
        }
        self.update_state(|s| {
            s.llama_tag = Some(format!("b{build} ({backend})"));
            s.llama_backend = Some(backend.clone());
        });
        tracing::info!("daha yeni llama.cpp derlemesine geçildi: {cur_dir} → {name}");
    }

    async fn install_llama(&self, backend_pref: &str) -> anyhow::Result<String> {
        let r = self.install_llama_repairing(backend_pref).await;
        // Ağ hatası ve bekleyen Visual C++ kurulumu (yeniden başlatma, izin) kendiliğinden geçebilir; ötekiler
        // (açılmıyor, GPU'yu görmüyor, disk dolu) hemen yeniden indirmekle düzelmez.
        let failed = matches!(&r, Err(e) if !e.is::<reqwest::Error>() && !e.is::<Stalled>()) && vcruntime_installed();
        if r.is_ok() || failed {
            self.update_state(|s| {
                s.llama_failed = failed.then(|| (env!("CARGO_PKG_VERSION").to_string(), chrono::Utc::now().to_rfc3339()))
            });
        }
        r
    }

    /// Yeni derleme bu bilgisayarda açılmazsa bir öncekini dener.
    async fn install_llama_repairing(&self, backend_pref: &str) -> anyhow::Result<String> {
        let os = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" };
        let backend = match backend_pref {
            "auto" | "" => {
                if os == "macos" {
                    "metal".to_string()
                } else if os == "windows" && self.which("nvidia-smi").is_some() {
                    "cuda".to_string()
                } else {
                    "vulkan".to_string()
                }
            }
            b => b.to_string(),
        };
        // Kullanıcı bir GPU derlemesini açıkça seçtiyse, kurulan derleme GPU'yu görmüyorsa kurulum başarısız sayılır
        // (yoksa model sessizce işlemcide, ~3 kat yavaş çalışır) ve önceki derleme korunur.
        let require_gpu = !matches!(backend_pref, "auto" | "" | "cpu");
        let is_hip = matches!(backend.as_str(), "hip" | "rocm");
        // Yüzlerce MB indirmeden önce: bu kitaplıklar olmadan (ya da eskiyken) llama-server açılmaz.
        if !vcruntime_installed() {
            anyhow::bail!(vcruntime_problem());
        }
        self.progress("llama", "llama.cpp sürümü sorgulanıyor", 0, 0);
        // Windows'ta llama.cpp'nin kendi ROCm paketi hipBLAS/rocBLAS kitaplıklarını içermiyor (AMD HIP SDK ister) ve GPU'yu
        // görmüyor; AMD'nin Lemonade projesinin GPU ailesine özel, kitaplıkları içeren ve donanımda doğrulanmış
        // derlemesi kullanılır.
        let mut builds = vec![];
        if os == "windows" && is_hip {
            let family = self.rocm_family_here().await?;
            let rel = self.github_latest(LEMONADE_ROCM_REPO).await?;
            let want = format!("-windows-rocm-{}-x64.zip", family.to_lowercase());
            let a = rel
                .assets
                .iter()
                .find(|a| a.name.to_lowercase().ends_with(&want))
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Lemonade'de bu GPU ailesi ({family}) için Windows ROCm derlemesi yok. Vulkan'ı seçin."))?;
            let sums = match rel.assets.iter().find(|a| a.name == "checksums.txt") {
                Some(c) => self.http.get(&c.browser_download_url).send().await?.error_for_status()?.text().await?,
                None => anyhow::bail!("Lemonade sürümünde checksums.txt yok; doğrulanamayan derleme kurulmaz."),
            };
            let label = format!("{} (ROCm, Lemonade {family})", rel.tag_name);
            builds.push(LlamaBuild { tag: rel.tag_name, assets: vec![a], checksums: Some(sums), label });
        } else {
            for rel in self.llama_releases().await? {
                let assets = pick_llama_assets(&rel.assets, os, std::env::consts::ARCH, &backend);
                let label = format!("{} ({backend})", rel.tag_name);
                if !assets.is_empty() {
                    builds.push(LlamaBuild { tag: rel.tag_name, assets, checksums: None, label });
                }
            }
        }
        let mut last = anyhow::anyhow!("Bu platform için llama.cpp derlemesi bulunamadı ({os}, {backend}).");
        for b in builds {
            let label = b.label.clone();
            match self.install_llama_build(b, &backend, require_gpu, is_hip).await {
                Err(e) if e.downcast_ref::<LaunchError>().is_some_and(|l| !l.blocked) => {
                    tracing::warn!("llama.cpp {label} çalışmadı: {e}");
                    last = e;
                }
                r => return r,
            }
        }
        Err(last)
    }

    async fn install_llama_build(&self, build: LlamaBuild, backend: &str, require_gpu: bool, is_hip: bool) -> anyhow::Result<String> {
        let LlamaBuild { tag, assets, checksums, label } = build;
        let dir_name = format!("{tag}-{backend}");
        let root = self.paths.llama_root();
        let target = root.join(&dir_name);
        let staging = root.join(format!("{dir_name}{STAGING_SUFFIX}"));
        let _ = tokio::fs::remove_dir_all(&staging).await;
        tokio::fs::create_dir_all(&staging).await?;
        for a in &assets {
            let file = self.paths.cache().join(&a.name);
            self.download("llama", &a.browser_download_url, &file, &format!("llama.cpp {label}")).await?;
            if let Some(sums) = &checksums {
                let expected = sums
                    .lines()
                    .find_map(|l| {
                        let mut it = l.split_whitespace();
                        let (h, n) = (it.next()?, it.next()?);
                        (n.trim_start_matches('*') == a.name).then(|| h.to_lowercase())
                    })
                    .ok_or_else(|| anyhow::anyhow!("{} için sağlama toplamı yok", a.name))?;
                let f = file.clone();
                let actual = tokio::task::spawn_blocking(move || sha256_file(&f)).await??;
                if actual != expected {
                    let _ = tokio::fs::remove_file(&file).await;
                    anyhow::bail!("{} doğrulanamadı (SHA-256 uyuşmuyor).", a.name);
                }
            }
            self.progress("llama", "Arşiv açılıyor", 0, 0);
            let (f, s) = (file.clone(), staging.clone());
            tokio::task::spawn_blocking(move || extract_archive(&f, &s)).await??;
            let _ = tokio::fs::remove_file(&file).await;
        }
        // CUDA çalışma zamanı DLL'leri llama-server'ın yanına gelmeli.
        let server = find_file(&staging, &exe("llama-server")).ok_or_else(|| anyhow::anyhow!("arşivde llama-server yok"))?;
        let server_dir = server.parent().unwrap().to_path_buf();
        if server_dir != staging {
            for e in std::fs::read_dir(&staging)?.flatten() {
                let p = e.path();
                if p.is_file() && p.extension().map(|x| x.eq_ignore_ascii_case("dll")).unwrap_or(false) {
                    let _ = std::fs::rename(&p, server_dir.join(e.file_name()));
                }
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for e in std::fs::read_dir(&server_dir)?.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("llama-") || n.starts_with("rpc-") {
                    let _ = std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o755));
                }
            }
        }
        // Çalışıyor mu?
        self.progress("llama", "llama-server deneniyor", 0, 0);
        let mut launched = self.try_llama_server(&server).await;
        // Sürümü yeterli görünse de kitaplık bozuk ya da bu derleme için eski olabilir: en yenisini kurup yeniden dene.
        if cfg!(windows) && self.state().admin_declined_at.is_none() && matches!(&launched, Err(e) if e.runtime_suspect()) {
            tracing::warn!("llama-server açılmadı; Visual C++ çalışma zamanı yenileniyor");
            match self.run_admin_batch(&["vcredist".to_string()]).await {
                Ok(_) => launched = self.try_llama_server(&server).await,
                Err(e) => tracing::warn!("Visual C++ çalışma zamanı yenilenemedi: {e}"),
            }
        }
        // Linux: dağıtımda bulunmayan kitaplıklar (ör. OpenSSL 4'e geçen Ubuntu 26.10'da libssl.so.3) tamamlanır.
        let mut tried: Vec<String> = vec![];
        while let Some(lib) = launched.as_ref().err().and_then(|e| e.missing.clone()).filter(|l| !tried.contains(l)) {
            tracing::warn!("llama-server {lib} kitaplığını istiyor; bu sistemde yok");
            if let Err(e) = self.provide_library(&lib, &server_dir).await {
                tracing::warn!("{lib} sağlanamadı: {e}");
                let _ = tokio::fs::remove_dir_all(&staging).await;
                // Önceki derlemeler de aynı kitaplığı ister: boşuna indirilmez.
                anyhow::bail!("{}", missing_library_help(&lib));
            }
            tried.push(lib);
            launched = self.try_llama_server(&server).await;
        }
        if let Err(e) = launched {
            let _ = tokio::fs::remove_dir_all(&staging).await;
            return Err(e.into());
        }
        if require_gpu {
            self.progress("llama", "GPU denetleniyor", 0, 0);
            let gpus = crate::hardware::list_gpus(&self.paths, &server).await;
            if gpus.is_empty() {
                let _ = tokio::fs::remove_dir_all(&staging).await;
                let hint = if is_hip {
                    "ROCm bu GPU'yu ya da sürücüyü desteklemiyor olabilir; AMD sürücüsünü güncelleyin veya Vulkan'ı seçin."
                } else if backend == "cuda" {
                    "NVIDIA sürücüsünü güncelleyin veya Vulkan'ı seçin."
                } else {
                    "Ekran kartı sürücüsünü güncelleyin."
                };
                anyhow::bail!("llama.cpp {label} bu bilgisayarda GPU'yu göremedi; kurulmadı, önceki derleme kullanılmaya devam ediyor. {hint}");
            }
        }
        let (from, to) = (staging.clone(), target.clone());
        tokio::task::spawn_blocking(move || move_dir_retry(&from, &to, 20))
            .await?
            .map_err(|e| anyhow::anyhow!("llama.cpp klasörü yerine taşınamadı: {e}"))?;
        let rel_dir = server_dir.strip_prefix(&staging).unwrap_or(Path::new("")).to_path_buf();
        let current = PathBuf::from(&dir_name).join(rel_dir);
        crate::util::write_atomic(&root.join("current.txt"), current.to_string_lossy().as_bytes())?;
        self.update_state(|s| {
            s.llama_tag = Some(label.clone());
            s.llama_backend = Some(backend.to_string());
        });
        self.cleanup_old_llama(&dir_name);
        Ok(format!("llama.cpp {label} kuruldu."))
    }

    /// Eksik bir kitaplığı dağıtımın kendi deposundan sağlar. Debian/Ubuntu'da paket yönetici izni olmadan indirilir
    /// (apt imzasını ve özetini doğrular) ve kitaplıkları programın yanına konur; sisteme dokunulmaz. Olmazsa paket,
    /// kullanıcı kurulumu kendisi başlattıysa, yönetici parolasıyla sisteme kurulur.
    async fn provide_library(&self, lib: &str, dir: &Path) -> anyhow::Result<()> {
        self.progress("llama", &format!("Eksik kitaplık tamamlanıyor ({lib})"), 0, 0);
        let Err(e) = self.fetch_deb_library(lib, dir).await else { return Ok(()) };
        tracing::info!("{lib} depodan indirilemedi: {e}");
        if self.healing.load(std::sync::atomic::Ordering::SeqCst) {
            anyhow::bail!("açılışta yönetici parolası istenmez");
        }
        let cmd = library_install_command(lib).ok_or_else(|| anyhow::anyhow!("{lib} için paket bilinmiyor"))?;
        self.progress("llama", "Yönetici parolası isteniyor (eksik sistem kitaplığı)", 0, 0);
        let mut c = crate::proc::command(&self.paths, "pkexec", &["sh".into(), "-c".into(), cmd]);
        let (code, out, err, _) = crate::proc::run_capture(&mut c, Duration::from_secs(900)).await?;
        anyhow::ensure!(code == Some(0), "paket kurulamadı ({code:?}): {}", crate::util::truncate_end(format!("{out}{err}").trim(), 300));
        Ok(())
    }

    async fn fetch_deb_library(&self, lib: &str, dir: &Path) -> anyhow::Result<()> {
        let pkgs = deb_packages(lib).ok_or_else(|| anyhow::anyhow!("paketi bilinmiyor"))?;
        let tmp = self.paths.cache().join(format!("kitaplik-{}", uuid::Uuid::new_v4().simple()));
        tokio::fs::create_dir_all(&tmp).await?;
        let r = self.fetch_deb_into(lib, pkgs, &tmp, dir).await;
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        r
    }

    async fn fetch_deb_into(&self, lib: &str, pkgs: &[&str], tmp: &Path, dir: &Path) -> anyhow::Result<()> {
        let mut last = String::new();
        for pkg in pkgs {
            let mut c = crate::proc::command(&self.paths, "apt-get", &["download".into(), pkg.to_string()]);
            c.current_dir(tmp);
            let (code, out, err, _) = crate::proc::run_capture(&mut c, Duration::from_secs(300)).await?;
            if code == Some(0) {
                last.clear();
                break;
            }
            last = crate::util::truncate_end(format!("{out}{err}").trim(), 200);
        }
        let deb = std::fs::read_dir(tmp)?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "deb"));
        let deb = deb.ok_or_else(|| anyhow::anyhow!("{last}"))?;
        let files = tmp.join("dosyalar");
        let mut c = crate::proc::command(&self.paths, "dpkg-deb", &["-x".into(), deb.to_string_lossy().into(), files.to_string_lossy().into()]);
        let (code, _, err, _) = crate::proc::run_capture(&mut c, Duration::from_secs(120)).await?;
        anyhow::ensure!(code == Some(0), "paket açılamadı: {}", err.trim());
        // Aynı paketteki kardeş kitaplıklar da (libssl ile libcrypto) aynı klasördedir ve birbirini ister.
        let found = find_file(&files, lib).ok_or_else(|| anyhow::anyhow!("pakette {lib} yok"))?;
        for e in std::fs::read_dir(found.parent().unwrap_or(&files))?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("lib") && name.contains(".so.") {
                std::fs::copy(e.path(), dir.join(&name))?; // kısayolların gösterdiği dosya kopyalanır
            }
        }
        tracing::info!("{lib} dağıtımın deposundan alındı: {}", deb.file_name().unwrap_or_default().to_string_lossy());
        Ok(())
    }

    /// Yeni açılmış llama-server çalışıyor mu? Çalışmıyorsa nedenini söyler.
    async fn try_llama_server(&self, server: &Path) -> Result<(), LaunchError> {
        let fail = |code, message: String| Err(LaunchError { code, blocked: false, missing: None, message });
        let blocked = |code| Err(LaunchError { code, blocked: true, missing: None, message: crate::winsec::SAC_HELP.to_string() });
        let mut cmd = crate::proc::command(&self.paths, &server.to_string_lossy(), &["--version".to_string()]);
        // Süre uzun: virüs tarayıcısı yeni dosyaları ilk açılışta tarar.
        match crate::proc::run_capture(&mut cmd, Duration::from_secs(120)).await {
            Ok((Some(0), ..)) => Ok(()),
            Ok((_, _, _, true)) => {
                fail(None, "llama-server iki dakikada yanıt vermedi; virüs programı engelliyor olabilir. Yeniden deneyin.".into())
            }
            Ok((code, out, err, _)) => {
                let all = format!("{out}\n{err}");
                if crate::winsec::note_engine_result(code, &all) {
                    return blocked(code);
                }
                let missing = missing_library(&all).map(str::to_string);
                Err(LaunchError { code, blocked: false, missing, message: launch_failure(code, &all) })
            }
            Err(e) if crate::winsec::is_policy_block(&e) => blocked(None),
            Err(e) => fail(None, format!("llama-server başlatılamadı: {e}")),
        }
    }

    /// Bu bilgisayardaki AMD GPU'nun ROCm ailesi: önce kurulu llama-server'ın gördüğü GPU adı, yoksa Windows'un
    /// ekran kartı listesi.
    async fn rocm_family_here(&self) -> anyhow::Result<&'static str> {
        let mut names: Vec<String> = vec![];
        if let Some(server) = find_llama_server(&self.paths, &Settings::default()) {
            names.extend(crate::hardware::list_gpus(&self.paths, &server).await.into_iter().map(|g| g.name));
        }
        #[cfg(windows)]
        if names.is_empty() {
            // Ekran kartı sürücülerinin kayıt defterindeki adları (PowerShell çalıştırılmaz).
            names.extend(crate::hardware::windows_gpu_names());
        }
        names
            .iter()
            .find_map(|n| crate::hardware::rocm_family(n))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "ROCm derlemesi için desteklenen bir AMD GPU bulunamadı ({}). Vulkan'ı seçin.",
                    if names.is_empty() { "GPU yok".to_string() } else { names.join(", ") }
                )
            })
    }

    /// Eski sürüm klasörlerini siler (çalışan sürüm Windows'ta kilitliyse sessizce atlanır).
    fn cleanup_old_llama(&self, keep: &str) {
        let root = self.paths.llama_root();
        let Ok(rd) = std::fs::read_dir(&root) else { return };
        let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = rd
            .flatten()
            .filter(|e| e.path().is_dir() && e.file_name().to_string_lossy().starts_with('b') && e.file_name() != keep)
            .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
            .collect();
        dirs.sort();
        // Bir önceki sürümü geri dönüş için tut.
        dirs.pop();
        for (_, d) in dirs {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    // ------------------------------------------------------------------ Git
    async fn install_git(&self) -> anyhow::Result<String> {
        if !cfg!(windows) {
            anyhow::bail!("Git'i paket yöneticinizle kurun (ör. sudo apt install git). Kurulum sihirbazı bunu yönetici adımında yapabilir.");
        }
        let rel = self.github_latest("git-for-windows/git").await?;
        let arch = if std::env::consts::ARCH == "aarch64" { "arm64" } else { "64-bit" };
        let a = rel
            .assets
            .iter()
            .find(|a| a.name.starts_with("PortableGit-") && a.name.contains(arch) && a.name.ends_with(".7z.exe"))
            .ok_or_else(|| anyhow::anyhow!("PortableGit bulunamadı"))?;
        let file = self.paths.cache().join(&a.name);
        self.download("git", &a.browser_download_url, &file, "Git").await?;
        let dest = self.paths.tools().join("git");
        let _ = tokio::fs::remove_dir_all(&dest).await;
        tokio::fs::create_dir_all(&dest).await?;
        self.progress("git", "Git açılıyor", 0, 0);
        let mut cmd = crate::proc::command(&self.paths, &file.to_string_lossy(), &["-y".into(), format!("-o{}", dest.display())]);
        let (code, _, err, timed_out) = crate::proc::run_capture(&mut cmd, Duration::from_secs(600)).await?;
        let _ = tokio::fs::remove_file(&file).await;
        if timed_out || code != Some(0) || !dest.join("bin").join("bash.exe").is_file() {
            anyhow::bail!("Git açılamadı: {err}");
        }
        // İlk kurulum betiği (varsa) sessizce çalışsın.
        let post = dest.join("post-install.bat");
        if post.is_file() {
            let mut c = crate::proc::command(&self.paths, "cmd.exe", &["/C".into(), post.to_string_lossy().into()]);
            c.current_dir(&dest);
            let _ = crate::proc::run_capture(&mut c, Duration::from_secs(120)).await;
        }
        Ok(format!("Git {} (taşınabilir) kuruldu.", rel.tag_name))
    }

    // ------------------------------------------------------------------ uv
    async fn install_uv(&self) -> anyhow::Result<String> {
        let rel = self.github_latest("astral-sh/uv").await?;
        let triple = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "aarch64") => "aarch64-pc-windows-msvc.zip",
            ("windows", _) => "x86_64-pc-windows-msvc.zip",
            ("macos", "aarch64") => "aarch64-apple-darwin.tar.gz",
            ("macos", _) => "x86_64-apple-darwin.tar.gz",
            (_, "aarch64") => "aarch64-unknown-linux-gnu.tar.gz",
            _ => "x86_64-unknown-linux-gnu.tar.gz",
        };
        let a = rel
            .assets
            .iter()
            .find(|a| a.name == format!("uv-{triple}"))
            .ok_or_else(|| anyhow::anyhow!("uv derlemesi bulunamadı"))?;
        let file = self.paths.cache().join(&a.name);
        self.download("uv", &a.browser_download_url, &file, "uv").await?;
        let dest = self.paths.tools().join("uv");
        let tmp = self.paths.tools().join("uv.kuruluyor");
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        let (f, t) = (file.clone(), tmp.clone());
        tokio::task::spawn_blocking(move || extract_archive(&f, &t)).await??;
        let _ = tokio::fs::remove_file(&file).await;
        let uv = find_file(&tmp, &exe("uv")).ok_or_else(|| anyhow::anyhow!("arşivde uv yok"))?;
        let _ = tokio::fs::remove_dir_all(&dest).await;
        tokio::fs::create_dir_all(&dest).await?;
        for e in std::fs::read_dir(uv.parent().unwrap())?.flatten() {
            std::fs::rename(e.path(), dest.join(e.file_name()))?;
        }
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for n in ["uv", "uvx"] {
                let _ = std::fs::set_permissions(dest.join(n), std::fs::Permissions::from_mode(0o755));
            }
        }
        Ok(format!("uv {} kuruldu.", rel.tag_name))
    }

    // ------------------------------------------------------------------ Node.js
    async fn install_node(&self) -> anyhow::Result<String> {
        let idx: Vec<serde_json::Value> = self.http.get("https://nodejs.org/dist/index.json").send().await?.json().await?;
        let lts = idx
            .iter()
            .find(|v| v["lts"].is_string())
            .ok_or_else(|| anyhow::anyhow!("Node.js LTS bulunamadı"))?;
        let ver = lts["version"].as_str().unwrap_or_default().to_string();
        let arch = if std::env::consts::ARCH == "aarch64" { "arm64" } else { "x64" };
        let name = match std::env::consts::OS {
            "windows" => format!("node-{ver}-win-{arch}.zip"),
            "macos" => format!("node-{ver}-darwin-{arch}.tar.gz"),
            _ => format!("node-{ver}-linux-{arch}.tar.gz"),
        };
        let url = format!("https://nodejs.org/dist/{ver}/{name}");
        let file = self.paths.cache().join(&name);
        self.download("node", &url, &file, "Node.js").await?;
        // SHA-256 doğrulaması (resmi SHASUMS256.txt).
        if let Ok(sums) = self.http.get(format!("https://nodejs.org/dist/{ver}/SHASUMS256.txt")).send().await {
            if let Ok(text) = sums.text().await {
                if let Some(expected) = text.lines().find(|l| l.ends_with(&name)).and_then(|l| l.split_whitespace().next()) {
                    let f = file.clone();
                    let actual = tokio::task::spawn_blocking(move || sha256_file(&f)).await??;
                    if !actual.eq_ignore_ascii_case(expected) {
                        let _ = tokio::fs::remove_file(&file).await;
                        anyhow::bail!("Node.js indirmesi doğrulanamadı (SHA-256 uyuşmuyor).");
                    }
                }
            }
        }
        let tmp = self.paths.tools().join("node.kuruluyor");
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        let (f, t) = (file.clone(), tmp.clone());
        tokio::task::spawn_blocking(move || extract_archive(&f, &t)).await??;
        let _ = tokio::fs::remove_file(&file).await;
        let inner = std::fs::read_dir(&tmp)?.flatten().find(|e| e.path().is_dir()).map(|e| e.path()).unwrap_or(tmp.clone());
        let dest = self.paths.tools().join("node");
        let _ = tokio::fs::remove_dir_all(&dest).await;
        tokio::fs::rename(&inner, &dest).await?;
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        Ok(format!("Node.js {ver} kuruldu."))
    }

    // ------------------------------------------------------------------ Python paketleri
    async fn install_python_pack(&self, pack: &str) -> anyhow::Result<String> {
        let uv = self.which("uv").ok_or_else(|| anyhow::anyhow!("Önce uv kurulmalı."))?;
        let pyenv = self.paths.pyenv();
        let id = if pack == "docs" { "pydocs" } else { "voice" };
        if !self.paths.pyenv_python().is_file() {
            self.progress(id, "Python 3.12 ortamı hazırlanıyor (uv indiriyor)", 0, 0);
            let mut c = crate::proc::command(
                &self.paths,
                &uv.to_string_lossy(),
                &["venv".into(), "--python".into(), "3.12".into(), "--seed".into(), pyenv.to_string_lossy().into()],
            );
            let (code, out, err, _) = crate::proc::run_capture(&mut c, Duration::from_secs(900)).await?;
            if code != Some(0) {
                anyhow::bail!("Python ortamı oluşturulamadı: {}{}", out, err);
            }
        }
        let req = self.paths.resources().join("python").join(format!("requirements-{pack}.txt"));
        if !req.is_file() {
            anyhow::bail!("Gereksinim dosyası bulunamadı: {}", req.display());
        }
        self.progress(id, "Python paketleri kuruluyor (birkaç dakika sürebilir)", 0, 0);
        let mut args: Vec<String> = vec![
            "pip".into(),
            "install".into(),
            "--python".into(),
            self.paths.pyenv_python().to_string_lossy().into(),
            "-r".into(),
            req.to_string_lossy().into(),
        ];
        if pack == "voice" {
            args.extend(["--extra-index-url".into(), "https://download.pytorch.org/whl/cpu".into(), "--index-strategy".into(), "unsafe-best-match".into()]);
        }
        let mut c = crate::proc::command(&self.paths, &uv.to_string_lossy(), &args);
        let (code, out, err, timed_out) = crate::proc::run_capture(&mut c, Duration::from_secs(3600)).await?;
        if timed_out || code != Some(0) {
            anyhow::bail!("Python paketleri kurulamadı:\n{}", crate::util::truncate_middle(&format!("{out}\n{err}"), 3000));
        }
        if pack == "voice" {
            self.fetch_voice_models().await?;
        }
        let marker = if pack == "voice" { format!("{VOICE_PACK} {}", crate::util::now_iso()) } else { crate::util::now_iso() };
        std::fs::write(pyenv.join(format!(".feride-{pack}")), marker)?;
        Ok(if pack == "docs" { "Belge ve CAD stüdyosu kuruldu.".into() } else { "Ses paketi kuruldu.".into() })
    }

    /// Ses modelleri: Piper (Türkçe erkek sesi) ve Whisper base. Ahenk Cep (Feride sesi)
    /// v5.3.8 kurulumundan taşınmışsa kullanılır.
    async fn fetch_voice_models(&self) -> anyhow::Result<()> {
        let models = self.paths.voice().join("models");
        // Feride'nin sesi (varsayılan, kadın): zorunlu.
        let ahenk = models.join("ahenk_cep");
        for (f, sha) in AHENK_FILES {
            self.fetch_verified(&format!("{AHENK_BASE}/{f}"), &ahenk.join(f), sha, "Feride'nin sesi (Ahenk Cep)").await?;
        }
        let attribution = ahenk.join("LICENSE_ATTRIBUTION.txt");
        if !attribution.is_file() {
            let _ = std::fs::write(
                &attribution,
                "Ahenk Cep, Ahenk (https://github.com/ozguradmin/ahenk-turkish-tts), CC BY 4.0\n\
                 Model: https://huggingface.co/ozgurguler/ahenk-cep-tr\n\
                 Inference code ahenk_cep.py: Apache-2.0. Base model EMA Lightning: Apache-2.0.\n\
                 Synthetic designed voice (f022); not a real person's voice.\n",
            );
        }
        // Erkek ses isteğe bağlıdır: inmezse yalnızca uyarılır (Feride'nin sesi yeterli).
        let piper = models.join("piper");
        for (f, sha) in PIPER_FILES {
            if let Err(e) = self.fetch_verified(&format!("{PIPER_BASE}/{f}"), &piper.join(f), sha, "Erkek ses (Piper)").await {
                tracing::warn!("erkek ses (Piper) kurulamadı, yalnızca Feride'nin sesi kullanılacak: {e}");
                break;
            }
        }
        // large-v3-turbo: Türkçede en doğrusu (~3 sn); "otomatik" kipte hızlı modelin emin olmadığı
        // cümlelerde ve "sesle yaz"da kullanılır.
        let turbo = models.join("whisper").join("large-v3-turbo");
        for f in ["config.json", "preprocessor_config.json", "tokenizer.json", "vocabulary.json", "model.bin"] {
            let dest = turbo.join(f);
            if !dest.is_file() {
                let url = format!("https://huggingface.co/mobiuslabsgmbh/faster-whisper-large-v3-turbo/resolve/main/{f}");
                self.download("voice", &url, &dest, "Whisper large-v3-turbo").await?;
            }
        }
        // GPU motoru isteğe bağlıdır: kurulamazsa yalnızca uyarılır, konuşma tanıma işlemcide çalışır.
        if let Err(e) = self.fetch_whisper_gpu().await {
            tracing::warn!("GPU konuşma tanıma kurulamadı (işlemci kullanılacak): {e}");
        }
        // base: hızlı yedek; small: canlı sohbetin hızlı modeli (~1 sn).
        for size in ["base", "small"] {
            let wdir = models.join("whisper").join(size);
            for f in ["config.json", "tokenizer.json", "vocabulary.txt", "model.bin"] {
                let dest = wdir.join(f);
                if !dest.is_file() {
                    let url = format!("https://huggingface.co/Systran/faster-whisper-{size}/resolve/main/{f}");
                    self.download("voice", &url, &dest, &format!("Whisper {size}")).await?;
                }
            }
        }
        Ok(())
    }

    /// Dosyayı indirir ve SHA-256 ile doğrular; doğru dosya zaten varsa indirmez.
    async fn fetch_verified(&self, url: &str, dest: &Path, sha256: &str, label: &str) -> anyhow::Result<()> {
        if dest.is_file() {
            let d = dest.to_path_buf();
            if tokio::task::spawn_blocking(move || sha256_file(&d)).await?? == sha256 {
                return Ok(());
            }
        }
        self.download("voice", url, dest, label).await?;
        let d = dest.to_path_buf();
        if tokio::task::spawn_blocking(move || sha256_file(&d)).await?? != sha256 {
            let _ = tokio::fs::remove_file(dest).await;
            anyhow::bail!("{label} doğrulanamadı (SHA-256 uyuşmuyor): {url}");
        }
        Ok(())
    }

    /// whisper.cpp GPU sunucusu (SHA-256 doğrulamalı) ve ggml Whisper large-v3-turbo modeli.
    async fn fetch_whisper_gpu(&self) -> anyhow::Result<()> {
        let asset = if cfg!(all(windows, target_arch = "x86_64")) {
            "whisper-vulkan-windows-x64.zip"
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            "whisper-vulkan-linux-x64.tar.gz"
        } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            "whisper-metal-macos-arm64.tar.gz"
        } else {
            return Ok(());
        };
        let dest = self.paths.tools().join("whisper");
        let exe = dest.join(if cfg!(windows) { "whisper-server.exe" } else { "whisper-server" });
        let d = dest.clone();
        let genuine = tokio::task::spawn_blocking(move || crate::voice::genuine_server(&d, crate::voice::GENUINE_SERVER)).await?;
        if genuine.is_none() {
            // Yerine başka bir program konmuşsa o dosya silinmez, adı değiştirilir; özgünü yeniden indirilir.
            if exe.is_file() {
                let mut aside = dest.join("whisper-server-degistirilmis.exe");
                let mut n = 2;
                while aside.exists() {
                    aside = dest.join(format!("whisper-server-degistirilmis-{n}.exe"));
                    n += 1;
                }
                std::fs::rename(&exe, &aside)?;
                tracing::warn!("değiştirilmiş konuşma tanıma programı kenara alındı: {}", aside.display());
            }
            let file = self.paths.cache().join(asset);
            self.download("voice", &format!("{WHISPER_GPU_RELEASE}/{asset}"), &file, "GPU konuşma tanıma (whisper.cpp)").await?;
            let sums = self
                .http
                .get(format!("{WHISPER_GPU_RELEASE}/{asset}.sha256"))
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?;
            let expected = sums.split_whitespace().next().unwrap_or_default().to_lowercase();
            let f = file.clone();
            let actual = tokio::task::spawn_blocking(move || sha256_file(&f)).await??;
            if expected.len() != 64 || actual != expected {
                let _ = tokio::fs::remove_file(&file).await;
                anyhow::bail!("whisper.cpp paketi doğrulanamadı (SHA-256 uyuşmuyor)");
            }
            let (f, d) = (file.clone(), dest.clone());
            tokio::task::spawn_blocking(move || extract_archive(&f, &d)).await??;
            let _ = tokio::fs::remove_file(&file).await;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755));
            }
        }
        let model = self.paths.voice().join("models").join("whisper-ggml").join(crate::voice::GGML_STT_MODEL);
        if !model.is_file() {
            let url = format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{}", crate::voice::GGML_STT_MODEL);
            self.download("voice", &url, &model, "Whisper large-v3-turbo (GPU)").await?;
            let m = model.clone();
            if tokio::task::spawn_blocking(move || sha256_file(&m)).await?? != GGML_STT_SHA256 {
                let _ = tokio::fs::remove_file(&model).await;
                anyhow::bail!("Whisper GPU modeli doğrulanamadı (SHA-256 uyuşmuyor)");
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ WebView2
    async fn install_webview2(&self) -> anyhow::Result<String> {
        if !cfg!(windows) {
            return Ok("Gerekmiyor.".into());
        }
        let file = self.paths.cache().join("MicrosoftEdgeWebview2Setup.exe");
        self.download("webview2", "https://go.microsoft.com/fwlink/p/?LinkId=2124703", &file, "WebView2").await?;
        let mut c = crate::proc::command(&self.paths, &file.to_string_lossy(), &["/silent".into(), "/install".into()]);
        let (code, _, _, _) = crate::proc::run_capture(&mut c, Duration::from_secs(900)).await?;
        let _ = tokio::fs::remove_file(&file).await;
        if code != Some(0) && webview2_version().is_none() {
            anyhow::bail!("WebView2 kurulamadı (çıkış kodu {code:?}).");
        }
        Ok("WebView2 kuruldu.".into())
    }

    // ------------------------------------------------------------------ yönetici adımı
    /// Yönetici gerektiren işleri toplar ve tek onayla yapar.
    pub async fn run_admin_batch(&self, ids: &[String]) -> anyhow::Result<String> {
        let ids: Vec<String> = ids
            .iter()
            // Visual C++ çalışma zamanı dosyalarından denetlenir; bir kez kurulmuş (ya da kurulamamış) olması yetmez.
            .filter(|i| *i == "vcredist" || !self.state().admin_done.contains(i))
            .cloned()
            .collect();
        if ids.is_empty() {
            return Ok("Yönetici gerektiren iş yok.".into());
        }
        self.run_admin_platform(&ids).await
    }

    /// Windows: FerIDE kendisini yönetici olarak (tek UAC onayıyla) `admin-setup` komutuyla açar; o süreç Visual C++
    /// çalışma zamanını kurar ve uzun yolları açar. Eskiden gizli pencerede yönetici PowerShell betiği
    /// (`-ExecutionPolicy Bypass`) çalıştırılıyordu; Defender'ın kötü amaçlı yazılım sandığı bir kalıp.
    #[cfg(windows)]
    async fn run_admin_platform(&self, ids: &[String]) -> anyhow::Result<String> {
        let quote = |p: &Path| format!("\"{}\"", p.display());
        let mut args: Vec<String> = vec!["admin-setup".into()];
        if ids.iter().any(|i| i == "vcredist") {
            let f = self.paths.cache().join("vc_redist.x64.exe");
            let arch = if std::env::consts::ARCH == "aarch64" { "arm64" } else { "x64" };
            // Microsoft'un "en yeni" bağlantısı; ulaşılamazsa Visual Studio 2022'nin bağlantısı.
            let newest = format!("https://aka.ms/vc14/vc_redist.{arch}.exe");
            if self.download("admin", &newest, &f, "Visual C++ çalışma zamanı").await.is_err() {
                let vs2022 = format!("https://aka.ms/vs/17/release/vc_redist.{arch}.exe");
                self.download("admin", &vs2022, &f, "Visual C++ çalışma zamanı").await?;
            }
            args.extend(["--vcredist".into(), quote(&f)]);
        }
        if ids.iter().any(|i| i == "longpaths") {
            args.push("--longpaths".into());
        }
        let result = self.paths.run().join("admin-result.txt");
        let _ = std::fs::remove_file(&result);
        args.extend(["--result".into(), quote(&result)]);
        self.progress("admin", "Yönetici onayı bekleniyor (tek seferlik)", 0, 0);
        let me = std::env::current_exe()?;
        let params = args.join(" ");
        let code = tokio::task::spawn_blocking(move || crate::winint::run_elevated(&me, &params)).await??;
        if code.is_none() {
            self.update_state(|s| s.admin_declined_at = Some(crate::util::now_iso()));
            anyhow::bail!("Yönetici izni verilmedi. İsterseniz Ayarlar > Kurulum'dan daha sonra tekrar deneyebilirsiniz.");
        }
        let out = std::fs::read_to_string(&result).unwrap_or_default();
        let _ = std::fs::remove_file(&result);
        let _ = std::fs::remove_file(self.paths.cache().join("vc_redist.x64.exe"));
        self.update_state(|s| s.admin_declined_at = None);
        let vc_failed = ids.iter().any(|i| i == "vcredist") && !vcruntime_installed();
        self.update_state(|s| {
            for i in ids.iter().filter(|i| !(vc_failed && *i == "vcredist")) {
                if !s.admin_done.contains(i) {
                    s.admin_done.push(i.clone());
                }
            }
        });
        if vc_failed {
            // 3010/1641: dosyalar kullanımda, yeniden başlatınca değişecek.
            if out.lines().any(|l| matches!(l.trim(), "vcredist=3010" | "vcredist=1641")) {
                anyhow::bail!("Visual C++ çalışma zamanı kuruldu, ama bilgisayarı yeniden başlatmanız gerekiyor. Sonra Kurulum'u yeniden çalıştırın.");
            }
            anyhow::bail!("{} (kurucu: {})", vcruntime_problem(), out.trim().replace('\n', ", "));
        }
        Ok(format!("Yönetici adımları tamamlandı. {}", out.trim().replace('\n', ", ")))
    }

    #[cfg(not(windows))]
    async fn run_admin_platform(&self, ids: &[String]) -> anyhow::Result<String> {
        let ids = ids.to_vec();
        if cfg!(target_os = "linux") {
            let pm = linux_package_command(&ids).ok_or_else(|| anyhow::anyhow!("Paket yöneticisi bulunamadı (apt/dnf/pacman/zypper)."))?;
            self.progress("admin", "Yönetici parolası isteniyor (tek seferlik)", 0, 0);
            let mut c = crate::proc::command(&self.paths, "pkexec", &["sh".into(), "-c".into(), pm]);
            let (code, out, err, _) = crate::proc::run_capture(&mut c, Duration::from_secs(1800)).await?;
            if code == Some(126) || code == Some(127) {
                anyhow::bail!("Yönetici izni verilmedi.");
            }
            if code != Some(0) {
                anyhow::bail!("Sistem paketleri kurulamadı: {out}{err}");
            }
            self.update_state(|s| s.admin_done.extend(ids.clone()));
            Ok("Sistem paketleri kuruldu.".into())
        } else {
            Ok("Bu platformda yönetici adımı gerekmiyor.".into())
        }
    }
}

#[allow(unused_variables)]
#[cfg_attr(windows, allow(dead_code))]
fn linux_package_command(ids: &[String]) -> Option<String> {
    let want_git = ids.iter().any(|i| i == "git");
    let want_vk = ids.iter().any(|i| i == "vulkan");
    let has = |p: &str| Path::new(p).exists();
    let (cmd, git, vk) = if has("/usr/bin/apt-get") {
        ("apt-get update && apt-get install -y", "git", "libvulkan1 mesa-vulkan-drivers")
    } else if has("/usr/bin/dnf") {
        ("dnf install -y", "git", "vulkan-loader mesa-vulkan-drivers")
    } else if has("/usr/bin/pacman") {
        ("pacman -S --needed --noconfirm", "git", "vulkan-icd-loader vulkan-radeon vulkan-intel")
    } else if has("/usr/bin/zypper") {
        ("zypper --non-interactive install", "git", "libvulkan1 Mesa-vulkan-device-select")
    } else {
        return None;
    };
    let mut pkgs = vec![];
    if want_git {
        pkgs.push(git);
    }
    if want_vk {
        pkgs.push(vk);
    }
    Some(format!("{cmd} {}", pkgs.join(" ")))
}

/// llama.cpp klasör adı: `b13269-vulkan` → (13269, "vulkan").
fn parse_build_dir(name: &str) -> Option<(u64, String)> {
    let (num, backend) = name.strip_prefix('b')?.split_once('-')?;
    Some((num.parse().ok()?, backend.to_string()))
}

pub fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    ignore::WalkBuilder::new(dir)
        .standard_filters(false)
        .max_depth(Some(6))
        .build()
        .flatten()
        .find(|e| e.file_name().to_string_lossy() == name)
        .map(|e| e.path().to_path_buf())
}

/// zip / tar.gz arşivini açar. Arşiv dışına yazma ("zip slip") engellenir.
pub fn extract_archive(file: &Path, dest: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dest)?;
    let name = file.to_string_lossy().to_lowercase();
    if name.ends_with(".zip") {
        let mut z = zip::ZipArchive::new(std::fs::File::open(file)?)?;
        for i in 0..z.len() {
            let mut entry = z.by_index(i)?;
            let Some(rel) = entry.enclosed_name() else { continue };
            let out = dest.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out)?;
                continue;
            }
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut f = std::fs::File::create(&out)?;
            std::io::copy(&mut entry, &mut f)?;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode));
            }
        }
        Ok(())
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        let gz = flate2::read::GzDecoder::new(std::fs::File::open(file)?);
        let mut ar = tar::Archive::new(gz);
        ar.set_preserve_permissions(true);
        for entry in ar.entries()? {
            let mut e = entry?;
            // unpack_in, ".." ve mutlak yolları reddeder.
            e.unpack_in(dest)?;
        }
        Ok(())
    } else {
        anyhow::bail!("Desteklenmeyen arşiv: {}", file.display())
    }
}

pub fn sha256_file(path: &Path) -> anyhow::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

#[cfg(windows)]
fn reg_query(key: &str, value: &str) -> Option<String> {
    let out = std::process::Command::new("reg")
        .args(["query", key, "/v", value])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags_compat()
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    s.lines()
        .find(|l| l.trim_start().starts_with(value))
        .and_then(|l| l.split_whitespace().last())
        .map(|v| v.to_string())
}

#[cfg(windows)]
trait NoWindow {
    fn creation_flags_compat(&mut self) -> &mut Self;
}
#[cfg(windows)]
impl NoWindow for std::process::Command {
    fn creation_flags_compat(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000)
    }
}

pub fn webview2_version() -> Option<String> {
    #[cfg(windows)]
    {
        const ID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
        for k in [
            format!("HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{ID}"),
            format!("HKLM\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{ID}"),
            format!("HKCU\\Software\\Microsoft\\EdgeUpdate\\Clients\\{ID}"),
        ] {
            if let Some(v) = reg_query(&k, "pv").filter(|v| v != "0.0.0.0") {
                return Some(v);
            }
        }
        None
    }
    #[cfg(not(windows))]
    None
}

/// llama.cpp'nin istediği en eski Visual C++ çalışma zamanı. Güncel derlemeler 14.40'tan eski `msvcp140.dll` ile
/// `--version` derken bile çöküyor (0xC0000005; b13713 ile 14.24, 14.29 ve 14.34 denendi, 14.40 çalışıyor):
/// `std::mutex` o sürümde değişti, eski kitaplık yeni derlenmiş programın mutex'ini tanımıyor.
pub const MIN_VCRUNTIME: (u16, u16) = (14, 40);

#[cfg(windows)]
fn system32(dll: &str) -> PathBuf {
    std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows")).join("System32").join(dll)
}

/// Kurulu Visual C++ çalışma zamanının sürümü (`msvcp140.dll`); yoksa ya da okunamazsa `None`.
pub fn vcruntime_version() -> Option<(u16, u16)> {
    #[cfg(windows)]
    {
        pe_file_version(&std::fs::read(system32("msvcp140.dll")).ok()?)
    }
    #[cfg(not(windows))]
    None
}

/// Visual C++ çalışma zamanı kurulu ve llama.cpp için yeterince yeni mi?
pub fn vcruntime_installed() -> bool {
    #[cfg(windows)]
    {
        ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"].iter().all(|d| system32(d).is_file())
            && vcruntime_version().is_none_or(|v| v >= MIN_VCRUNTIME)
    }
    #[cfg(not(windows))]
    true
}

fn vcruntime_problem() -> String {
    let state = match vcruntime_version() {
        Some((a, b)) if (a, b) < MIN_VCRUNTIME => format!("eski ({a}.{b}; en az {}.{} gerekli)", MIN_VCRUNTIME.0, MIN_VCRUNTIME.1),
        _ => "eksik".into(),
    };
    format!(
        "Visual C++ çalışma zamanı {state}; llama.cpp onsuz açılmaz. Kurulum'u yeniden çalıştırıp yönetici iznini onaylayın \
         ya da https://aka.ms/vs/17/release/vc_redist.x64.exe dosyasını kurup bilgisayarı yeniden başlatın."
    )
}

/// PE dosyasının sürüm kaynağındaki (VS_FIXEDFILEINFO) dosya sürümü: (büyük, küçük).
#[cfg_attr(not(windows), allow(dead_code))]
fn pe_file_version(b: &[u8]) -> Option<(u16, u16)> {
    // dwSignature = 0xFEEF04BD, dwStrucVersion = 0x00010000, dwFileVersionMS = büyük << 16 | küçük
    const SIG: [u8; 8] = [0xBD, 0x04, 0xEF, 0xFE, 0, 0, 1, 0];
    let i = b.windows(SIG.len()).position(|w| w == SIG)?;
    let ms = u32::from_le_bytes(b.get(i + 8..i + 12)?.try_into().ok()?);
    Some(((ms >> 16) as u16, ms as u16))
}

struct LlamaBuild {
    tag: String,
    assets: Vec<Asset>,
    checksums: Option<String>,
    label: String,
}

/// Bu FerIDE sürümü llama.cpp'yi son bir günde kuramadı mı (ağ hatası dışında)?
fn recently_failed(st: &SetupState, now: chrono::DateTime<chrono::Utc>) -> bool {
    st.llama_failed.as_ref().is_some_and(|(ver, at)| {
        ver == env!("CARGO_PKG_VERSION")
            && chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|t| now.signed_duration_since(t) < chrono::Duration::days(1))
    })
}

/// Kurulum sonuçlarının arayüze giden biçimi.
pub fn results_json(results: &[(String, Result<String, String>)]) -> Vec<serde_json::Value> {
    results
        .iter()
        .map(|(id, r)| match r {
            Ok(m) => json!({"id": id, "ok": true, "message": m}),
            Err(e) => json!({"id": id, "ok": false, "message": e}),
        })
        .collect()
}

/// Yönetici adımı öteki kurulumlardan önce mi yapılmalı? Visual C++ çalışma zamanı llama.cpp'den önce gerekir; yoksa
/// yönetici onayı sonda istenir.
fn admin_first(admin_ids: &[String]) -> bool {
    admin_ids.iter().any(|i| i == "vcredist")
}

/// Linux'un "kitaplık yok" iletisindeki kitaplığın adı.
fn missing_library(output: &str) -> Option<&str> {
    let rest = output.split("error while loading shared libraries:").nth(1)?;
    let name = rest.split(':').next()?.trim();
    (name.starts_with("lib") && name.contains(".so") && rest.contains("cannot open shared object file")).then_some(name)
}

/// Kitaplığı içeren Debian/Ubuntu paketleri (yeni ad önce).
fn deb_packages(lib: &str) -> Option<&'static [&'static str]> {
    Some(match lib {
        "libssl.so.3" | "libcrypto.so.3" => &["libssl3t64", "libssl3"],
        "libgomp.so.1" => &["libgomp1"],
        "libstdc++.so.6" => &["libstdc++6"],
        _ => return None,
    })
}

/// Kitaplığı sisteme kuran komut (yönetici olarak çalışır). dnf ve zypper paketi kitaplığın adından bulur.
fn library_install_command(lib: &str) -> Option<String> {
    let has = |p: &str| Path::new(p).exists();
    // Ad komuta yazılır: yalnızca beklenen karakterler.
    if !lib.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c)) {
        return None;
    }
    if has("/usr/bin/apt-get") {
        let tries: Vec<String> = deb_packages(lib)?.iter().map(|p| format!("apt-get install -y {p}")).collect();
        Some(format!("apt-get update && ({})", tries.join(" || ")))
    } else if has("/usr/bin/dnf") {
        Some(format!("dnf install -y '{lib}()(64bit)'"))
    } else if has("/usr/bin/zypper") {
        Some(format!("zypper --non-interactive install --capability '{lib}()(64bit)'"))
    } else {
        None
    }
}

fn missing_library_help(lib: &str) -> String {
    let how = match deb_packages(lib) {
        Some(p) if Path::new("/usr/bin/apt-get").exists() => format!("Terminalde şunu çalıştırıp yeniden deneyin: sudo apt install {}", p[0]),
        _ => format!("Dağıtımınızın {lib} içeren paketini kurup yeniden deneyin."),
    };
    format!("llama.cpp'nin istediği {lib} kitaplığı bu sistemde yok ve kendiliğinden kurulamadı. {how}")
}

/// Yeni kurulan llama-server açılamadıysa çıkış kodundan anlaşılır neden.
fn launch_failure(code: Option<i32>, output: &str) -> String {
    let why = match code.map(|c| c as u32) {
        Some(0xC000_0135) => "gerekli bir DLL bulunamadı (0xC0000135)".to_string(),
        Some(0xC000_0139) => "bir DLL'in sürümü uyumsuz (0xC0000139)".to_string(),
        Some(0xC000_0005) => "açılırken çöktü (0xC0000005); çoğunlukla eski bir Visual C++ çalışma zamanından olur".to_string(),
        Some(0xC000_001D) => "bu işlemcinin desteklemediği bir komut kullanıyor (0xC000001D)".to_string(),
        Some(c) if c >= 0xC000_0000 => format!("çöktü (0x{c:08X})"),
        Some(c) => format!("çıkış kodu {}", c as i32),
        None => "bir sinyalle kapandı".to_string(),
    };
    let out = crate::util::truncate_end(output.trim(), 300);
    format!("llama-server indirildi ama çalıştırılamadı: {why}.{}{out}", if out.is_empty() { "" } else { "\n" })
}

pub fn long_paths_enabled() -> bool {
    #[cfg(windows)]
    {
        reg_query("HKLM\\SYSTEM\\CurrentControlSet\\Control\\FileSystem", "LongPathsEnabled")
            .map(|v| v == "0x1")
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    true
}

fn linux_has_vulkan() -> bool {
    ["/usr/lib/x86_64-linux-gnu/libvulkan.so.1", "/usr/lib64/libvulkan.so.1", "/usr/lib/libvulkan.so.1", "/usr/lib/aarch64-linux-gnu/libvulkan.so.1"]
        .iter()
        .any(|p| Path::new(p).exists())
}

#[cfg(test)]
mod tests {

    #[test]
    fn build_dir_names() {
        assert_eq!(super::parse_build_dir("b13269-vulkan"), Some((13269, "vulkan".to_string())));
        assert_eq!(super::parse_build_dir("b12478-cuda-12.4"), Some((12478, "cuda-12.4".to_string())));
        assert_eq!(super::parse_build_dir("b13269-vulkan.kuruluyor"), Some((13269, "vulkan.kuruluyor".to_string())));
        assert_eq!(super::parse_build_dir("current.txt"), None);
        assert_eq!(super::parse_build_dir("bin"), None);
    }

    use super::*;

    #[test]
    fn pe_version_and_minimum() {
        let mut b = vec![0u8; 100];
        b.extend([0xBD, 0x04, 0xEF, 0xFE, 0, 0, 1, 0]);
        b.extend(((14u32 << 16) | 34).to_le_bytes());
        b.extend([0u8; 40]);
        assert_eq!(pe_file_version(&b), Some((14, 34)));
        assert!((14, 34) < MIN_VCRUNTIME && (14, 40) >= MIN_VCRUNTIME && (14, 51) >= MIN_VCRUNTIME);
        assert_eq!(pe_file_version(&b[..108]), None);
        assert_eq!(pe_file_version(b"MZ"), None);
        // Gerçek DLL'lerle denemek için: FERIDE_TEST_MSVCP="yol=14.34;yol=14.44"
        for t in std::env::var("FERIDE_TEST_MSVCP").unwrap_or_default().split(';').filter(|t| !t.is_empty()) {
            let (p, want) = t.split_once('=').unwrap();
            let (a, b) = pe_file_version(&std::fs::read(p).unwrap()).unwrap();
            assert_eq!(format!("{a}.{b}"), want, "{p}");
        }
    }

    /// Sahte GitHub: `releases` listesi ve arşivler. `drop_first`: ilk istekte bağlantıyı yanıtsız kapatır.
    #[cfg(target_os = "linux")]
    async fn fake_github(scripts: &[(&str, &str)], drop_first: bool) -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let mut files = std::collections::HashMap::new();
        let mut rels = vec![];
        for (tag, script) in scripts {
            let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(vec![], flate2::Compression::fast()));
            let mut h = tar::Header::new_gnu();
            h.set_size(script.len() as u64);
            h.set_mode(0o755);
            tar.append_data(&mut h, "build/llama-server", script.as_bytes()).unwrap();
            let arch = if std::env::consts::ARCH == "aarch64" { "arm64" } else { "x64" };
            let name = format!("llama-{tag}-bin-ubuntu-vulkan-{arch}.tar.gz");
            files.insert(format!("/{name}"), tar.into_inner().unwrap().finish().unwrap());
            rels.push(json!({"tag_name": tag, "assets": [{"name": name, "size": 1, "browser_download_url": format!("{base}/{name}")}]}));
        }
        let list = serde_json::to_vec(&rels).unwrap();
        let log = std::sync::Arc::new(Mutex::new(vec![]));
        let seen = log.clone();
        tokio::spawn(async move {
            let mut first = drop_first;
            while let Ok((mut c, _)) = l.accept().await {
                let mut b = vec![0u8; 8192];
                let n = c.read(&mut b).await.unwrap_or(0);
                if std::mem::take(&mut first) {
                    continue;
                }
                let path = String::from_utf8_lossy(&b[..n]).split(' ').nth(1).unwrap_or("").to_string();
                seen.lock().unwrap().push(path.clone());
                let body = if path.starts_with("/repos/") { Some(&list) } else { files.get(&path) };
                let (status, body) = body.map_or(("404 Not Found", &[][..]), |b| ("200 OK", &b[..]));
                let head = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = c.write_all(head.as_bytes()).await;
                let _ = c.write_all(body).await;
            }
        });
        (base, log)
    }

    #[cfg(target_os = "linux")]
    fn heal_setup(base: String) -> (tempfile::TempDir, Deps, Settings) {
        let d = tempfile::tempdir().unwrap();
        let mut deps = Deps::new(Paths::with_data_dir(d.path().to_path_buf()), EventBus::new());
        deps.github_api = base;
        deps.http = reqwest::Client::builder().no_proxy().build().unwrap();
        (d, deps, Settings::default())
    }

    #[cfg(target_os = "linux")]
    const GOOD: &str = "#!/bin/sh\necho version: 1\n";
    #[cfg(target_os = "linux")]
    const BAD: &str = "#!/bin/sh\nexit 9\n";

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn heals_missing_then_broken_llama() {
        // İlk bağlantı kopuyor, en yeni derleme çalışmıyor: onarım yeniden dener ve eski derlemeye geçer.
        let (base, log) = fake_github(&[("b30", BAD), ("b29", BAD), ("b20", GOOD)], true).await;
        let (_d, deps, s) = heal_setup(base);
        assert!(deps.heal_once(&s).await);
        let server = find_llama_server(&deps.paths, &s).unwrap();
        assert!(server.starts_with(deps.paths.llama_root().join("b20-vulkan")), "{server:?}");
        assert!(deps.state().llama_failed.is_none() && !deps.state().first_run_done);

        // Sağlamken hiçbir şey indirmez.
        let n = log.lock().unwrap().len();
        assert!(deps.heal_once(&s).await);
        assert_eq!(log.lock().unwrap().len(), n);

        // Kurulu sunucu bozulursa yeniden kurulur.
        std::fs::write(&server, BAD).unwrap();
        assert!(deps.heal_once(&s).await);
        assert!(deps.try_llama_server(&find_llama_server(&deps.paths, &s).unwrap()).await.is_ok());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn heal_gives_up_when_nothing_runs() {
        let (base, log) = fake_github(&[("b30", BAD), ("b20", BAD)], false).await;
        let (_d, deps, s) = heal_setup(base);
        assert!(deps.heal_once(&s).await);
        assert!(find_llama_server(&deps.paths, &s).is_none_or(|p| !p.starts_with(deps.paths.llama_root())));
        assert!(deps.state().llama_failed.is_some());
        // Aynı gün, aynı sürümle yeniden indirmez.
        let n = log.lock().unwrap().len();
        assert!(deps.heal_once(&s).await);
        assert_eq!(log.lock().unwrap().len(), n);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn heal_retries_later_when_offline() {
        let (_d, deps, s) = heal_setup("http://127.0.0.1:1".into());
        assert!(!deps.heal_once(&s).await);
        assert!(deps.state().llama_failed.is_none());
    }

    /// Gerçek llama-server gibi: iki kitaplık yanında yoksa Linux'un iletisiyle 127 döner.
    #[cfg(target_os = "linux")]
    const NEEDS_SSL: &str = "#!/bin/sh\nd=$(dirname \"$0\")\nfor l in libssl.so.3 libcrypto.so.3; do\n  [ -f \"$d/$l\" ] || { \
echo \"$0: error while loading shared libraries: $l: cannot open shared object file: No such file or directory\" >&2; exit 127; }\ndone\n\
echo version: 1\n";

    /// Sahte `apt-get`, `dpkg-deb` ve `pkexec`; çağrılar `cagrilar` dosyasına yazılır.
    #[cfg(target_os = "linux")]
    fn fake_apt(deps: &Deps, apt: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let bin = deps.paths.tools().join("uv"); // PATH'te sistem klasörlerinden önce
        std::fs::create_dir_all(&bin).unwrap();
        let log = bin.join("cagrilar");
        let unpack = "mkdir -p \"$3/usr/lib/x\" && for l in libssl.so.3 libcrypto.so.3; do echo x > \"$3/usr/lib/x/$l\"; done";
        for (name, body) in [("apt-get", apt), ("dpkg-deb", unpack), ("pkexec", "exit 126")] {
            let f = bin.join(name);
            std::fs::write(&f, format!("#!/bin/sh\necho {name} \"$@\" >> '{}'\n{body}\n", log.display())).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        log
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn missing_system_library_comes_from_the_distribution() {
        // Ubuntu 26.10: yalnızca OpenSSL 4 kurulu; libssl.so.3 depodaki libssl3t64 paketinde.
        let (base, _) = fake_github(&[("b30", NEEDS_SSL)], false).await;
        let (_d, deps, s) = heal_setup(base);
        let log = fake_apt(&deps, "[ \"$2\" = libssl3t64 ] && echo deb > libssl3t64_3_amd64.deb");
        assert!(deps.heal_once(&s).await);
        let server = find_llama_server(&deps.paths, &s).unwrap();
        assert!(deps.try_llama_server(&server).await.is_ok(), "{server:?}");
        let calls = std::fs::read_to_string(log).unwrap();
        assert!(calls.starts_with("apt-get download libssl3t64\ndpkg-deb -x "), "{calls}");
        assert!(!calls.contains("pkexec") && calls.lines().count() == 2, "{calls}");
        assert!(!std::fs::read_dir(deps.paths.cache()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("kitaplik-")));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn missing_library_asks_for_password_only_when_the_user_installs() {
        let (base, seen) = fake_github(&[("b30", NEEDS_SSL), ("b20", NEEDS_SSL)], false).await;
        let (_d, deps, s) = heal_setup(base);
        let log = fake_apt(&deps, "echo 'Unable to locate package' >&2; exit 100");
        assert!(deps.heal_once(&s).await);
        assert!(!std::fs::read_to_string(&log).unwrap().contains("pkexec"), "açılışta parola sorulmaz");
        assert_eq!(seen.lock().unwrap().iter().filter(|p| p.ends_with(".tar.gz")).count(), 1, "eski derleme boşuna indirilmez");
        let r = deps.install_batch(&s, &["llama".to_string()], true).await;
        let e = r[0].1.as_ref().unwrap_err();
        assert!(e.contains("libssl.so.3") && e.contains("yeniden deneyin"), "{e}");
        if library_install_command("libssl.so.3").is_some() {
            assert!(std::fs::read_to_string(&log).unwrap().contains("pkexec sh -c"), "kullanıcı kurarken sorulur");
        }
    }

    #[test]
    fn missing_library_is_read_from_the_loader_message() {
        let m = "/home/a/llama-server: error while loading shared libraries: libssl.so.3: cannot open shared object file: No such file or directory";
        assert_eq!(missing_library(m), Some("libssl.so.3"));
        assert_eq!(missing_library("error while loading shared libraries: libc.so.6: version `GLIBC_2.99' not found"), None);
        assert_eq!(missing_library("version: 1"), None);
        assert!(library_install_command("x'; rm -rf /").is_none());
        assert!(missing_library_help("libssl.so.3").contains("libssl"));
    }

    #[test]
    fn heal_failure_expires() {
        let now = chrono::Utc::now();
        let st = |v: &str, h: i64| SetupState {
            llama_failed: Some((v.into(), (now - chrono::Duration::hours(h)).to_rfc3339())),
            ..Default::default()
        };
        let v = env!("CARGO_PKG_VERSION");
        assert!(recently_failed(&st(v, 1), now));
        assert!(!recently_failed(&st(v, 25), now));
        assert!(!recently_failed(&st("0.0.1", 1), now));
        assert!(!recently_failed(&SetupState::default(), now));
    }

    #[test]
    fn runtime_codes_trigger_repair() {
        let e = |code: u32, blocked| LaunchError { code: Some(code as i32), blocked, missing: None, message: String::new() };
        assert!(e(0xC000_0135, false).runtime_suspect() && e(0xC000_0005, false).runtime_suspect());
        assert!(!e(1, false).runtime_suspect() && !e(0xC000_0135, true).runtime_suspect());
    }

    #[test]
    fn vcredist_runs_before_llama() {
        assert!(admin_first(&["vcredist".into(), "longpaths".into()]));
        assert!(!admin_first(&["longpaths".into()]));
    }

    #[test]
    fn launch_failure_explains() {
        assert!(launch_failure(Some(0xC000_0005_u32 as i32), "").contains("Visual C++"));
        assert!(launch_failure(Some(0xC000_0135_u32 as i32), "").contains("DLL"));
        assert!(launch_failure(Some(1), "hata: x").ends_with("çıkış kodu 1.\nhata: x"));
    }

    fn a(n: &str) -> Asset {
        Asset { name: n.into(), browser_download_url: format!("https://x/{n}"), size: 1 }
    }

    fn assets() -> Vec<Asset> {
        [
            "cudart-llama-bin-win-cuda-12.4-x64.zip",
            "cudart-llama-bin-win-cuda-13.5-x64.zip",
            "llama-b12244-bin-macos-arm64.tar.gz",
            "llama-b12244-bin-ubuntu-vulkan-x64.tar.gz",
            "llama-b12244-bin-ubuntu-x64.tar.gz",
            "llama-b12244-bin-ubuntu-rocm-10.0-x64.tar.gz",
            "llama-b12244-bin-win-cpu-x64.zip",
            "llama-b12244-bin-win-cuda-12.4-x64.zip",
            "llama-b12244-bin-win-cuda-13.5-x64.zip",
            "llama-b12244-bin-win-vulkan-x64.zip",
            "llama-b12244-bin-win-vulkan-arm64.zip",
            "llama-b12244-bin-win-rocm-10.0-x64.zip",
            "llama-b12244-bin-linux-arm64-snapdragon.tar.gz",
        ]
        .iter()
        .map(|n| a(n))
        .collect()
    }

    #[test]
    fn picks_assets() {
        let v = pick_llama_assets(&assets(), "windows", "x86_64", "vulkan");
        assert_eq!(v[0].name, "llama-b12244-bin-win-vulkan-x64.zip");
        let c = pick_llama_assets(&assets(), "windows", "x86_64", "cuda");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].name, "llama-b12244-bin-win-cuda-12.4-x64.zip");
        assert_eq!(c[1].name, "cudart-llama-bin-win-cuda-12.4-x64.zip");
        assert_eq!(pick_llama_assets(&assets(), "windows", "x86_64", "cpu")[0].name, "llama-b12244-bin-win-cpu-x64.zip");
        assert_eq!(pick_llama_assets(&assets(), "linux", "x86_64", "vulkan")[0].name, "llama-b12244-bin-ubuntu-vulkan-x64.tar.gz");
        assert_eq!(pick_llama_assets(&assets(), "linux", "x86_64", "cpu")[0].name, "llama-b12244-bin-ubuntu-x64.tar.gz");
        assert_eq!(pick_llama_assets(&assets(), "macos", "aarch64", "metal")[0].name, "llama-b12244-bin-macos-arm64.tar.gz");
        assert_eq!(pick_llama_assets(&assets(), "windows", "aarch64", "vulkan")[0].name, "llama-b12244-bin-win-vulkan-arm64.zip");
    }

    #[test]
    fn zip_slip_blocked() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let zpath = dir.path().join("t.zip");
        {
            let f = std::fs::File::create(&zpath).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let o: zip::write::SimpleFileOptions = Default::default();
            z.start_file("../kotu.txt", o).unwrap();
            z.write_all(b"x").unwrap();
            z.start_file("iyi/a.txt", o).unwrap();
            z.write_all(b"y").unwrap();
            z.finish().unwrap();
        }
        let out = dir.path().join("out");
        extract_archive(&zpath, &out).unwrap();
        assert!(out.join("iyi").join("a.txt").is_file());
        assert!(!dir.path().join("kotu.txt").exists());
    }
}
