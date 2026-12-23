//! Ses: isteğe bağlı STT (Whisper) ve TTS (Feride/Ahenk Cep, Piper) sunucularının denetimi.
//! Ses arayüzde (WebView) çalınır; v5.3.8'deki gibi her cümle için ayrı bir oynatıcı süreci açılmaz.
//! Sunucular İş Nesnesi'ne bağlıdır, yalnızca 127.0.0.1'i dinler ve yalnızca FerIDE'nin bildiği rastgele bir anahtarla
//! çalışır (başka bir program ya da web sayfası kullanamaz); hiçbiri çalışırken internete çıkmaz. Kapanan bir sunucu
//! sonraki istekte kendiliğinden yeniden başlatılır.
//!
//! Konuşma tanıma iki motorla yapılır:
//! - GPU: whisper.cpp sunucusu (Vulkan/Metal) + Whisper large-v3-turbo — doğru ve hızlı (~0,5 sn). Yalnızca resmî
//!   paketteki dosya çalıştırılır (bkz. `genuine_server`).
//! - CPU: Python faster-whisper (small / large-v3-turbo) — GPU yoksa, GPU motoru hata verirse ya da ekran kartı
//!   meşgul olduğu için gecikirse (model sunucusu uzun bir istemi işlerken whisper.cpp saniyelerce bekler). Gecikmede
//!   işlemci motoru hemen hazırlanır, iki motordan önce biten kullanılır. İşlemcide aynı anda tek kayıt çevrilir: üst
//!   üste binen işler birbirini yavaşlatıp yanıtı yarım dakika geciktiriyordu.

use base64::Engine;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// GPU konuşma tanıma modeli (ggerganov/whisper.cpp, MIT).
pub const GGML_STT_MODEL: &str = "ggml-large-v3-turbo-q8_0.bin";
/// Resmî paketteki (deps-whisper-v1.9.5) whisper.cpp sunucusunun SHA-256'sı; boşsa bu sistem için denetlenmez.
/// Neden denetleniyor: 2026-12-21'de dosyanın yerine, sesi önce bir "konuşmacı süzgecinden" geçiren başka bir program
/// konmuştu. Süzgeç kullanıcının sözlerinin çoğunu "başkası konuşuyor" sanıp atıyordu; Feride duymaz oldu.
pub const GENUINE_SERVER: &str = if cfg!(all(windows, target_arch = "x86_64")) {
    "6646c8048ff930f87297ba463605fae7811c2afb21ff7580117fc80b5892c2a7"
} else {
    ""
};
/// Whisper'a bağlam ipucu: asistanın adını ve Türkçe konuşmayı doğru yazması için.
const STT_PROMPT: &str = "Bu Türkçe bir konuşmadır. Feride bir yapay zeka asistanıdır.";
/// Tek sözcüklük kayıtlarda onun yerine geçer: "dur", "sus" gibi sözler bağlamsız kalınca yanlış yazılıyordu ("dön", "sıs").
/// "Evet" ve "tamam" bilerek yok: bir söz kırıntısı onay sanılmasın.
const STT_SHORT_PROMPT: &str = "Dur. Sus. Hayır. Yeter. İptal.";
/// Bundan kısa kayıt (sn) tek sözcüktür (başındaki ~0,45 ve sonundaki en çok 0,8 sn sessizlikle birlikte).
const SHORT_SECS: f64 = 1.8;

/// [BLANK_AUDIO], (müzik) gibi işaretler.
static SOUND_TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\[[^\]]*\]|\([^)]*müzik[^)]*\)").unwrap());
/// Whisper'ın gürültüde ve sessizlikte uydurduğu cümleler (video altyazılarından öğrenmiş); klavye sesi ya da kapı vuruşu çoğu
/// kez "İzlediğiniz için teşekkür ederim." oluyor. Küçük harfe çevrilmiş, aksansız ve noktalamasız **bütün** cümleyle
/// karşılaştırılır: "sonuna izlediğiniz için teşekkürler yaz" ya da "videoya altyazı ekle" gerçek sözdür, dokunulmaz.
static INVENTED: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"^((beni |bizi |videomu |videomuzu )?(izlediginiz|dinlediginiz|seyrettiginiz) icin (cok )?tesekkur(ler| ederim| ederiz)|(.* )?abone olmayi( .*)? unutmayin|(bir )?sonraki videoda gorus(mek uzere|uruz|elim)|iyi seyirler|(ceviri ve )?altyazi( m k)?|altya|muzik|.*amara org.*)$",
    )
    .unwrap()
});

use crate::paths::Paths;
use crate::proc::KillHandle;

#[derive(Clone, Debug, Serialize, Default)]
pub struct VoiceStatus {
    pub installed: bool,
    pub stt: String,
    pub tts: String,
    /// TTS sunucusunda gerçekten yüklenen sesler (female = Feride/Ahenk Cep, male = Piper DFKI).
    pub voices: Option<serde_json::Value>,
    /// Konuşma tanıma motoru: "gpu" (whisper.cpp) | "cpu" (faster-whisper) | null (henüz başlamadı)
    pub stt_engine: Option<String>,
    /// Ses paketi eski sürüm (kadın sesi bağımlılıkları / yeni Whisper modelleri yok) ya da konuşma tanıma programı
    /// değiştirilmiş ve özgünü yok: Kurulum'dan güncellenmeli.
    pub update_needed: bool,
    /// Konuşma tanıma programının yerine başka bir program konmuş; FerIDE özgün dosyayı kullanıyor.
    pub server_replaced: bool,
    pub error: Option<String>,
}

struct Srv {
    port: u16,
    kill: KillHandle,
    /// Bu çalıştırmaya özel rastgele değer: Python sunucularında istek başlığı, whisper.cpp'de adres öneki.
    key: String,
    /// Son kullanım (boştaki işlemci motorunu kapatmak için).
    used: Instant,
}

impl Srv {
    fn touch(&mut self) -> (u16, String) {
        self.used = Instant::now();
        (self.port, self.key.clone())
    }
}

type Slot = Arc<Mutex<Option<Srv>>>;

