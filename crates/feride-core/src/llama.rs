//! llama-server yaşam döngüsü.
//!
//! * Aynı anda tek model; başlatma/durdurma sıralı (çift başlatma olmaz).
//! * Önce bellek ölçülür ve plan yapılır; sığmayan yapılandırma başlatılmaz.
//! * Süreç İş Nesnesi'ne bağlıdır: FerIDE kapanınca model de kapanır, GPU belleği boşalır.
//! * Çökme nedeni günlükten Türkçe açıklanır.

use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::watch;

use crate::config::{ComputeMode, Settings};
use crate::events::EventBus;
use crate::gguf::{self, GgufInfo};
use crate::hardware::{self, HardwareInfo};
use crate::kv::{self, Keeper};
use crate::llm::LlmClient;
use crate::paths::Paths;
use crate::planner::{self, LaunchPlan, PlanInput};
use crate::proc::{self, KillHandle};

#[derive(Clone, Debug, Serialize)]
pub struct LocalModel {
    pub path: PathBuf,
    pub name: String,
    pub size_bytes: u64,
    pub parts: usize,
    pub mmproj: Option<PathBuf>,
    pub quant: String,
    pub folder: PathBuf,
}

#[derive(Clone, Debug, Serialize, Default, PartialEq)]
pub struct ModelStatus {
    /// idle | starting | ready | failed | stopping
    pub state: String,
    pub model_path: Option<PathBuf>,
    pub model_name: Option<String>,
    pub port: Option<u16>,
    pub base_url: Option<String>,
    pub ctx: Option<i64>,
    pub placement: Option<String>,
    pub summary: Option<String>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    pub vision: bool,
    pub started_at: Option<String>,
    pub load_seconds: Option<f64>,
    pub mmproj: Option<PathBuf>,
    /// Bağlam "Otomatik" seçildi: FerIDE gerektikçe büyütüp küçültebilir.
    pub auto_ctx: bool,
    /// Otomatik bağlamın başlangıç (taban) boyu; `ctx` bundan büyükse bağlam bir görev için büyütülmüştür.
    pub base_ctx: Option<i64>,
    /// Sohbet şablonunun düşünme yetenekleri (düşünce seviyesi ve bütçesi nasıl gönderilir).
    pub caps: crate::llm::ThinkingCaps,
    /// Etkin hızlandırma (ör. "MTP"); yoksa boş.
    pub speculative: Option<String>,
}

static QUANT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b((?:UD-)?(?:I?Q\d(?:_[A-Z0-9]+)*|F16|BF16|F32|MXFP4))\b").unwrap());
static PARAM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(\d+(?:\.\d+)?)b\b").unwrap());

/// Model klasörlerindeki GGUF dosyalarını listeler (bölünmüş modeller tek kayıt; mmproj hariç).
pub fn scan_models(dirs: &[PathBuf]) -> Vec<LocalModel> {
    let mut out: Vec<LocalModel> = vec![];
    let mut seen = BTreeSet::new();
    for dir in dirs {
        let walker = ignore::WalkBuilder::new(dir).max_depth(Some(3)).standard_filters(false).build();
        for e in walker.flatten() {
            let p = e.path();
            let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_string()) else { continue };
            if !name.to_lowercase().ends_with(".gguf") || name.to_lowercase().contains("mmproj") {
                continue;
            }
            if p.components().any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case("mmproj")) {
                continue;
            }
            if gguf::is_split_secondary(p) || name.ends_with(".part") {
                continue;
            }
            let key = p.to_string_lossy().to_lowercase();
            if !seen.insert(key) {
                continue;
            }
            let parts = gguf::split_parts(p);
            let size = parts.iter().filter_map(|x| std::fs::metadata(x).ok()).map(|m| m.len()).sum();
            let base = gguf::base_name(p);
            let quant = QUANT_RE.captures(&base).map(|c| c[1].to_uppercase()).unwrap_or_default();
            out.push(LocalModel {
                path: p.to_path_buf(),
                name: base,
                size_bytes: size,
                parts: parts.len(),
                mmproj: None,
                quant,
                folder: dir.clone(),
            });
        }
    }
    let mmproj_dirs: Vec<PathBuf> = dirs.to_vec();
    for m in &mut out {
        m.mmproj = find_mmproj(&m.path, &mmproj_dirs);
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Modele uygun görsel adaptörünü (mmproj) bulur: en uzun ortak ad + aynı parametre boyutu.
pub fn find_mmproj(model: &Path, dirs: &[PathBuf]) -> Option<PathBuf> {
    let model_base = gguf::base_name(model);
    let mnorm = norm(&model_base);
    let mparam = PARAM_RE.captures(&model_base).map(|c| c[1].to_string());
    let mut cands: Vec<PathBuf> = vec![];
    for d in dirs {
        for sub in [d.join("mmproj"), d.clone(), model.parent().map(|p| p.to_path_buf()).unwrap_or_default()] {
            if let Ok(rd) = std::fs::read_dir(&sub) {
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    if n.contains("mmproj") && n.ends_with(".gguf") {
                        cands.push(e.path());
                    }
                }
            }
        }
    }
    cands.sort();
    cands.dedup();
    let mut best: Option<(usize, PathBuf)> = None;
    for c in cands {
        let fname = c.file_name().unwrap().to_string_lossy().to_string();
        // FerIDE adlandırması: "<model>__mmproj-….gguf" → ön ek modelle eşleşmeli.
        let prefix = fname.split("__").next().unwrap_or(&fname);
        let prefix = prefix.split("mmproj").next().unwrap_or(prefix);
        let pnorm = norm(prefix);
        if pnorm.is_empty() {
            continue;
        }
        if let (Some(mp), Some(cp)) = (&mparam, PARAM_RE.captures(prefix).map(|c| c[1].to_string())) {
            if mp != &cp {
                continue;
            }
        }
        let common = mnorm.chars().zip(pnorm.chars()).take_while(|(a, b)| a == b).count();
        let score = if mnorm.starts_with(&pnorm) || pnorm.starts_with(&mnorm) { common + 100 } else { common };
        if common >= 6 && best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, c));
        }
    }
    best.map(|b| b.1)
}