/// Kaydın ne için çevrildiği: ekran kartı meşgulken hangi motorun kullanılacağını belirler.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Purpose {
    /// Kullanıcının bitmiş sözü (canlı sohbet, Telegram): en doğru sonuç, olabildiğince çabuk.
    #[default]
    Speech,
    /// Kısa duraklamada erken çeviri (söz bitmişse sonuç hazır olur): yalnızca boştaki ekran kartında. İşlemcide
    /// yapılmaz: söz sürerse boşuna yapılmış olur ve asıl çeviriyi geciktirir.
    Early,
    /// "Hey Feride" denetimi: ekran kartı meşgulse işlemcide küçük modelle; o da meşgulse atlanır.
    Wake,
    /// Konuşma sürerken ara denetim: ekran kartı meşgulse atlanır.
    Check,
}

impl Purpose {
    pub fn parse(s: &str) -> Self {
        match s {
            "wake" => Self::Wake,
            "check" => Self::Check,
            "early" => Self::Early,
            _ => Self::Speech,
        }
    }
}

/// Yazıya dökülen kayıt.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Transcript {
    pub text: String,
    /// gpu | cpu | cpu-fast (küçük model: kaba sonuç)
    pub engine: &'static str,
    /// Sözü kim söyledi; ses ayırma kapalıysa yok (bkz. `speaker`). Çevirinin yanında bulunur, onu etkilemez.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub who: Option<crate::speaker::Who>,
}

/// Python ses sunucuları.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Server {
    /// Konuşma tanıma; `accurate`: önce büyük (doğru) model yüklenir, yoksa küçük ve çabuk olan. Öbürü gerekince.
    Stt { accurate: bool },
    Tts,
}

impl Server {
    fn name(self) -> &'static str {
        if self == Self::Tts {
            "tts"
        } else {
            "stt"
        }
    }
}

/// GPU konuşma tanımanın durumu.
#[derive(Clone, Copy, Debug, Default)]
enum GpuState {
    #[default]
    Usable,
    /// Bilgisayarda uygun ekran kartı yok: bu oturumda yeniden denenmez.
    Absent,
    /// Başlatılamadı ya da art arda kapandı (ör. bellek doluydu): bu andan sonra yeniden denenir.
    RetryAt(Instant),
}

enum GpuError {
    NoGpu,
    Failed(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for GpuError {
    fn from(e: E) -> Self {
        Self::Failed(e.into())
    }
}

/// GPU motorunun durumu ve art arda başarısızlık sayısı (kapanışı izleyen görevle paylaşılır).
#[derive(Default)]
struct GpuHealth {
    state: Mutex<GpuState>,
    fails: AtomicU32,
}

impl GpuHealth {
    fn usable(&self) -> bool {
        match *self.state.lock().unwrap() {
            GpuState::Usable => true,
            GpuState::Absent => false,
            GpuState::RetryAt(t) => Instant::now() >= t,
        }
    }
    /// Uzun süre sorunsuz çalıştı: bir sonraki sorunda yeniden kısa süre beklenir.
    fn healthy(&self) {
        self.fails.store(0, Ordering::Relaxed);
    }
    /// 30 sn, 1 dk, 2 dk … en çok 10 dk sonra yeniden denenir.
    fn failed(&self) {
        let n = self.fails.fetch_add(1, Ordering::Relaxed).min(5);
        let wait = Duration::from_secs((30u64 << n).min(600));
        *self.state.lock().unwrap() = GpuState::RetryAt(Instant::now() + wait);
    }
    fn set(&self, s: GpuState) {
        *self.state.lock().unwrap() = s;
    }
}

pub struct Voice {
    paths: Paths,
    http: reqwest::Client,
    stt: Slot,
    tts: Slot,
    /// whisper.cpp GPU sunucusu
    gpu: Slot,
    health: Arc<GpuHealth>,
    voices: Mutex<Option<serde_json::Value>>,
    /// Her sunucunun kendi başlatma kilidi var: canlı sohbet açılırken ikisi aynı anda yüklenir.
    stt_start: tokio::sync::Mutex<()>,
    tts_start: tokio::sync::Mutex<()>,
    gpu_start: tokio::sync::Mutex<()>,
    /// GPU konuşma tanıma bu ana kadar yavaş sayılır: o sürede işlemcideki motor (hazırsa) kullanılır.
    gpu_slow_until: Mutex<Option<Instant>>,
    /// İşlemci motoru arka planda başlatılıyor.
    cpu_starting: AtomicBool,
    /// İşlemcide aynı anda tek çeviri.
    cpu_job: tokio::sync::Mutex<()>,
    /// Konuşma tanıma programının yerine başka bir program konmuş (`genuine_server`).
    replaced: AtomicBool,
    /// Değiştirilmiş ve özgün dosya klasörde yok: ses paketi yeniden kurulmalı.
    server_missing: AtomicBool,
}

/// GPU yavaş görülünce işlemci motoru bu süre kullanılır; sonra GPU yeniden denenir.
const GPU_SLOW_HOLD: Duration = Duration::from_secs(20);
/// Ekran kartı motoru çalışırken işlemci motoru bu kadar kullanılmadıysa kapatılır (1–2 GB bellek boşalır).
const CPU_IDLE: Duration = Duration::from_secs(5 * 60);
/// Bu süreden kısa çalışıp kapanan GPU sunucusu başarısız sayılır (art arda çökmede durmadan yeniden başlatılmaz).
const GPU_MIN_LIFE: Duration = Duration::from_secs(60);

/// `dir` içindeki özgün whisper.cpp sunucusu: önce beklenen dosya, o değiştirilmişse aynı klasörde duran özgün kopyası
/// (ör. `whisper-server-orig.exe`). `expected` boşsa beklenen dosya olduğu gibi döner.
pub fn genuine_server(dir: &Path, expected: &str) -> Option<PathBuf> {
    let main = dir.join(if cfg!(windows) { "whisper-server.exe" } else { "whisper-server" });
    if expected.is_empty() {
        return main.is_file().then_some(main);
    }
    let ok = |p: &Path| crate::deps::sha256_file(p).is_ok_and(|h| h.eq_ignore_ascii_case(expected));
    if main.is_file() && ok(&main) {
        return Some(main);
    }
    let mut others: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| *p != main && p.is_file() && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("whisper-server")))
        .collect();
    others.sort();
    others.into_iter().find(|p| ok(p))
}