/// Hızlandırma (MTP) kullanılsın mı: ayar kapalı değil, model kendi çok-token-tahmini katmanını taşıyor (ör. Qwen 3.5 ve
/// sonrası; ek indirme gerekmez) ve kurulu llama-server bunu biliyor. Ölçülen (Radeon 8060S, Qwen 3.8 27B): üretim
/// 1,5–2 kat hızlı, istem işleme aynı, ~2,5 GB ek bellek.
pub fn use_mtp(settings: &Settings, info: Option<&GgufInfo>, flags: &BTreeSet<String>) -> bool {
    settings.model.speculative != "off" && info.is_some_and(|i| i.nextn_layers > 0) && flags.contains("spec-mtp")
}

/// Başarısız başlatmanın nedenini günlükten Türkçe açıklar.
pub fn explain_failure(log: &str, exit_code: Option<i32>) -> String {
    // Komut satırından sonraki llama-server çıktısı (ilk satır FerIDE'nin yazdığı komuttur).
    let output: String = log.lines().skip(1).collect::<Vec<_>>().join("\n");
    if crate::winsec::likely_blocked(exit_code, &output) {
        return crate::winsec::SAC_HELP.into();
    }
    let l = log.to_lowercase();
    if let Some(code) = exit_code {
        match code as u32 {
            0xC000_0135 => {
                return "llama-server başlatılamadı: gerekli bir DLL bulunamadı. Microsoft Visual C++ çalışma zamanı \
                        eksik olabilir. Ayarlar > Kurulum'dan \"Eksikleri kur\" deyin."
                    .into()
            }
            0xC000_001D => {
                return "İşlemci bu llama.cpp derlemesindeki komut setini desteklemiyor. Kurulum'dan \"CPU\" derlemesini \
                        seçip llama.cpp'yi yeniden kurun."
                    .into()
            }
            0xC000_0409 | 0xC000_0005
                if !l.contains("out of memory") => {
                    return "llama-server beklenmedik şekilde çöktü (bellek erişim hatası). Ekran kartı sürücüsünü \
                            güncelleyin veya \"Yalnızca CPU\" modunu deneyin."
                        .into();
                }
            _ => {}
        }
    }
    if l.contains("out of memory") || l.contains("erroroutofdevicememory") || l.contains("failed to allocate") || l.contains("unable to allocate") {
        return "Bellek yetersiz: model ve bağlam GPU/RAM'e sığmadı. Bağlamı küçültün, \"CPU offload\" modunu seçin ya da \
                daha düşük kuantize bir model kullanın."
            .into();
    }
    if l.contains("unknown model architecture") || l.contains("unknown architecture") {
        return "Bu model mimarisi kurulu llama.cpp sürümünde desteklenmiyor. Model dosyası büyük olasılıkla sağlam: silmeyin, \
                Ayarlar > Kurulum'dan llama.cpp'yi güncelleyip yeniden başlatın."
            .into();
    }
    // Model, kurulu llama.cpp'den yeni bir sözcük ayırıcı kullanıyor (ör. Qwen4: "unknown pre-tokenizer type: 'qwen4'").
    // Bunu "dosya bozuk" diye açıklamak kullanıcıya sağlam bir modeli sildirir.
    if l.contains("unknown pre-tokenizer") || l.contains("unknown tokenizer") || l.contains("error loading model vocabulary") {
        let kind = Regex::new(r"pre-tokenizer type: '([^']+)'")
            .ok()
            .and_then(|re| re.captures(log).map(|c| format!(" («{}»)", &c[1])))
            .unwrap_or_default();
        return format!(
            "Bu model, kurulu llama.cpp sürümünün tanımadığı yeni bir sözcük ayırıcı kullanıyor{kind}. Model dosyası sağlam: \
             silmeyin. Ayarlar > Kurulum'dan llama.cpp'yi güncelleyip modeli yeniden başlatın."
        );
    }
    if l.contains("address already in use") || l.contains("couldn't bind") || l.contains("failed to bind") {
        return "Port kullanımda: başka bir program aynı portu tutuyor.".into();
    }
    if l.contains("error loading model") || l.contains("failed to load model") || l.contains("invalid magic") {
        return "Model dosyası açılamadı: dosya eksik inmiş, bozuk ya da desteklenmeyen bir biçimde olabilir.".into();
    }
    if l.contains("vk::") || l.contains("vulkan") && l.contains("error") {
        return "Vulkan hatası: ekran kartı sürücüsünü güncelleyin veya \"Yalnızca CPU\" modunu deneyin.".into();
    }
    let tail: Vec<&str> = log.lines().rev().filter(|x| !x.trim().is_empty()).take(4).collect();
    format!(
        "Model sunucusu başlatılamadı{}. Son satırlar:\n{}",
        exit_code.map(|c| format!(" (çıkış kodu {c})")).unwrap_or_default(),
        tail.into_iter().rev().collect::<Vec<_>>().join("\n")
    )
}