/// GPU çevirisi bu süreyi aşarsa ekran kartı meşgul sayılır. Boşta ~0,5 sn sürer (20 sn'lik kayıt ~1,5 sn);
/// işlemci motoru kısa bir kaydı ~3-4 sn'de çevirir.
fn gpu_limit(audio_secs: f64) -> Duration {
    Duration::from_secs_f64((audio_secs * 0.6).max(2.5))
}

/// WAV kaydının süresi (saniye; başlık okunamazsa 0).
fn wav_seconds(wav: &[u8]) -> f64 {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" {
        return 0.0;
    }
    let ch = u16::from_le_bytes([wav[22], wav[23]]).max(1) as f64;
    let rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]) as f64;
    let bits = u16::from_le_bytes([wav[34], wav[35]]).max(8) as f64;
    if rate <= 0.0 {
        return 0.0;
    }
    (wav.len() - 44) as f64 / (rate * ch * bits / 8.0)
}

/// Sunucu kapanınca (çökme, bellek yetmezliği) yuvasını boşaltır: sonraki istek onu yeniden başlatır. Eskiden yuva dolu
/// kalıyor, FerIDE yeniden açılana kadar bütün istekler başarısız oluyordu.
fn watch_exit(mut child: tokio::process::Child, slot: Slot, port: u16, name: &'static str, gpu: Option<Arc<GpuHealth>>) {
    let started = Instant::now();
    tokio::spawn(async move {
        let st = child.wait().await;
        let mut g = slot.lock().unwrap();
        // FerIDE'nin kendisi kapattıysa yuva zaten boşaltılmıştır.
        if !g.as_ref().is_some_and(|s| s.port == port) {
            return;
        }
        *g = None;
        drop(g);
        match gpu {
            Some(h) if started.elapsed() < GPU_MIN_LIFE => h.failed(),
            Some(h) => h.healthy(),
            None => {}
        }
        let how = st.map(|s| s.to_string()).unwrap_or_else(|e| e.to_string());
        tracing::warn!("ses sunucusu kapandı ({name}, {how}); gerekince yeniden başlatılacak");
    });
}

fn new_key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

impl Voice {
    pub fn new(paths: Paths) -> Self {
        Self {
            paths,
            // Yerel sunucular: sistem vekil sunucusu (proxy) kullanılmaz.
            http: reqwest::Client::builder().timeout(Duration::from_secs(120)).no_proxy().build().unwrap(),
            stt: Slot::default(),
            tts: Slot::default(),
            gpu: Slot::default(),
            health: Arc::default(),
            voices: Mutex::new(None),
            stt_start: tokio::sync::Mutex::new(()),
            tts_start: tokio::sync::Mutex::new(()),
            gpu_start: tokio::sync::Mutex::new(()),
            gpu_slow_until: Mutex::new(None),
            cpu_starting: AtomicBool::new(false),
            cpu_job: tokio::sync::Mutex::new(()),
            replaced: AtomicBool::new(false),
            server_missing: AtomicBool::new(false),
        }
    }

    pub fn installed(&self) -> bool {
        self.paths.pyenv_python().is_file() && self.paths.pyenv().join(".feride-voice").exists()
    }

    pub fn status(&self) -> VoiceStatus {
        let ready = |s: &Slot| s.lock().unwrap().is_some();
        let (stt, gpu) = (ready(&self.stt), ready(&self.gpu));
        let state = |on: bool| if on { "ready".to_string() } else { "stopped".to_string() };
        VoiceStatus {
            installed: self.installed(),
            stt: state(stt),
            tts: state(ready(&self.tts)),
            voices: self.voices.lock().unwrap().clone(),
            stt_engine: if gpu {
                Some("gpu".into())
            } else if stt {
                Some("cpu".into())
            } else {
                None
            },
            update_needed: self.installed()
                && (self.server_missing.load(Ordering::Relaxed)
                    || !std::fs::read_to_string(self.paths.pyenv().join(".feride-voice"))
                        .unwrap_or_default()
                        .contains(crate::deps::VOICE_PACK)),
            server_replaced: self.replaced.load(Ordering::Relaxed),
            error: None,
        }
    }