struct Inner {
    kill: Option<KillHandle>,
    generation: u64,
}

/// Çalışan sunucuya bağlantı. Anahtar her başlatmada yenidir ve yalnızca bellekte durur: sunucu yerel ağa kapalı olsa da
/// bu bilgisayardaki her program (ve tarayıcıdaki her sayfa) ona ulaşabilir; anahtarsız istek reddedilir.
struct Conn {
    port: u16,
    key: Option<String>,
    /// Okunan sohbetleri saklayan bekçi (yalnızca ana modelde).
    keeper: Option<Arc<Keeper>>,
    rt: tokio::runtime::Handle,
}

pub struct LlamaManager {
    paths: Paths,
    events: EventBus,
    /// Olay adlarının öneki: ana model "model" (model.status, model.log), uzman model "expert".
    topic: &'static str,
    inner: Mutex<Inner>,
    conn: Mutex<Option<Conn>>,
    status_tx: watch::Sender<ModelStatus>,
    op: tokio::sync::Mutex<()>,
    log: Mutex<VecDeque<String>>,
    hw_cache: Mutex<Option<(Instant, HardwareInfo)>>,
    flags_cache: Mutex<HashMap<String, BTreeSet<String>>>,
    http: reqwest::Client,
}

#[derive(Clone)]
pub struct StartRequest {
    pub model: PathBuf,
    pub mode: ComputeMode,
    /// 0 = Otomatik (planlayıcı belleğe göre seçer).
    pub ctx: u32,
    /// Otomatik bağlam bir görev için büyütülüyor/geri alınıyor: `ctx` bu boyda açılır ama bağlam yine "Otomatik"
    /// sayılır; değer tabandır (görev bitince dönülecek boy).
    pub auto_base: Option<i64>,
}

impl LlamaManager {
    pub fn new(paths: Paths, events: EventBus) -> Self {
        Self::named(paths, events, "model")
    }

    /// İkinci bir model sunucusu (uzman): olayları `{topic}.status` / `{topic}.log` adıyla yayınlar.
    pub fn named(paths: Paths, events: EventBus, topic: &'static str) -> Self {
        let (status_tx, _) = watch::channel(ModelStatus { state: "idle".into(), ..Default::default() });
        Self {
            paths,
            events,
            topic,
            inner: Mutex::new(Inner { kill: None, generation: 0 }),
            conn: Mutex::new(None),
            status_tx,
            op: tokio::sync::Mutex::new(()),
            log: Mutex::new(VecDeque::with_capacity(500)),
            hw_cache: Mutex::new(None),
            flags_cache: Mutex::new(HashMap::new()),
            http: reqwest::Client::builder().timeout(Duration::from_secs(5)).build().unwrap(),
        }
    }

    pub fn status(&self) -> ModelStatus {
        self.status_tx.borrow().clone()
    }

    /// `st` durumundaki sunucunun istemcisi: adres, erişim anahtarı ve (ana modelde) okunan sohbetleri saklayan bekçi.
    pub fn client(&self, st: &ModelStatus) -> Option<LlmClient> {
        let conn = self.conn.lock().unwrap();
        let c = conn.as_ref().filter(|c| Some(c.port) == st.port);
        let client = LlmClient::new(st.base_url.as_deref()?, st.model_name.as_deref().unwrap_or("local"), c.and_then(|c| c.key.clone()));
        Some(client.with_caps(st.caps.clone()).with_keeper(c.and_then(|c| c.keeper.clone())))
    }

    pub fn keeper(&self) -> Option<Arc<Keeper>> {
        self.conn.lock().unwrap().as_ref()?.keeper.clone()
    }