    /// Python sunucusunun portu ve anahtarı; çalışmıyorsa başlatır ve hazır olmasını bekler.
    async fn ensure(&self, server: Server) -> anyhow::Result<(u16, String)> {
        let which = server.name();
        let (slot, start) = if server == Server::Tts { (&self.tts, &self.tts_start) } else { (&self.stt, &self.stt_start) };
        if let Some(s) = slot.lock().unwrap().as_mut() {
            return Ok(s.touch());
        }
        let _g = start.lock().await;
        if let Some(s) = slot.lock().unwrap().as_mut() {
            return Ok(s.touch());
        }
        if !self.installed() {
            anyhow::bail!("Ses paketi kurulu değil. Ayarlar > Kurulum'dan \"Ses paketi\"ni kurun.");
        }
        let port = crate::llama::free_port().ok_or_else(|| anyhow::anyhow!("boş port yok"))?;
        let script = self.paths.resources().join("python").join(format!("{which}_server.py"));
        let mut args = vec![script.to_string_lossy().to_string()];
        if server != Server::Tts {
            args.extend(["--port".into(), port.to_string()]);
        }
        // Son çalıştırmanın çıktısı (başlamazsa nedeni burada). Söylenenler yazılmaz.
        let log = std::fs::File::create(self.paths.logs().join(format!("{which}_server.log")))?;
        let key = new_key();
        let mut cmd = crate::proc::command(&self.paths, &self.paths.pyenv_python().to_string_lossy(), &args);
        cmd.env("FERIDE_ROOT", self.paths.voice())
            .env("FERIDE_TTS_PORT", port.to_string())
            .env("FERIDE_VOICE_KEY", &key)
            .env("FERIDE_STT_PRELOAD", if server == (Server::Stt { accurate: false }) { "fast" } else { "accurate" })
            .env("PYTHONIOENCODING", "utf-8")
            .env("HF_HOME", self.paths.cache().join("hf"))
            .stdout(std::process::Stdio::from(log.try_clone()?))
            .stderr(std::process::Stdio::from(log));
        let (mut child, kill) = crate::proc::spawn(&mut cmd)?;
        // Hazır olmasını bekle (model yükleme 30 sn'ye kadar sürebilir).
        let url = format!("http://127.0.0.1:{port}/health");
        for _ in 0..240 {
            // Süreç hemen kapandıysa (ör. Windows Akıllı Uygulama Denetimi Python'u engelledi) 60 sn bekleme.
            if let Ok(Some(st)) = child.try_wait() {
                if crate::winsec::sac_enforced() {
                    anyhow::bail!("Ses sunucusu ({which}) başlamadı. {}", crate::winsec::SAC_HELP);
                }
                anyhow::bail!("Ses sunucusu ({which}) kapandı ({st}); ayrıntı: logs/{which}_server.log");
            }
            if let Ok(r) = self.http.get(&url).timeout(Duration::from_secs(2)).send().await {
                if r.status().is_success() {
                    if server == Server::Tts {
                        if let Ok(j) = r.json::<serde_json::Value>().await {
                            *self.voices.lock().unwrap() = Some(j["voices"].clone());
                        }
                    }
                    *slot.lock().unwrap() = Some(Srv { port, kill, key: key.clone(), used: Instant::now() });
                    watch_exit(child, Arc::clone(slot), port, which, None);
                    return Ok((port, key));
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        kill.kill_tree();
        if crate::winsec::sac_enforced() {
            anyhow::bail!("Ses sunucusu ({which}) başlamadı. {}", crate::winsec::SAC_HELP);
        }
        anyhow::bail!("Ses sunucusu ({which}) 60 saniyede başlamadı.")
    }

    /// Yanıt vermeyen sunucuyu kapatır (yalnızca hâlâ aynı sunucuysa); sonraki `ensure` yenisini başlatır.
    fn drop_server(&self, slot: &Slot, port: u16) {
        let mut g = slot.lock().unwrap();
        if g.as_ref().is_some_and(|s| s.port == port) {
            if let Some(s) = g.take() {
                s.kill.kill_tree();
            }
        }
    }

    fn gpu_model(&self) -> PathBuf {
        self.paths.voice().join("models").join("whisper-ggml").join(GGML_STT_MODEL)
    }

    /// Özgün whisper.cpp sunucusu ve GPU modeli kuruluysa yolları.
    async fn gpu_files(&self) -> Option<(PathBuf, PathBuf)> {
        let model = self.gpu_model();
        let dir = self.paths.tools().join("whisper");
        if !model.is_file() || !dir.is_dir() {
            return None;
        }
        let d = dir.clone();
        let exe = tokio::task::spawn_blocking(move || genuine_server(&d, GENUINE_SERVER)).await.ok().flatten();
        let main = dir.join(if cfg!(windows) { "whisper-server.exe" } else { "whisper-server" });
        let replaced = main.is_file() && exe.as_ref() != Some(&main);
        self.replaced.store(replaced, Ordering::Relaxed);
        self.server_missing.store(exe.is_none(), Ordering::Relaxed);
        match &exe {
            Some(e) if replaced => {
                tracing::warn!("konuşma tanıma programı değiştirilmiş ({}); özgün dosya kullanılıyor: {}", main.display(), e.display())
            }
            None if replaced => {
                tracing::warn!("konuşma tanıma programı değiştirilmiş ve özgünü bulunamadı ({}); çalıştırılmadı", main.display())
            }
            _ => {}
        }
        exe.map(|e| (e, model))
    }

    /// GPU konuşma tanıma sunucusunu başlatır. GPU bulunamazsa (yalnızca CPU) kapatır ve `None` döner;
    /// o durumda Python faster-whisper (CTranslate2 int8) işlemcide daha hızlıdır.
    async fn ensure_gpu(&self) -> Option<(u16, String)> {
        if let Some(s) = self.gpu.lock().unwrap().as_mut() {
            return Some(s.touch());
        }
        if !self.health.usable() {
            return None;
        }
        let _g = self.gpu_start.lock().await;
        if let Some(s) = self.gpu.lock().unwrap().as_mut() {
            return Some(s.touch());
        }
        // Beklerken başka bir istek denemiş ve başaramamış olabilir.
        if !self.health.usable() {
            return None;
        }
        let Some((exe, model)) = self.gpu_files().await else {
            self.health.failed();
            return None;
        };
        match self.start_gpu(&exe, &model).await {
            Ok(s) => {
                self.health.set(GpuState::Usable);
                Some(s)
            }
            Err(GpuError::NoGpu) => {
                tracing::warn!("GPU konuşma tanıma kullanılamıyor (uygun ekran kartı yok), işlemciye geçiliyor");
                self.health.set(GpuState::Absent);
                None
            }
            Err(GpuError::Failed(e)) => {
                tracing::warn!("GPU konuşma tanıma başlatılamadı, işlemciye geçiliyor: {e}");
                self.health.failed();
                None
            }
        }
    }

    async fn start_gpu(&self, exe: &Path, model: &Path) -> Result<(u16, String), GpuError> {
        let port = crate::llama::free_port().ok_or_else(|| anyhow::anyhow!("boş port yok"))?;
        let log_path = self.paths.logs().join("whisper_server.log");
        let log = std::fs::File::create(&log_path)?;
        let key = new_key();
        let args: Vec<String> = vec![
            "-m".into(),
            model.to_string_lossy().into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            port.to_string(),
            // whisper.cpp'de API anahtarı yok: bütün adresler bilinmeyen bir önekin altında (bir web sayfası porta ulaşsa
            // bile `/load` ile dosya açtıramaz).
            "--request-path".into(),
            format!("/{key}"),
            "-l".into(),
            "tr".into(),
            "-t".into(),
            "4".into(),
            "-bs".into(),
            "5".into(),
            "-fa".into(),
            "--prompt".into(),
            STT_PROMPT.into(),
        ];
        let mut cmd = crate::proc::command(&self.paths, &exe.to_string_lossy(), &args);
        cmd.stdout(std::process::Stdio::from(log.try_clone()?)).stderr(std::process::Stdio::from(log));
        let (mut child, kill) = crate::proc::spawn(&mut cmd)?;
        let url = format!("http://127.0.0.1:{port}/{key}/");
        for _ in 0..240 {
            if let Ok(Some(st)) = child.try_wait() {
                return Err(anyhow::anyhow!("whisper-server kapandı ({st}); ayrıntı: {}", log_path.display()).into());
            }
            if self.http.get(&url).timeout(Duration::from_secs(2)).send().await.is_ok() {
                // Gerçekten GPU mu? whisper.cpp yalnızca CPU bulduysa Python motoru daha hızlı.
                let out = std::fs::read_to_string(&log_path).unwrap_or_default().to_lowercase();
                let gpu = (out.contains("vulkan") && !out.contains("found 0 vulkan devices")) || out.contains("metal");
                if !gpu || out.contains("no gpu found") {
                    kill.kill_tree();
                    return Err(GpuError::NoGpu);
                }
                tracing::info!("GPU konuşma tanıma hazır (whisper.cpp, port {port})");
                *self.gpu.lock().unwrap() = Some(Srv { port, kill, key: key.clone(), used: Instant::now() });
                watch_exit(child, Arc::clone(&self.gpu), port, "whisper", Some(Arc::clone(&self.health)));
                // İlk çıkarım GPU hesap grafiğini hazırlar (~2 sn); kullanıcının ilk cümlesi beklemesin.
                let _ = tokio::time::timeout(Duration::from_secs(20), self.transcribe_gpu(port, &key, &silent_wav(1000), Purpose::Speech)).await;
                return Ok((port, key));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        kill.kill_tree();
        Err(anyhow::anyhow!("whisper-server 60 saniyede başlamadı").into())
    }

    async fn transcribe_gpu(&self, port: u16, key: &str, wav: &[u8], purpose: Purpose) -> anyhow::Result<String> {
        // multipart/form-data elle kurulur (reqwest'in multipart özelliğine gerek yok).
        let boundary = format!("feride{}", uuid::Uuid::new_v4().simple());
        let mut body: Vec<u8> = Vec::with_capacity(wav.len() + 1024);
        let field = |b: &mut Vec<u8>, name: &str, value: &str| {
            b.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
        };
        field(&mut body, "response_format", "json");
        field(&mut body, "language", "tr");
        field(&mut body, "temperature", "0.0");
        if purpose != Purpose::Wake && wav_seconds(wav) < SHORT_SECS {
            field(&mut body, "prompt", STT_SHORT_PROMPT);
        }
        body.extend(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"ses.wav\"\r\nContent-Type: audio/wav\r\n\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(wav);
        body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
        let started = Instant::now();
        let r = self
            .http
            .post(format!("http://127.0.0.1:{port}/{key}/inference"))
            .header("Content-Type", format!("multipart/form-data; boundary={boundary}"))
            .body(body)
            .send()
            .await?
            .error_for_status()?;
        let j: serde_json::Value = r.json().await?;
        if let Some(e) = j["error"].as_str() {
            anyhow::bail!("{e}");
        }
        let text = clean_transcript(j["text"].as_str().unwrap_or_default());
        // Gizlilik: söylenenler günlüğe yazılmaz ("Hey Feride" açıkken ortamdaki konuşmalar da çevrilir).
        tracing::info!("GPU konuşma tanıma: {:.2} sn → {} karakter", started.elapsed().as_secs_f64(), text.chars().count());
        Ok(text)
    }

    fn gpu_slow(&self) -> bool {
        self.gpu_slow_until.lock().unwrap().is_some_and(|t| Instant::now() < t)
    }

    /// İşlemci motorunu başlatır (GPU gecikirken kullanılmak üzere). Yarıda kesilmemesi için ayrı görevde
    /// çağrılmalıdır (`transcribe_with`'e verilen `start_cpu`).
    pub async fn start_cpu(&self, purpose: Purpose, quality: &str) {
        if self.cpu_starting.swap(true, Ordering::Relaxed) {
            return;
        }
        if let Err(e) = self.ensure(cpu_server(purpose, quality)).await {
            tracing::warn!("işlemci konuşma tanıma motoru başlatılamadı: {e}");
        }
        self.cpu_starting.store(false, Ordering::Relaxed);
    }

    /// Canlı sohbet öncesi konuşma tanıma ve ses sunucularını aynı anda başlatır (ilk yanıt beklemesin). Konuşma tanıma
    /// başlamazsa hata döner; yalnızca seslendirme başlamadıysa nedeni `VoiceStatus::error` içindedir (sohbet yazılı sürer,
    /// her yanıtta yeniden denenir).
    pub async fn warmup(&self) -> anyhow::Result<VoiceStatus> {
        let hear = async {
            if self.ensure_gpu().await.is_none() {
                self.ensure(Server::Stt { accurate: true }).await?;
            }
            anyhow::Ok(())
        };
        let (hear, speak) = tokio::join!(hear, self.ensure(Server::Tts));
        hear?;
        Ok(VoiceStatus { error: speak.err().map(|e| e.to_string()), ..self.status() })
    }

    /// Ses kaydını yazıya çevirir. `audio` base64 (webm/wav/ogg).
    /// `vad`: false ise sunucudaki Silero VAD atlanır (kayıt arayüzde zaten konuşma olarak ayrıldıysa).
    /// `quality`: auto | fast | accurate (bkz. `VoiceSettings::stt_quality`).
    pub async fn transcribe(&self, audio_b64: &str, mime: &str, vad: bool, quality: &str) -> anyhow::Result<String> {
        self.transcribe_with(audio_b64, mime, vad, quality, Purpose::Speech, false, &|| {}).await.map(|t| t.text)
    }

    /// `gpu_busy`: ekran kartının uzun bir istemle meşgul olduğu biliniyor (model sunucusu; bkz. `flights`): gecikme
    /// beklenmeden işlemci motoru da devreye girer. `start_cpu`: işlemci motorunu ayrı bir görevde başlatır
    /// (`Voice::start_cpu`).
    #[allow(clippy::too_many_arguments)]
    pub async fn transcribe_with(
        &self,
        audio_b64: &str,
        mime: &str,
        vad: bool,
        quality: &str,
        purpose: Purpose,
        gpu_busy: bool,
        start_cpu: &(dyn Fn() + Sync),
    ) -> anyhow::Result<Transcript> {
        // Yalnızca boştaki ekran kartında yapılan ara işler: orada yapılamıyorsa atlanır.
        let optional = purpose == Purpose::Early || (purpose == Purpose::Check && self.health.usable() && self.gpu_model().is_file());
        let gpu_text = |text: String| Transcript { text, engine: "gpu", who: None };
        let bytes = base64::engine::general_purpose::STANDARD.decode(audio_b64)?;
        if bytes.len() > 50 << 20 {
            anyhow::bail!("ses kaydı çok büyük");
        }
        // GPU motoru: en doğru model, hızlı. "fast" kipinde ve WAV dışı kayıtlarda Python motoru kullanılır. GPU meşgulse
        // ya da az önce geciktiyse ve işlemci motoru hazırsa o kullanılır.
        let cpu_ready = self.stt.lock().unwrap().is_some();
        let busy = gpu_busy || self.gpu_slow();
        if optional && busy {
            anyhow::bail!("ekran kartı meşgul; ara çeviri atlandı");
        }
        if quality != "fast" && mime.contains("wav") && !(busy && cpu_ready) {
            if let Some((port, key)) = self.ensure_gpu().await {
                let gpu = self.transcribe_gpu(port, &key, &bytes, purpose);
                tokio::pin!(gpu);
                let limit = if gpu_busy { Duration::from_millis(300) } else { gpu_limit(wav_seconds(&bytes)) };
                match tokio::time::timeout(limit, &mut gpu).await {
                    Ok(Ok(t)) => {
                        self.unload_idle_cpu();
                        return Ok(gpu_text(t));
                    }
                    Ok(Err(e)) => tracing::warn!("GPU konuşma tanıma hatası, işlemciye geçiliyor: {e}"),
                    Err(_) if !self.installed() => return gpu.await.map(gpu_text),
                    Err(_) => {
                        *self.gpu_slow_until.lock().unwrap() = Some(Instant::now() + GPU_SLOW_HOLD);
                        if optional {
                            anyhow::bail!("ekran kartı meşgul; ara çeviri atlandı");
                        }
                        // GPU kuyrukta bekliyor: işlemci motoru hazırlanır, önce biten kullanılır.
                        tracing::info!("GPU konuşma tanıma gecikti (ekran kartı meşgul); işlemci motoru devreye giriyor");
                        start_cpu();
                        let cpu = self.transcribe_cpu_when_ready(&bytes, mime, vad, quality, purpose);
                        tokio::pin!(cpu);
                        return tokio::select! {
                            r = &mut gpu => match r {
                                Ok(t) => Ok(gpu_text(t)),
                                Err(e) => {
                                    tracing::warn!("GPU konuşma tanıma hatası: {e}");
                                    cpu.await
                                }
                            },
                            r = &mut cpu => match r {
                                Ok(t) => {
                                    tracing::info!("konuşma işlemci motorunda çevrildi (GPU beklenmedi)");
                                    Ok(t)
                                }
                                Err(e) => {
                                    tracing::warn!("işlemci konuşma tanıma kullanılamadı: {e}");
                                    gpu.await.map(gpu_text)
                                }
                            },
                        };
                    }
                }
            }
        }
        if optional {
            anyhow::bail!("ara çeviri atlandı");
        }
        let (port, key) = self.ensure(cpu_server(purpose, quality)).await?;
        self.transcribe_cpu(port, &key, &bytes, mime, vad, quality, purpose).await
    }

    /// Ekran kartı motoru çalışıyor ve işlemci motoru bir süredir kullanılmadı: kapatılır.
    fn unload_idle_cpu(&self) {
        let mut g = self.stt.lock().unwrap();
        if g.as_ref().is_some_and(|s| s.used.elapsed() > CPU_IDLE) {
            if let Some(s) = g.take() {
                s.kill.kill_tree();
                tracing::info!("işlemci konuşma tanıma motoru boşta: kapatıldı");
            }
        }
    }

    /// İşlemci motoru hazır olunca (başka bir görev başlatıyor) çevirir; başlamazsa hata döner.
    async fn transcribe_cpu_when_ready(
        &self,
        bytes: &[u8],
        mime: &str,
        vad: bool,
        quality: &str,
        purpose: Purpose,
    ) -> anyhow::Result<Transcript> {
        let asked = Instant::now();
        let (port, key) = loop {
            let ready = self.stt.lock().unwrap().as_mut().map(Srv::touch);
            if let Some(p) = ready {
                break p;
            }
            if !self.cpu_starting.load(Ordering::Relaxed) && asked.elapsed() > Duration::from_secs(2) {
                anyhow::bail!("işlemci motoru başlamadı");
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        self.transcribe_cpu(port, &key, bytes, mime, vad, quality, purpose).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn transcribe_cpu(
        &self,
        port: u16,
        key: &str,
        bytes: &[u8],
        mime: &str,
        vad: bool,
        quality: &str,
        purpose: Purpose,
    ) -> anyhow::Result<Transcript> {
        // Aynı anda tek çeviri. Uyandırma denetimi sıra beklemez (bir sonraki parça denenir) ve küçük, çabuk modelle yapılır.
        let _job = if purpose == Purpose::Speech {
            self.cpu_job.lock().await
        } else {
            self.cpu_job.try_lock().map_err(|_| anyhow::anyhow!("konuşma tanıma meşgul"))?
        };
        let quality = if purpose == Purpose::Speech { quality } else { "fast" };
        let sent = self
            .http
            .post(format!("http://127.0.0.1:{port}/transcribe"))
            .header("X-Feride-Key", key)
            .header("Content-Type", mime)
            .header("X-Language", "tr")
            .header("X-Vad", if vad { "on" } else { "off" })
            .header("X-Quality", quality)
            .body(bytes.to_vec())
            .send()
            .await;
        let r = match sent {
            Ok(r) => r,
            Err(e) => {
                // Sunucu yanıt vermiyor: kapatılır, sonraki konuşmada yenisi açılır.
                self.drop_server(&self.stt, port);
                return Err(e.into());
            }
        };
        let j: serde_json::Value = r.json().await?;
        if let Some(e) = j["error"].as_str() {
            anyhow::bail!("{e}");
        }
        let text = clean_transcript(j["text"].as_str().unwrap_or_default().trim());
        Ok(Transcript { text, engine: if quality == "fast" { "cpu-fast" } else { "cpu" }, who: None })
    }

    /// Hep aynı olan kısa yanıtlar ("Evet, dinliyorum.") bir kez seslendirilip saklanır: açılışta işlemciyi yormaz, anında
    /// çalınır. Kullanıcının sohbetleri saklanmaz (yalnızca arayüzün `keep` ile istediği sabit sözler).
    pub async fn speak_kept(&self, text: &str, voice: &str, speed: f32) -> anyhow::Result<String> {
        use sha2::{Digest, Sha256};
        let key = hex::encode(Sha256::digest(format!("{}|{voice}|{speed}|{text}", crate::deps::VOICE_PACK)));
        let file = self.paths.cache().join("sozler").join(format!("{}.wav", &key[..24]));
        let engine = base64::engine::general_purpose::STANDARD;
        if let Ok(b) = std::fs::read(&file) {
            if b.len() > 44 && b.starts_with(b"RIFF") {
                return Ok(engine.encode(b));
            }
        }
        let b64 = self.speak(text, voice, speed).await?;
        // İstenen ses yüklenemediyse sunucu öbür sesle okur: o zaman saklanmaz.
        let has_voice = self.voices.lock().unwrap().as_ref().is_some_and(|v| v[voice] == true);
        if has_voice && text.chars().count() <= 80 {
            if let Ok(b) = engine.decode(&b64) {
                let _ = std::fs::create_dir_all(file.parent().unwrap()).and_then(|_| std::fs::write(&file, b));
            }
        }
        Ok(b64)
    }

    /// Metni sese çevirir; WAV baytlarını base64 döndürür. Ses sunucusu kapandıysa ya da yanıt vermiyorsa bir kez yeniden
    /// başlatılıp denenir.
    pub async fn speak(&self, text: &str, voice: &str, speed: f32) -> anyhow::Result<String> {
        let text = crate::util::truncate_end(text, 4000);
        let body = serde_json::json!({"text": text, "voice": voice, "speed": speed});
        for attempt in 0.. {
            let (port, key) = self.ensure(Server::Tts).await?;
            let sent = self
                .http
                .post(format!("http://127.0.0.1:{port}/tts"))
                .header("X-Feride-Key", &key)
                .timeout(speak_limit(&text))
                .json(&body)
                .send()
                .await;
            match sent {
                Ok(r) => {
                    let b = r.error_for_status()?.bytes().await?;
                    return Ok(base64::engine::general_purpose::STANDARD.encode(&b));
                }
                Err(e) if attempt == 0 => {
                    tracing::warn!("ses sunucusu yanıt vermedi, yeniden başlatılıyor: {e}");
                    self.drop_server(&self.tts, port);
                }
                Err(e) => return Err(e.into()),
            }
        }
        unreachable!()
    }

    pub fn shutdown(&self) {
        for slot in [&self.stt, &self.tts, &self.gpu] {
            if let Some(s) = slot.lock().unwrap().take() {
                s.kill.kill_tree();
            }
        }
    }
}

/// İşlemci motorunda bu kayıt için hangi model önce yüklenmeli.
fn cpu_server(purpose: Purpose, quality: &str) -> Server {
    Server::Stt { accurate: purpose == Purpose::Speech && quality != "fast" }
}

/// Bir metnin seslendirilmesi için beklenecek en uzun süre: kısa cümlede 20 sn; takılan sunucu sohbeti dondurmasın.
fn speak_limit(text: &str) -> Duration {
    Duration::from_millis(20_000 + 40 * text.chars().count() as u64)
}

/// 16 kHz mono 16-bit sessiz WAV (GPU ısıtması için).
fn silent_wav(ms: u32) -> Vec<u8> {
    let data_len = 16 * ms * 2;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend(b"RIFF");
    b.extend((36 + data_len).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes()); // PCM
    b.extend(1u16.to_le_bytes()); // mono
    b.extend(16000u32.to_le_bytes());
    b.extend(32000u32.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(data_len.to_le_bytes());
    b.resize(44 + data_len as usize, 0);
    b
}

/// Whisper'ın uydurduğu cümleleri ve [BLANK_AUDIO] gibi işaretleri siler.
pub fn clean_transcript(t: &str) -> String {
    let t = SOUND_TAG.replace_all(t, " ");
    let mut kept = String::new();
    let mut rest: &str = &t;
    while !rest.is_empty() {
        // Cümle, ardından boşluk gelen noktalamayla biter ("M.K." ve "amara.org" bölünmez).
        let end = rest
            .char_indices()
            .find(|(i, c)| {
                let after = &rest[i + c.len_utf8()..];
                matches!(c, '.' | '!' | '?' | '…') && after.chars().next().is_none_or(char::is_whitespace)
            })
            .map_or(rest.len(), |(i, c)| i + c.len_utf8());
        let (sentence, tail) = rest.split_at(end);
        let words = crate::browser::safety::fold(sentence);
        let words = words.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        if !INVENTED.is_match(&words) {
            kept.push_str(sentence);
        }
        rest = tail;
    }
    let t = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    t.trim_start_matches(|c: char| c == '.' || c == ',' || c == '?' || c == '!' || c.is_whitespace()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_genuine_speech_server_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let main = d.join(if cfg!(windows) { "whisper-server.exe" } else { "whisper-server" });
        assert!(genuine_server(d, "").is_none());
        std::fs::write(&main, b"ozgun").unwrap();
        let hash = crate::deps::sha256_file(&main).unwrap();
        assert_eq!(genuine_server(d, &hash), Some(main.clone()));
        // Yerine başka bir program konmuş, özgünü yanında duruyor: özgün dosya kullanılır.
        let orig = d.join("whisper-server-orig.exe");
        std::fs::rename(&main, &orig).unwrap();
        std::fs::write(&main, b"baska program").unwrap();
        assert_eq!(genuine_server(d, &hash), Some(orig.clone()));
        // Özgünü yoksa hiçbiri çalıştırılmaz.
        std::fs::remove_file(&orig).unwrap();
        assert!(genuine_server(d, &hash).is_none());
        // Özeti bilinmeyen sistemde beklenen dosya olduğu gibi kullanılır.
        assert_eq!(genuine_server(d, ""), Some(main));
    }

    #[test]
    fn a_failing_gpu_engine_is_retried_later() {
        let h = GpuHealth::default();
        assert!(h.usable());
        h.failed();
        assert!(!h.usable());
        h.set(GpuState::RetryAt(Instant::now()));
        assert!(h.usable());
        h.set(GpuState::Absent);
        assert!(!h.usable());
    }

    #[tokio::test]
    async fn a_dead_server_frees_its_slot() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::with_data_dir(dir.path().to_path_buf());
        let (prog, args): (&str, Vec<String>) =
            if cfg!(windows) { ("cmd.exe", vec!["/C".into(), "exit 3".into()]) } else { ("sh", vec!["-c".into(), "exit 3".into()]) };
        let slot = Slot::default();
        let health = Arc::new(GpuHealth::default());
        let (child, kill) = crate::proc::spawn(&mut crate::proc::command(&paths, prog, &args)).unwrap();
        *slot.lock().unwrap() = Some(Srv { port: 7, kill, key: String::new(), used: Instant::now() });
        watch_exit(child, Arc::clone(&slot), 7, "deneme", Some(Arc::clone(&health)));
        for _ in 0..100 {
            if slot.lock().unwrap().is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(slot.lock().unwrap().is_none(), "kapanan sunucu hâlâ hazır görünüyor");
        // Hemen kapandı: bir süre denenmez.
        assert!(!health.usable());
    }

    #[tokio::test]
    async fn early_checks_never_wait_for_the_cpu() {
        // Ekran kartı motoru kurulu değil: ara çeviriler işlemci motorunu başlatmadan atlanır.
        let dir = tempfile::tempdir().unwrap();
        let v = Voice::new(Paths::with_data_dir(dir.path().to_path_buf()));
        let wav = base64::engine::general_purpose::STANDARD.encode(silent_wav(300));
        let e = v.transcribe_with(&wav, "audio/wav", false, "auto", Purpose::Early, false, &|| {}).await.unwrap_err();
        assert!(e.to_string().contains("atlandı"), "{e}");
        // Bitmiş söz ise motoru ister (burada ses paketi kurulu değil).
        let e = v.transcribe_with(&wav, "audio/wav", false, "auto", Purpose::Speech, false, &|| {}).await.unwrap_err();
        assert!(e.to_string().contains("Ses paketi"), "{e}");
    }

    #[test]
    fn purposes_and_limits() {
        assert_eq!(Purpose::parse("wake"), Purpose::Wake);
        assert_eq!(Purpose::parse("check"), Purpose::Check);
        assert_eq!(Purpose::parse("early"), Purpose::Early);
        assert_eq!(Purpose::parse(""), Purpose::Speech);
        // İşlemci motoru uyandırma denetimi için küçük modelle, kullanıcının sözü için doğru modelle açılır.
        assert_eq!(cpu_server(Purpose::Speech, "auto"), Server::Stt { accurate: true });
        assert_eq!(cpu_server(Purpose::Speech, "fast"), Server::Stt { accurate: false });
        assert_eq!(cpu_server(Purpose::Wake, "auto"), Server::Stt { accurate: false });
        assert!(speak_limit("Merhaba.") < Duration::from_secs(21));
        assert!(speak_limit(&"a".repeat(4000)) >= Duration::from_secs(120));
    }

    #[test]
    fn busy_gpu_is_noticed() {
        assert!((wav_seconds(&silent_wav(1500)) - 1.5).abs() < 0.01);
        assert_eq!(wav_seconds(b"kisa"), 0.0);
        // Boşta: kısa kayıt ~0,5 sn, 20 sn'lik kayıt ~1,5 sn; sınırı aşmaz.
        assert!(gpu_limit(3.0) > Duration::from_secs_f64(0.6));
        assert!(gpu_limit(20.0) > Duration::from_secs_f64(1.5));
        // Ekran kartı model sunucusuyla meşgulken: 3 sn'lik kayıt 15 sn, 20 sn'lik kayıt 14 sn; sınırı aşar.
        assert!(gpu_limit(3.0) < Duration::from_secs(15));
        assert!(gpu_limit(20.0) < Duration::from_secs(14));
    }

    #[test]
    fn transcript_cleanup() {
        assert_eq!(clean_transcript(" [BLANK_AUDIO]"), "");
        assert_eq!(clean_transcript(" Merhaba, beni duyabiliyor musun?"), "Merhaba, beni duyabiliyor musun?");
        assert_eq!(clean_transcript("Altyazı M.K."), "");
        assert_eq!(clean_transcript("Çeviri ve Altyazı M.K."), "");
        assert_eq!(clean_transcript("Altya."), "");
        assert_eq!(clean_transcript("Altyapı hazır."), "Altyapı hazır.");
        assert_eq!(clean_transcript("Tamam. (müzik)"), "Tamam.");
        // Gürültüde uydurulan cümleler (büyük "İ" ile başlar); gerçek sözün ardına eklenmişse yalnızca o atılır.
        for t in [
            "İzlediğiniz için teşekkür ederim.",
            " İzlediğiniz için teşekkürler.",
            "İzlediğiniz için teşekkür ederim. İzlediğiniz için teşekkür ederim.",
            "Dinlediğiniz için teşekkür ederiz",
            "Kanalıma abone olmayı unutmayın.",
            "Videoyu beğenmeyi ve kanalıma abone olmayı lütfen unutmayın!",
            "Bir sonraki videoda görüşmek üzere.",
            "Altyazılar Amara.org topluluğu tarafından hazırlandı.",
            "Müzik",
        ] {
            assert_eq!(clean_transcript(t), "", "{t}");
        }
        assert_eq!(clean_transcript("Yarın hava nasıl olacak? İzlediğiniz için teşekkür ederim."), "Yarın hava nasıl olacak?");
        // Aynı sözcüklerin geçtiği gerçek cümlelere dokunulmaz.
        for t in [
            "Bu videoya altyazı ekle.",
            "Şu metnin çevirisini yap, sonuna izlediğiniz için teşekkür ederim yaz.",
            "Müzik aç.",
            "Teşekkür ederim.",
            "Saat 9.30'da toplantım var. Bana hatırlat",
            "Abone olduğum siteleri listele.",
        ] {
            assert_eq!(clean_transcript(t), t);
        }
    }
}