    /// Çalışan llama-server'ın süreç numarası (ajanın onu kapatmasını önlemek için).
    pub fn server_pid(&self) -> Option<u32> {
        self.inner.lock().unwrap().kill.as_ref().and_then(|k| k.pid)
    }

    pub fn subscribe(&self) -> watch::Receiver<ModelStatus> {
        self.status_tx.subscribe()
    }

    pub fn logs(&self) -> Vec<String> {
        self.log.lock().unwrap().iter().cloned().collect()
    }

    fn set_status(&self, s: ModelStatus) {
        self.events.emit_ser(&format!("{}.status", self.topic), &s);
        self.status_tx.send_replace(s);
    }

    fn push_log(&self, line: String) {
        {
            let mut l = self.log.lock().unwrap();
            if l.len() >= 500 {
                l.pop_front();
            }
            l.push_back(line.clone());
        }
        self.events.emit(&format!("{}.log", self.topic), serde_json::json!({ "line": line }));
    }

    pub fn model_dirs(&self, settings: &Settings) -> Vec<PathBuf> {
        let mut d = vec![self.paths.models()];
        d.extend(settings.model.extra_dirs.iter().filter(|p| p.is_dir()).cloned());
        d
    }

    /// Donanım bilgisi (20 sn önbellekli; model yüklüyken GPU boşluğu değişir).
    pub async fn hardware(&self, server: Option<&Path>, fresh: bool) -> HardwareInfo {
        if !fresh {
            if let Some((t, h)) = self.hw_cache.lock().unwrap().as_ref() {
                if t.elapsed() < Duration::from_secs(20) {
                    return h.clone();
                }
            }
        }
        let h = hardware::probe(&self.paths, server).await;
        *self.hw_cache.lock().unwrap() = Some((Instant::now(), h.clone()));
        h
    }

    pub async fn flags(&self, server: &Path) -> BTreeSet<String> {
        let key = format!(
            "{}:{:?}",
            server.display(),
            std::fs::metadata(server).and_then(|m| m.modified()).ok()
        );
        if let Some(f) = self.flags_cache.lock().unwrap().get(&key) {
            return f.clone();
        }
        let f = hardware::llama_flags(&self.paths, server).await;
        if !f.is_empty() {
            self.flags_cache.lock().unwrap().insert(key, f.clone());
        }
        f
    }

    /// Başlatmadan önce planı gösterir (Model Merkezi'ndeki "Plan" düğmesi).
    pub async fn preview_plan(&self, settings: &Settings, req: &StartRequest) -> anyhow::Result<(LaunchPlan, Option<GgufInfo>, HardwareInfo)> {
        let server = crate::deps::find_llama_server(&self.paths, settings)
            .ok_or_else(|| anyhow::anyhow!("llama.cpp kurulu değil. Kurulum sihirbazından kurun."))?;
        let model = req.model.clone();
        let t0 = Instant::now();
        let info = tokio::task::spawn_blocking(move || gguf::read(&model)).await?;
        let t_gguf = t0.elapsed();
        let mut hw = self.hardware(Some(&server), true).await;
        // Model yüklüyken bakılan plan: başlatma önce çalışan modeli kapatır, onun RAM'i ve taahhüdü boşalmış sayılır.
        // (`start` çağrısında model zaten kapatılmış olduğundan burası yalnızca önizlemede devreye girer.)
        let running_pid = self.inner.lock().unwrap().kill.as_ref().and_then(|k| k.pid);
        if let Some(pid) = running_pid {
            if let Some((rss, commit)) = tokio::task::spawn_blocking(move || hardware::process_memory(pid)).await.ok().flatten() {
                hw.add_back_running(rss, commit);
            }
        }
        let t_hw = t0.elapsed();
        let flags = self.flags(&server).await;
        tracing::debug!(
            "plan süreleri: gguf {:.2} sn, donanım {:.2} sn, bayraklar {:.2} sn ({} bayrak)",
            t_gguf.as_secs_f64(),
            (t_hw - t_gguf).as_secs_f64(),
            (t0.elapsed() - t_hw).as_secs_f64(),
            flags.len()
        );
        let size = gguf::split_parts(&req.model).iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum::<u64>();
        let mmproj_bytes = find_mmproj(&req.model, &self.model_dirs(settings))
            .and_then(|m| std::fs::metadata(m).ok())
            .map(|m| m.len() as i64)
            .unwrap_or(0);
        let mtp = use_mtp(settings, info.as_ref(), &flags);
        let plan = planner::plan(PlanInput {
            model_bytes: size as i64,
            info: info.as_ref(),
            hw: &hw,
            mode: req.mode,
            requested_ctx: req.ctx as i64,
            mmproj_bytes,
            flags: &flags,
            mtp,
        });
        Ok((plan, info, hw))
    }

    pub async fn start(self: &Arc<Self>, settings: &Settings, req: StartRequest) -> anyhow::Result<ModelStatus> {
        self.start_inner(settings, req, false).await
    }

    /// Aynı model çalışıyor olsa bile kapatıp istenen ayarla yeniden başlatır (Otomatik bağlamı büyütme/küçültme).
    pub async fn restart(self: &Arc<Self>, settings: &Settings, req: StartRequest) -> anyhow::Result<ModelStatus> {
        self.start_inner(settings, req, true).await
    }

    async fn start_inner(self: &Arc<Self>, settings: &Settings, req: StartRequest, force: bool) -> anyhow::Result<ModelStatus> {
        // Test kancası: Otomatik bağlamın tabanını küçültür (bağlamın büyüyüp küçülmesini gerçek modelle hızlı denemek için).
        let req = match std::env::var("FERIDE_TEST_AUTO_CTX").ok().and_then(|v| v.parse::<u32>().ok()) {
            Some(v) if req.ctx == 0 => StartRequest { ctx: v, auto_base: Some(v as i64), ..req },
            _ => req,
        };
        let _op = self.op.lock().await;
        let cur = self.status();
        if !force && cur.model_path.as_deref() == Some(req.model.as_path()) && (cur.state == "ready" || cur.state == "starting") {
            return Ok(cur);
        }
        self.stop_locked().await;
        let auto_ctx = req.ctx == 0 || req.auto_base.is_some();

        if !req.model.is_file() {
            let s = ModelStatus {
                state: "failed".into(),
                error: Some(format!("Model dosyası bulunamadı: {}", req.model.display())),
                ..Default::default()
            };
            self.set_status(s.clone());
            anyhow::bail!(s.error.unwrap());
        }
        let name = gguf::base_name(&req.model);
        self.set_status(ModelStatus {
            state: "starting".into(),
            model_path: Some(req.model.clone()),
            model_name: Some(name.clone()),
            summary: Some("Bellek ölçülüyor ve plan yapılıyor…".into()),
            ..Default::default()
        });

        let server = match crate::deps::find_llama_server(&self.paths, settings) {
            Some(s) => s,
            None => {
                let msg = "llama.cpp (llama-server) kurulu değil. Ayarlar > Kurulum'dan kurun.".to_string();
                self.fail(&req.model, &name, &msg, vec![]);
                anyhow::bail!(msg);
            }
        };
        // Windows Akıllı Uygulama Denetimi llama.cpp'yi bu oturumda zaten engelledi: yeniden deneyip yeni bir
        // hata penceresi açtırma, nedenini söyle.
        if crate::winsec::engine_blocked() {
            let msg = crate::winsec::SAC_HELP.to_string();
            self.fail(&req.model, &name, &msg, vec![]);
            anyhow::bail!(msg);
        }
        let (plan, info, _hw) = match self.preview_plan(settings, &req).await {
            Ok(x) => x,
            Err(e) => {
                self.fail(&req.model, &name, &e.to_string(), vec![]);
                return Err(e);
            }
        };
        if let Some(b) = &plan.blocker {
            self.fail(&req.model, &name, b, plan.warnings.clone());
            anyhow::bail!(b.clone());
        }
        let flags = self.flags(&server).await;
        let has = |f: &str| flags.is_empty() || flags.contains(f);
        let mmproj = find_mmproj(&req.model, &self.model_dirs(settings));
        // Hızlandırma: model kendi MTP katmanını taşıyorsa (ek dosya yok). Bu sürümde/modelde sunucu onunla açılamazsa
        // hızlandırmasız yeniden denenir.
        let mut mtp = use_mtp(settings, info.as_ref(), &flags) && plan.placement != "cpu";
        let key = has("--api-key").then(|| format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple()));
        // Okunan sohbetlerin saklanması (bkz. `kv`); sunucu bu seçenekle açılamazsa onsuz yeniden denenir.
        let mut keep = self.topic == "model" && flags.contains("--slot-save-path");
        let (mut child, kill, generation, port, base_url, started, ready, deadline, kv_dir) = 'attempt: loop {
        let port = free_port().ok_or_else(|| anyhow::anyhow!("boş port bulunamadı"))?;

        let mut args: Vec<String> = vec!["-m".into(), req.model.to_string_lossy().into()];
        args.extend(plan.args.clone());
        args.extend(["-np".into(), "1".into(), "--host".into(), "127.0.0.1".into(), "--port".into(), port.to_string()]);
        if has("--flash-attn") {
            args.extend(["-fa".into(), "on".into()]);
        }
        args.extend(["-ctk".into(), "q8_0".into(), "-ctv".into(), "q8_0".into()]);
        // Toplu işlem boyutunu plan seçer: büyük GPU'da 2048 (hızlı istem işleme), küçük GPU'da belleğe sığan değer.
        let ub = plan.ubatch.clamp(64, 2048);
        args.extend(["-b".into(), "2048".into(), "-ub".into(), ub.to_string()]);
        if has("--cache-reuse") {
            args.extend(["--cache-reuse".into(), "256".into()]);
        }
        if has("--jinja") {
            args.push("--jinja".into());
        }
        if has("--no-webui") {
            args.push("--no-webui".into());
        }
        if has("--alias") {
            args.extend(["--alias".into(), name.clone()]);
        }
        if let Some(m) = &mmproj {
            args.extend(["--mmproj".into(), m.to_string_lossy().into()]);
            // Küçük GPU'da görsel kodlayıcı işlemcide çalışır; GPU belleği modele kalır.
            if !plan.mmproj_offload && has("--no-mmproj-offload") {
                args.push("--no-mmproj-offload".into());
            }
        }

        if mtp {
            args.extend(["--spec-type".into(), "draft-mtp".into()]);
        }
        if flags.contains("--cors-origins") {
            args.extend(["--cors-origins".into(), "localhost".into()]);
        }
        let kv_dir = keep
            .then(|| kv_dir(&self.paths, &name, &req.model, &server, mmproj.as_deref(), mtp))
            .filter(|d| std::fs::create_dir_all(d).is_ok());
        if let Some(d) = &kv_dir {
            args.extend(["--slot-save-path".into(), format!("{}{}", d.display(), std::path::MAIN_SEPARATOR)]);
        }

        self.log.lock().unwrap().clear();
        self.push_log(format!("$ {} {}", server.display(), args.join(" ")));
        let mut cmd = proc::command(&self.paths, &server.to_string_lossy(), &args);
        if let Some(dir) = server.parent() {
            cmd.current_dir(dir);
        }
        // Komut satırı günlükte ve görev yöneticisinde görünür; anahtar ortam değişkeniyle verilir.
        if let Some(k) = &key {
            cmd.env("LLAMA_API_KEY", k);
        }
        cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let (mut child, kill) = match proc::spawn(&mut cmd) {
            Ok(x) => x,
            Err(e) => {
                let msg = format!("llama-server çalıştırılamadı: {e}");
                self.fail(&req.model, &name, &msg, vec![]);
                anyhow::bail!(msg);
            }
        };
        let generation = {
            let mut g = self.inner.lock().unwrap();
            g.generation += 1;
            g.kill = Some(kill.clone());
            g.generation
        };
        // Günlükleri oku.
        if let Some(out) = child.stdout.take() {
            let me = Arc::clone(self);
            tokio::spawn(async move {
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    me.push_log(line);
                }
            });
        }
        if let Some(err) = child.stderr.take() {
            let me = Arc::clone(self);
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    me.push_log(line);
                }
            });
        }
        let started = Instant::now();
        let base_url = format!("http://127.0.0.1:{port}");
        self.set_status(ModelStatus {
            state: "starting".into(),
            model_path: Some(req.model.clone()),
            model_name: Some(name.clone()),
            port: Some(port),
            base_url: Some(format!("{base_url}/v1")),
            ctx: Some(plan.ctx),
            placement: Some(plan.placement.clone()),
            summary: Some(plan.summary.clone()),
            warnings: plan.warnings.clone(),
            mmproj: mmproj.clone(),
            auto_ctx,
            base_ctx: if auto_ctx { req.auto_base.or(Some(plan.ctx)) } else { None },
            ..Default::default()
        });

        // Sağlık denetimi: büyük modeller için daha uzun bekle (60 sn + GB başına 10 sn).
        let size_gb = gguf::split_parts(&req.model).iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum::<u64>() >> 30;
        let deadline = Duration::from_secs(90 + size_gb * 10);
        let ready = loop {
            if let Ok(Some(status)) = child.try_wait() {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let logs = self.logs().join("\n");
                let output = logs.lines().skip(1).collect::<Vec<_>>().join("\n").to_lowercase();
                // MTP açıkken sunucu kapandıysa (çökme iletisi her zaman "mtp" demez; bellek de yetmemiş olabilir)
                // hızlandırmasız bir kez daha dene. Dosya ya da mimari sorunu MTP'siz de açılmaz: hemen bildir.
                let unrelated = ["unknown model architecture", "unknown pre-tokenizer", "unknown tokenizer", "error loading model vocabulary", "failed to open", "no such file", "invalid magic"]
                    .iter()
                    .any(|k| output.contains(k));
                if kv_dir.is_some() && output.contains("slot-save-path") {
                    tracing::warn!("sunucu sohbet durumu klasörüyle açılamadı; onsuz yeniden deneniyor");
                    self.inner.lock().unwrap().kill = None;
                    keep = false;
                    continue 'attempt;
                }
                if mtp && !unrelated {
                    tracing::warn!("MTP hızlandırmasıyla açılamadı; hızlandırmasız yeniden deneniyor");
                    self.inner.lock().unwrap().kill = None;
                    mtp = false;
                    continue 'attempt;
                }
                crate::winsec::note_engine_result(status.code(), &logs.lines().skip(1).collect::<Vec<_>>().join("\n"));
                let msg = explain_failure(&logs, status.code());
                self.fail(&req.model, &name, &msg, plan.warnings.clone());
                self.inner.lock().unwrap().kill = None;
                anyhow::bail!(msg);
            }
            if self.inner.lock().unwrap().generation != generation {
                anyhow::bail!("Başlatma iptal edildi.");
            }
            if let Ok(r) = self.http.get(format!("{base_url}/health")).send().await {
                if r.status().is_success() {
                    break true;
                }
            }
            if started.elapsed() > deadline {
                break false;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        };
        break (child, kill, generation, port, base_url, started, ready, deadline, kv_dir);
        };
        if !ready {
            kill.kill_tree();
            let msg = format!(
                "Model {} saniyede yüklenemedi; başlatma iptal edildi.\n{}",
                deadline.as_secs(),
                explain_failure(&self.logs().join("\n"), None)
            );
            self.fail(&req.model, &name, &msg, plan.warnings.clone());
            anyhow::bail!(msg);
        }

        // Gerçek bağlam ve görsel desteği.
        let (mut ctx, mut vision) = (plan.ctx, mmproj.is_some());
        let mut props = self.http.get(format!("{base_url}/props"));
        if let Some(k) = &key {
            props = props.bearer_auth(k);
        }
        if let Ok(r) = props.send().await {
            if let Ok(j) = r.json::<serde_json::Value>().await {
                if let Some(n) = j["default_generation_settings"]["n_ctx"].as_i64().or(j["n_ctx"].as_i64()) {
                    ctx = n;
                }
                if let Some(v) = j["modalities"]["vision"].as_bool() {
                    vision = v;
                }
            }
        }
        let keeper = (self.topic == "model").then(|| {
            let (size, ubatch) = (info.clone(), plan.ubatch.clamp(64, 2048) as u64);
            // Tam dikkatli model okuduğunun her noktasına dönebilir; öbürleri yalnızca kontrol noktalarına.
            let points = plan.args.windows(2).find(|w| w[0] == "--ctx-checkpoints").and_then(|w| w[1].parse().ok()).unwrap_or(32usize);
            let rewind = match info.as_ref().is_some_and(|i| i.checkpoint_bytes() == 0) {
                true => kv::Rewind::Anywhere,
                false => kv::Rewind::Points(points),
            };
            let size = move |n: u64| size.as_ref().map_or(n * 100_000, |i| i.kv_bytes(n, ubatch) + points as u64 * i.checkpoint_bytes());
            Keeper::open(kv::root(&self.paths), kv_dir, &base_url, key.clone(), ctx.max(0) as u64, rewind, Box::new(size))
        });
        *self.conn.lock().unwrap() = Some(Conn { port, key, keeper, rt: tokio::runtime::Handle::current() });
        let st = ModelStatus {
            state: "ready".into(),
            model_path: Some(req.model.clone()),
            model_name: Some(name.clone()),
            port: Some(port),
            base_url: Some(format!("{base_url}/v1")),
            ctx: Some(ctx),
            placement: Some(plan.placement.clone()),
            summary: Some(plan.summary.clone()),
            warnings: plan.warnings.clone(),
            vision,
            started_at: Some(crate::util::now_iso()),
            load_seconds: Some(started.elapsed().as_secs_f64()),
            mmproj: mmproj.clone(),
            error: None,
            auto_ctx,
            base_ctx: if auto_ctx { req.auto_base.or(Some(ctx)) } else { None },
            caps: info
                .as_ref()
                .map(|i| crate::llm::ThinkingCaps { efforts: i.reasoning_efforts.clone(), budget: i.thinking_tags, preserve: i.preserve_thinking })
                .unwrap_or_default(),
            speculative: mtp.then(|| "MTP".to_string()),
        };
        self.set_status(st.clone());
        self.hw_cache.lock().unwrap().take();

        // Beklenmedik kapanmayı izle.
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let status = child.wait().await.ok();
            me.on_exit(generation, status.and_then(|s| s.code()));
        });
        Ok(st)
    }

    fn fail(&self, model: &Path, name: &str, msg: &str, warnings: Vec<String>) {
        tracing::warn!("model başlatılamadı: {msg}");
        self.set_status(ModelStatus {
            state: "failed".into(),
            model_path: Some(model.to_path_buf()),
            model_name: Some(name.to_string()),
            error: Some(msg.to_string()),
            warnings,
            ..Default::default()
        });
    }

    pub async fn stop(&self) {
        let _op = self.op.lock().await;
        self.stop_locked().await;
    }

    async fn stop_locked(&self) {
        let kill = {
            let mut g = self.inner.lock().unwrap();
            g.generation += 1;
            g.kill.take()
        };
        let keeper = self.conn.lock().unwrap().take().and_then(|c| c.keeper);
        if let Some(k) = kill {
            let mut s = self.status();
            s.state = "stopping".into();
            self.set_status(s);
            if let Some(keeper) = keeper {
                keeper.close().await;
            }
            k.kill_tree();
            // Portun ve belleğin boşalması için kısa bekleme.
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
        let cur = self.status();
        if cur.state != "idle" {
            self.set_status(ModelStatus { state: "idle".into(), ..Default::default() });
        }
        self.hw_cache.lock().unwrap().take();
    }

    fn on_exit(&self, generation: u64, code: Option<i32>) {
        {
            let mut g = self.inner.lock().unwrap();
            if g.generation != generation {
                return; // bilerek durduruldu
            }
            g.kill = None;
        }
        if let Some(k) = self.conn.lock().unwrap().take().and_then(|c| c.keeper) {
            k.crashed();
        }
        let s = self.status();
        let logs = self.logs();
        let msg = format!("Model sunucusu beklenmedik şekilde kapandı. {}", explain_failure(&logs.join("\n"), code));
        // Yeniden başlatmada günlük sıfırlanır; nedeni kalıcı günlüğe de yaz.
        tracing::warn!(
            "llama-server kapandı (kod {code:?}): {}\n{}",
            s.model_name.as_deref().unwrap_or("?"),
            logs.iter().rev().take(25).rev().cloned().collect::<Vec<_>>().join("\n")
        );
        self.set_status(ModelStatus {
            state: "failed".into(),
            error: Some(msg),
            model_path: s.model_path,
            model_name: s.model_name,
            ..Default::default()
        });
    }

    /// Uygulama kapanırken: okunan sohbeti sakla (çoğu zaman zaten saklıdır) ve öldür. Tokio iş parçacığı dışından ya da
    /// `block_on` içinden çağrılabilir.
    pub fn shutdown(&self) {
        let kill = self.inner.lock().unwrap().kill.take();
        let conn = self.conn.lock().unwrap().take();
        if let Some((keeper, rt)) = conn.and_then(|c| c.keeper.map(|k| (k, c.rt))) {
            let (tx, rx) = std::sync::mpsc::channel();
            rt.spawn(async move {
                keeper.close().await;
                let _ = tx.send(());
            });
            let _ = rx.recv_timeout(Duration::from_secs(23));
        }
        if let Some(k) = kill {
            k.kill_tree();
        }
    }
}

/// Bu model ve sunucuyla geçerli durumların klasörü: model dosyası, llama.cpp derlemesi, görsel adaptör ya da hızlandırma
/// değişince eski durumlar kullanılmaz.
fn kv_dir(paths: &Paths, name: &str, model: &Path, server: &Path, mmproj: Option<&Path>, mtp: bool) -> PathBuf {
    let stamp = |p: &Path| {
        let m = std::fs::metadata(p).ok();
        format!("{}|{:?}|{:?}", p.display(), m.as_ref().map(|m| m.len()), m.and_then(|m| m.modified().ok()))
    };
    let adapter = mmproj.map(stamp).unwrap_or_default();
    kv::dir_for(&kv::root(paths), name, &[&stamp(model), &stamp(server), &adapter, if mtp { "mtp" } else { "" }, "q8_0"])
}

pub fn free_port() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0").ok()?.local_addr().ok().map(|a| a.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mmproj_matching() {
        let dir = tempfile::tempdir().unwrap();
        let mm = dir.path().join("mmproj");
        std::fs::create_dir_all(&mm).unwrap();
        for f in [
            "Huihui-Qwen3.8-27B-abliterated__mmproj-model-bf16.gguf",
            "Qwen3.8-35B-A3B-Distill-MTP-APEX-I-MiniPlus-V2.1-Abliterated__mmproj-Q8_0.gguf",
            "gemma-4-12b-it__mmproj-F16.gguf",
        ] {
            std::fs::write(mm.join(f), b"x").unwrap();
        }
        let dirs = vec![dir.path().to_path_buf()];
        let q35 = find_mmproj(Path::new("Qwen3.8-35B-A3B-Distill.APEX-I-MiniPlus-V2.1-Abliterated.gguf"), &dirs).unwrap();
        assert!(q35.to_string_lossy().contains("35B"), "{q35:?}");
        let q27 = find_mmproj(Path::new("Huihui-Qwen3.8-27B-abliterated-UD-Q8_K_XL.gguf"), &dirs).unwrap();
        assert!(q27.to_string_lossy().contains("27B"));
        let g = find_mmproj(Path::new("gemma-4-12b-it-UD-Q8_K_XL.gguf"), &dirs).unwrap();
        assert!(g.to_string_lossy().contains("gemma"));
        assert!(find_mmproj(Path::new("Mistral-7B-Q4_K_M.gguf"), &dirs).is_none());
    }

    #[test]
    fn failure_texts() {
        assert!(explain_failure("ggml_vulkan: ErrorOutOfDeviceMemory", Some(1)).contains("Bellek yetersiz"));
        assert!(explain_failure("", Some(0xC0000135u32 as i32)).contains("Visual C++"));
        assert!(explain_failure("llama_model_load: error loading model architecture: unknown model architecture: 'xyz'", Some(1))
            .contains("desteklenmiyor"));
    }
}
