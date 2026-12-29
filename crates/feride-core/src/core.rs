//! Çekirdek: tüm servisleri bir araya getirir. Arayüz (yerel sunucu) yalnızca bunu görür.

use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use crate::agent;
use crate::config::Settings;
use crate::deps::Deps;
use crate::events::EventBus;
use crate::hub::Hub;
use crate::llama::{LlamaManager, StartRequest};
use crate::llm::LlmClient;
use crate::mcp::McpManager;
use crate::memory::MemoryStore;
use crate::paths::Paths;
use crate::secrets::Secrets;
use crate::sessions::Sessions;
use crate::skills::{self, Skill};
use crate::terminal::Terminals;
use crate::voice::Voice;

pub struct Core {
    pub paths: Paths,
    pub events: EventBus,
    settings: RwLock<Settings>,
    pub secrets: Secrets,
    pub deps: Deps,
    pub llama: Arc<LlamaManager>,
    pub updater: Arc<crate::update::Updater>,
    pub hub: Arc<Hub>,
    pub mcp: Arc<McpManager>,
    pub sessions: Sessions,
    pub memory: Option<MemoryStore>,
    pub terminals: Terminals,
    pub voice: Voice,
    pub speaker: crate::speaker::Speaker,
    pub runs: Mutex<HashMap<String, Arc<agent::Run>>>,
    /// Oturumların son biten turunun sonucu (bellekte; MCP raporu için).
    pub outcomes: Mutex<HashMap<String, agent::Outcome>>,
    pub session_allow: Mutex<HashMap<String, HashSet<String>>>,
    pub background: agent::tools::Background,
    /// Ajanın oturum başına gördüğü dosyalar (görmeden üzerine yazmayı önler).
    pub seen_files: agent::tools::SeenFiles,
    /// FerIDE'nin kontrol ettiği gerçek tarayıcı.
    pub browser: Arc<crate::browser::BrowserManager>,
    /// Zamanlanmış görevler.
    pub schedules: crate::schedule::Scheduler,
    /// Telegram kanalı.
    pub telegram: crate::telegram::Telegram,
    /// Yerel modele giden süren istekler ve sesli sohbet önceliği (bkz. `flights`).
    pub flights: Arc<crate::flights::Flights>,
    /// Uzman model sunucusu (orkestratör + uzman; bkz. `expert_llm`). Olayları "expert.status" / "expert.log".
    pub expert: Arc<LlamaManager>,
    expert_state: Mutex<ExpertState>,
}

#[derive(Default)]
struct ExpertState {
    /// Otomatik seçimin önbelleği: (ana model + model listesi anahtarı, seçilen).
    pick: Option<(String, Option<PathBuf>)>,
    /// Süren uzman işleri.
    busy: usize,
    /// Her kullanımda artar: boşta kapatma zamanlayıcısı arada yeni kullanım olduysa kapatmaz.
    epoch: u64,
    /// Uzman ana modelin yanına sığmadığı için ana model kapatıldı: uzman işi bitince uzman da hemen kapatılır.
    swapped: bool,
}

/// Uzman modelin bağlamı (token).
const EXPERT_CTX: u32 = 32768;

/// Bir uzman işinin süresi boyunca tutulur (bkz. `Core::expert_llm`).
pub struct ExpertLease {
    core: Arc<Core>,
    done: bool,
}

impl ExpertLease {
    /// Uzman işi bitti. Ana model uzman için kapatıldıysa uzman hemen kapatılır (ana model yeniden yüklenebilsin) ve
    /// `true` döner; yoksa uzman bir süre açık kalır (art arda gelen uzman işleri yükleme beklemesin).
    pub async fn release(mut self) -> bool {
        self.done = true;
        let swapped = self.core.expert_finish();
        if swapped {
            self.core.expert.stop().await;
        }
        swapped
    }
}

impl Drop for ExpertLease {
    fn drop(&mut self) {
        if !self.done && self.core.expert_finish() {
            let core = Arc::clone(&self.core);
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                rt.spawn(async move { core.expert.stop().await });
            }
        }
    }
}

/// Otomatik uzman seçimi: ana model hızlı bir MoE ise (az parametre etkin, ör. Qwen4-35B-A3B, Gemma 4 26B-A4B) diskteki
/// büyük (≥10 GiB) yoğun modellerden kendi hızlandırma katmanı (MTP) olan önce, sonra en büyüğü. Ana model zaten yoğunsa
/// (derin model kendisi) uzman gerekmez.
pub fn pick_expert(main: &std::path::Path, models: &[PathBuf], info: impl Fn(&std::path::Path) -> Option<crate::gguf::GgufInfo>) -> Option<PathBuf> {
    if !info(main)?.is_moe() {
        return None;
    }
    let mut cands: Vec<(bool, u64, PathBuf)> = models
        .iter()
        .filter(|p| p.as_path() != main)
        .filter_map(|p| info(p).map(|i| (i, p.clone())))
        .filter(|(i, _)| !i.is_moe() && i.weight_bytes >= 10 << 30 && i.has_chat_template)
        .map(|(i, p)| (i.nextn_layers > 0, i.weight_bytes, p))
        .collect();
    cands.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    cands.into_iter().next().map(|c| c.2)
}

/// Ana model yoğun (derin ama yavaş) bir modelse ve diskte hızlı bir MoE model varsa önerilen düzen: (orkestratör,
/// uzman). En büyük MoE orkestratör olur; uzmanı `pick_expert` seçer (ana model de olabilir).
pub fn suggest_orchestrator(
    main: &std::path::Path,
    models: &[PathBuf],
    info: impl Fn(&std::path::Path) -> Option<crate::gguf::GgufInfo>,
) -> Option<(PathBuf, PathBuf)> {
    if info(main)?.is_moe() {
        return None;
    }
    let mut moes: Vec<(u64, PathBuf)> = models
        .iter()
        .filter(|p| p.as_path() != main)
        .filter_map(|p| info(p).map(|i| (i, p.clone())))
        .filter(|(i, _)| i.is_moe() && i.weight_bytes >= 8 << 30 && i.has_chat_template)
        .map(|(i, p)| (i.weight_bytes, p))
        .collect();
    moes.sort_by(|a, b| b.0.cmp(&a.0));
    let orchestrator = moes.into_iter().next()?.1;
    let expert = pick_expert(&orchestrator, models, &info)?;
    Some((orchestrator, expert))
}

impl Core {
    pub fn new(paths: Paths) -> Arc<Core> {
        let events = EventBus::new();
        let settings = Settings::load(&paths.config_file());
        if !paths.config_file().exists() {
            let _ = settings.save(&paths.config_file());
        }
        let deps = Deps::new(paths.clone(), events.clone());
        deps.recover_staged_llama();
        crate::resources::install(&paths, &deps);
        let memory = match MemoryStore::open(&paths.memory_db()) {
            Ok(m) => {
                m.migrate_legacy(&paths.legacy_aegis_db());
                Some(m)
            }
            Err(e) => {
                tracing::error!("hafıza veritabanı açılamadı: {e}");
                None
            }
        };
        
        Arc::new(Core {
            secrets: Secrets::new(paths.secrets_file()),
            llama: Arc::new(LlamaManager::new(paths.clone(), events.clone())),
            updater: Arc::new(crate::update::Updater::new(paths.clone(), events.clone())),
            hub: Arc::new(Hub::new(paths.clone(), events.clone())),
            mcp: Arc::new(McpManager::new(paths.clone(), events.clone())),
            sessions: Sessions::new(paths.sessions()),
            terminals: Terminals::new(paths.clone(), events.clone()),
            voice: Voice::new(paths.clone()),
            speaker: crate::speaker::Speaker::new(paths.voice_print_file()),
            settings: RwLock::new(settings),
            runs: Mutex::new(HashMap::new()),
            outcomes: Mutex::new(HashMap::new()),
            session_allow: Mutex::new(HashMap::new()),
            background: agent::tools::Background::default(),
            seen_files: agent::tools::SeenFiles::default(),
            browser: Arc::new(crate::browser::BrowserManager::new(paths.clone(), events.clone())),
            schedules: crate::schedule::Scheduler::new(paths.schedules_file()),
            telegram: crate::telegram::Telegram::new(paths.telegram_file()),
            flights: Arc::new(crate::flights::Flights::default()),
            expert: Arc::new(LlamaManager::named(paths.clone(), events.clone(), "expert")),
            expert_state: Mutex::new(ExpertState::default()),
            memory,
            deps,
            events,
            paths,
        })
    }

    /// Arka plan işleri: MCP sunucuları, (istenirse) modelin otomatik başlatılması.
    /// `at_logon`: bilgisayar açılırken başlatıldı. Disk o sırada yoğundur: MCP sunucuları (npx, uvx) birkaç saniye bekler,
    /// FerIDE'nin kendisi ve "Hey Feride" önce hazır olur.
    pub fn start_background(self: &Arc<Self>, at_logon: bool) {
        if let Some(ws) = self.settings().workspace {
            self.mcp.set_roots(vec![ws]);
        }
        if at_logon {
            let me = Arc::clone(self);
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(20)).await;
                me.mcp.start_all();
            });
        } else {
            self.mcp.start_all();
        }
        let s = self.settings();
        // Güncelleme için yeniden başlatıldıysa o sırada yüklü olan model yeniden yüklenir.
        let resume = self.deps.state().resume_model;
        if resume.is_some() {
            self.deps.update_state(|st| st.resume_model = None);
        }
        let to_start = resume.filter(|m| m.is_file()).or_else(|| s.model.selected.clone().filter(|_| s.model.auto_start));
        let to_start = to_start.filter(|_| s.provider.kind == "local");
        let me = Arc::clone(self);
        tokio::spawn(async move {
            // llama.cpp eksikse ya da açılmıyorsa önce kendi kendine onarılır (yalnızca yerel model kullanılıyorsa).
            let st = me.settings();
            if st.provider.kind == "local" {
                me.deps.self_heal(&st).await;
            }
            // Diskte daha yeni bir llama.cpp derlemesi varsa model başlatılmadan önce ona geçilir.
            me.deps.adopt_newest_llama().await;
            if let Some(m) = to_start {
                let st = me.settings();
                let _ = me.llama.start(&st, StartRequest { model: m, mode: st.model.compute_mode, ctx: st.model.context, auto_base: None }).await;
            }
        });
        let me = Arc::clone(self);
        tokio::spawn(async move { me.idle_work().await });
        // Zamanlanmış görevler ve Telegram kanalı.
        crate::schedule::spawn(self);
        crate::telegram::restart(self);
        // Güncelleme denetimi: açılıştan bir dakika sonra, sonra altı saatte bir. Otomatik güncelleme kapalıysa yalnızca
        // yeni sürüm olup olmadığına bakılır; hiçbir şey indirilmez.
        let me = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(crate::update::FIRST_CHECK).await;
            loop {
                me.updater.run(me.update_mode()).await;
                tokio::time::sleep(crate::update::INTERVAL).await;
            }
        });
    }

    /// Kullanıcıyı bekletecek işler o ara vermişken yapılır (model kullanılmıyor, canlı sohbette de bir süredir ses yok):
    /// - Dolmaya yaklaşan sohbet toparlanır (bkz. `agent::tidy`). Model uzun süredir kullanılmıyorsa ve bağlam büyütülmüşse,
    ///   taban bağlama rahat sığmayan sohbet de.
    /// - Modelin okuduğu sohbet diske yazılır: başka sohbete geçince, model yeniden yüklenince ya da FerIDE çökünce baştan
    ///   okunmaz (bkz. `kv`).
    /// - Büyütülmüş bağlamın belleği geri verilir.
    async fn idle_work(self: Arc<Self>) {
        // Toparlanması denenen sohbetin son kullanımı: olmazsa yeni bir istek gelene kadar yeniden denenmez.
        let mut tried = None;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            if self.flights.any() || self.flights.voice_recent("") || !self.runs.lock().unwrap().is_empty() {
                continue;
            }
            let st = self.llama.status();
            let (Some(k), Some(ctx)) = (self.llama.keeper(), st.ctx) else { continue };
            let Some(idle) = k.idle(PAUSE) else { continue };
            let tokens = idle.tokens as i64;
            let base = st.base_ctx.filter(|b| *b < ctx && idle.since.elapsed() > SHRINK_AFTER);
            let limit = base.map_or(ctx * TIDY_AT / 100, |b| b / 2);
            if let Some(chat) = idle.chat.filter(|_| tokens > limit && tried != Some(idle.since)) {
                crate::agent::tidy(&self, &chat).await;
                tried = k.idle(std::time::Duration::ZERO).map(|i| i.since);
                continue;
            }
            k.save_idle(PAUSE).await;
            if base.is_some() {
                self.shrink_context(tokens).await;
            }
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    /// Ayarlardaki "Yeni sürümleri otomatik indir ve kur" kutusuna göre denetim kipi.
    pub fn update_mode(&self) -> crate::update::UpdateMode {
        if self.settings().updates.auto {
            crate::update::UpdateMode::Auto
        } else {
            crate::update::UpdateMode::Check
        }
    }

    pub fn update_settings(&self, patch: &serde_json::Value) -> anyhow::Result<Settings> {
        let new = {
            let cur = self.settings.read().unwrap();
            cur.merged(patch)?
        };
        new.save(&self.paths.config_file())?;
        let old_ws = self.settings().workspace;
        *self.settings.write().unwrap() = new.clone();
        if new.workspace != old_ws {
            if let Some(ws) = &new.workspace {
                self.mcp.set_roots(vec![ws.clone()]);
            }
        }
        self.events.emit_ser("settings.changed", &new);
        Ok(new)
    }

    pub fn set_workspace(&self, ws: PathBuf) -> anyhow::Result<Settings> {
        let ws = dunce::canonicalize(&ws)?;
        if !ws.is_dir() {
            anyhow::bail!("klasör değil: {}", ws.display());
        }
        let mut recent = self.settings().recent_workspaces;
        recent.retain(|p| p != &ws);
        recent.insert(0, ws.clone());
        recent.truncate(12);
        self.update_settings(&json!({"workspace": ws, "recent_workspaces": recent}))
    }

    /// Ajanın kullanacağı çalışma alanı (seçilmemişse kullanıcı klasöründe FerIDE çalışma klasörü).
    pub fn workspace(&self) -> PathBuf {
        self.settings().workspace.filter(|p| p.is_dir()).unwrap_or_else(|| {
            let d = self.paths.home.join("FerIDE-Calisma");
            let _ = std::fs::create_dir_all(&d);
            d
        })
    }

    pub fn skills(&self) -> Vec<Skill> {
        let s = self.settings();
        let mut dirs = vec![];
        if let Some(ws) = &s.workspace {
            dirs.push((ws.join(".feride").join("skills"), "çalışma alanı"));
        }
        dirs.push((self.paths.skills(), "kullanıcı"));
        skills::scan(&dirs, &s.disabled_skills)
    }

    /// Sıradaki isteğin gideceği modelin adı.
    pub fn model_name(&self) -> String {
        let s = self.settings();
        if s.provider.kind == "openai" {
            return s.provider.model;
        }
        let st = self.llama.status();
        let running = st.model_name.filter(|_| st.state == "ready" || st.state == "starting");
        running.or_else(|| s.model.selected.as_deref().map(crate::gguf::base_name)).unwrap_or_else(|| "local".into())
    }

    /// Ayarlara göre LLM istemcisi ve bağlam boyutu. Yerel modelde model hazır değilse
    /// seçili model başlatılır ve beklenir.
    pub async fn llm(self: &Arc<Self>, on_status: &(dyn Fn(String) + Send + Sync)) -> anyhow::Result<(LlmClient, i64, bool)> {
        let s = self.settings();
        if s.provider.kind == "openai" {
            if s.provider.base_url.trim().is_empty() {
                anyhow::bail!("Uzak uç nokta adresi girilmemiş (Ayarlar > Model sağlayıcı).");
            }
            let key = self.secrets.get("provider_api_key");
            return Ok((LlmClient::new(&s.provider.base_url, &s.provider.model, key), s.provider.context as i64, false));
        }
        let mut st = self.llama.status();
        if st.state != "ready" {
            let selected = st
                .model_path
                .clone()
                .filter(|_| st.state == "starting")
                .or(s.model.selected.clone())
                .ok_or_else(|| anyhow::anyhow!("Henüz model seçilmedi. Model Merkezi'nden bir model seçip başlatın."))?;
            on_status(format!("Model yükleniyor: {}", crate::gguf::base_name(&selected)));
            let mut rx = self.llama.subscribe();
            // Şimdiki durum (ör. az önce kapanan sunucunun "failed"ı) yeni başlatmanın sonucu değil: görülmüş sayılır ve
            // başlatma onu değiştirene kadar beklenir. Yoksa eski hata, model yüklenmeden hemen yeniden bildirilirdi.
            if st.state != "starting" && rx.borrow_and_update().state != "ready" {
                let me = Arc::clone(self);
                let ss = s.clone();
                let sel = selected.clone();
                tokio::spawn(async move {
                    let _ = me.llama.start(&ss, StartRequest { model: sel, mode: ss.model.compute_mode, ctx: ss.model.context, auto_base: None }).await;
                });
                if tokio::time::timeout(std::time::Duration::from_secs(1800), rx.changed()).await.is_err() {
                    anyhow::bail!("Model yüklenmesi çok uzun sürdü.");
                }
            }
            loop {
                st = rx.borrow_and_update().clone();
                match st.state.as_str() {
                    "ready" => break,
                    "failed" => anyhow::bail!(st.error.unwrap_or_else(|| "Model başlatılamadı.".into())),
                    _ => {}
                }
                if tokio::time::timeout(std::time::Duration::from_secs(1800), rx.changed()).await.is_err() {
                    anyhow::bail!("Model yüklenmesi çok uzun sürdü.");
                }
            }
        }
        let client = self.llama.client(&st).ok_or_else(|| anyhow::anyhow!("model adresi yok"))?;
        Ok((client, st.ctx.unwrap_or(16384), st.vision))
    }

    /// Uzman model (orkestratör + uzman): uzak sağlayıcıda ya da ayar "off" ise yok; "manual": seçilen dosya;
    /// "auto": `pick_expert`. Ana modelle aynı dosya uzman olamaz.
    pub fn expert_model(&self) -> Option<PathBuf> {
        let s = self.settings();
        if s.provider.kind != "local" || s.expert.mode == "off" {
            return None;
        }
        let main = s.model.selected.clone();
        if s.expert.mode == "manual" {
            return s.expert.model.clone().filter(|p| p.is_file() && Some(p) != main.as_ref());
        }
        let main = main.filter(|p| p.is_file())?;
        let models: Vec<PathBuf> = crate::llama::scan_models(&self.llama.model_dirs(&s)).into_iter().map(|m| m.path).collect();
        let key = format!(
            "{}|{}",
            main.display(),
            models.iter().map(|p| format!("{}:{:?}", p.display(), std::fs::metadata(p).map(|m| m.len()).ok())).collect::<Vec<_>>().join(";")
        );
        if let Some((k, v)) = &self.expert_state.lock().unwrap().pick {
            if *k == key {
                return v.clone();
            }
        }
        let pick = pick_expert(&main, &models, crate::gguf::read);
        self.expert_state.lock().unwrap().pick = Some((key, pick.clone()));
        pick
    }

    /// Seçili ana model yoğun bir modelse önerilen orkestratör + uzman düzeni (bkz. `suggest_orchestrator`).
    pub fn orchestrator_suggestion(&self) -> Option<(PathBuf, PathBuf)> {
        let s = self.settings();
        if s.provider.kind != "local" || s.expert.mode == "off" {
            return None;
        }
        let main = s.model.selected.clone().filter(|p| p.is_file())?;
        let models: Vec<PathBuf> = crate::llama::scan_models(&self.llama.model_dirs(&s)).into_iter().map(|m| m.path).collect();
        suggest_orchestrator(&main, &models, crate::gguf::read)
    }

    /// Uzman modeli hazırlar (gerekirse başlatır ve bekler): istemci, bağlam, görsel desteği ve iş bitince bırakılacak
    /// kira. Uzman ana modelin yanında GPU'ya tam sığmıyorsa ve ana model o an boştaysa ana model geçici olarak kapatılır
    /// (kira bırakılınca uzman kapanır, ana model ilk istekte yeniden yüklenir); sığıyorsa ikisi birlikte açık kalır.
    pub async fn expert_llm(
        self: &Arc<Self>,
        on_status: &(dyn Fn(String) + Send + Sync),
    ) -> anyhow::Result<(LlmClient, i64, bool, ExpertLease)> {
        let path = self.expert_model().ok_or_else(|| anyhow::anyhow!("Uzman model seçili değil (Ayarlar > Model > Uzman model)."))?;
        {
            let mut st = self.expert_state.lock().unwrap();
            st.busy += 1;
            st.epoch += 1;
        }
        let lease = ExpertLease { core: Arc::clone(self), done: false };
        let s = self.settings();
        let name = crate::gguf::base_name(&path);
        let mut rx = self.expert.subscribe();
        let cur = rx.borrow_and_update().clone();
        let running = cur.model_path.as_deref() == Some(path.as_path()) && (cur.state == "ready" || cur.state == "starting");
        if !running {
            // Uzmana tek başına anlaşılır bir iş verilir: 32K bağlam yeter (dolarsa eski adımlar özetlenir). Ana modelin
            // yanında çalıştığı için Otomatik bağlamın büyük tabanı (ör. 128K) gereksiz bellek tutardı.
            let ctx = if s.model.context > 0 { s.model.context.min(EXPERT_CTX) } else { EXPERT_CTX };
            let req = StartRequest { model: path.clone(), mode: s.model.compute_mode, ctx, auto_base: None };
            if let Ok((plan, _, _)) = self.expert.preview_plan(&s, &req).await {
                // Ana modelin yanına sığmıyorsa (GPU belleği ya da Windows'un sanal bellek taahhüdü) ana model
                // kapatılır. Taahhüt sınırı aşılırsa yükleme başarısız olur ya da başka uygulamalar bellek hatası verip
                // kapanır: ana model meşgulken (ya da yüklenirken) uzman o zaman hiç açılmaz.
                let tight = plan.blocker.is_some() || plan.placement != "gpu" || plan.commit_short;
                let main_state = self.llama.status().state;
                let main_busy = self.flights.any() || self.runs.lock().unwrap().len() > 1;
                if tight && main_state == "ready" && !main_busy {
                    on_status("Uzman model için bellek açılıyor: ana model geçici olarak kapatılıyor…".into());
                    tracing::info!(
                        "uzman {name} ana modelin yanına sığmıyor ({}{}): ana model kapatılıyor",
                        plan.placement,
                        if plan.commit_short { ", sanal bellek" } else { "" }
                    );
                    self.llama.stop().await;
                    self.expert_state.lock().unwrap().swapped = true;
                } else if (plan.commit_short || plan.blocker.is_some())
                    && (main_state == "ready" || main_state == "starting")
                {
                    tracing::info!("uzman {name} ana modelin yanına sığmıyor ve ana model meşgul: açılmadı");
                    anyhow::bail!(
                        "Uzman model ana modelin yanına belleğe sığmıyor ve ana model şu an başka bir işte (ya da \
                         yükleniyor); uzman açılmadı. Bu işi kendin yap."
                    );
                }
            }
            on_status(format!("Uzman model yükleniyor: {name}"));
            let me = Arc::clone(self);
            tokio::spawn(async move {
                let _ = me.expert.start(&s, req).await;
            });
            if tokio::time::timeout(std::time::Duration::from_secs(1800), rx.changed()).await.is_err() {
                anyhow::bail!("Uzman model yüklenmesi çok uzun sürdü.");
            }
        }
        loop {
            let st = rx.borrow_and_update().clone();
            match st.state.as_str() {
                "ready" if st.model_path.as_deref() == Some(path.as_path()) => {
                    let client = self.expert.client(&st).ok_or_else(|| anyhow::anyhow!("uzman model adresi yok"))?;
                    return Ok((client, st.ctx.unwrap_or(16384), st.vision, lease));
                }
                "failed" => anyhow::bail!(st.error.unwrap_or_else(|| "Uzman model başlatılamadı.".into())),
                _ => {}
            }
            if tokio::time::timeout(std::time::Duration::from_secs(1800), rx.changed()).await.is_err() {
                anyhow::bail!("Uzman model yüklenmesi çok uzun sürdü.");
            }
        }
    }

    /// Bir uzman işi bitti. Son iş bittiyse: ana model uzman için kapatılmışsa `true` (uzman hemen kapatılmalı); yoksa
    /// ayardaki süre (Ayarlar: uzman boşta kapanma) boyunca yeni iş gelmezse uzman kapatılır.
    fn expert_finish(self: &Arc<Self>) -> bool {
        let (epoch, swapped) = {
            let mut st = self.expert_state.lock().unwrap();
            st.busy = st.busy.saturating_sub(1);
            if st.busy > 0 {
                return false;
            }
            (st.epoch, std::mem::take(&mut st.swapped))
        };
        if !swapped {
            let idle = std::time::Duration::from_secs(self.settings().expert.idle_minutes as u64 * 60);
            let me = Arc::clone(self);
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                rt.spawn(async move {
                    tokio::time::sleep(idle).await;
                    let stale = {
                        let st = me.expert_state.lock().unwrap();
                        st.busy > 0 || st.epoch != epoch
                    };
                    if !stale {
                        tracing::info!("uzman model boşta: kapatılıyor");
                        me.expert.stop().await;
                    }
                });
            }
        }
        swapped
    }

    /// Çalışan yerel model "Otomatik" bağlamla mı açık ve bağlamı yeniden boyutlamak güvenli mi? Başka bir sohbet de
    /// modeli kullanıyorsa yeniden başlatma onun isteğini keserdi.
    fn resizable(&self) -> Option<crate::llama::ModelStatus> {
        let s = self.settings();
        if s.provider.kind != "local" || s.model.context != 0 {
            return None;
        }
        let st = self.llama.status();
        if st.state != "ready" || !st.auto_ctx || st.ctx.is_none() || st.model_path.is_none() {
            return None;
        }
        if self.runs.lock().unwrap().len() > 1 {
            return None;
        }
        // Modele giden bir istek sürüyorsa (ör. canlı sohbetin ön ısıtması) yeniden başlatma onu da keserdi.
        if self.flights.any() {
            return None;
        }
        Some(st)
    }

    /// Bu oturum dışında modele giden süren isteğin bilgisi: (oturum, sohbet başlığı, ön ısıtma mı, yüzde, kalan sn).
    pub fn other_flight_info(&self, session: &str) -> Option<(String, String, bool, Option<i64>, Option<u64>)> {
        let f = self.flights.other(session)?;
        let title = self.flight_title(&f.session);
        Some((f.session, title, f.prewarm, f.pct, f.eta))
    }

    /// Süren isteğin kime ait olduğu (sohbet başlığı ya da "Claude Code'dan gelen soru").
    pub fn flight_title(&self, session: &str) -> String {
        match session {
            "" => "Yeni sohbet".to_string(),
            crate::flights::ASK => "Claude Code'dan gelen soru".to_string(),
            s => self.sessions.meta(s).map(|m| m.title).unwrap_or_default(),
        }
    }

    /// Model sesli sohbete ayrılmış mı: başka bir oturumda sesli tur çalışıyor ya da canlı sohbet az önce kullanıldı
    /// (`flights::VOICE_HOLD`). O sırada öbür görevler modele yeni istek göndermez.
    pub fn voice_reserved(&self, except: &str) -> bool {
        self.voice_reserved_since(except, None)
    }

    /// `voice_reserved` gibi; `since` verilirse az önceki sesli etkinliğin yalnızca ondan sonrası sayılır.
    pub fn voice_reserved_since(&self, except: &str, since: Option<std::time::Instant>) -> bool {
        self.runs.lock().unwrap().values().any(|r| r.voice && r.session_id != except) || self.flights.voice_after(except, since)
    }

    fn client_for(&self, st: &crate::llama::ModelStatus) -> Option<(LlmClient, i64)> {
        Some((self.llama.client(st)?, st.ctx?))
    }

    /// Otomatik bağlamda: `need` tokenlık istem mevcut bağlama sığmıyorsa ve bellek elveriyorsa modeli daha büyük
    /// bağlamla yeniden başlatır (en çok [`GROW_MAX`] ve modelin eğitim sınırı). Dönüş: yeni bağlantı ve bağlam boyu;
    /// büyütülemediyse `None` (ajan o zaman eski konuşmayı özetler).
    pub async fn grow_context(
        self: &Arc<Self>,
        need: i64,
        on_status: &(dyn Fn(String) + Send + Sync),
    ) -> Option<(LlmClient, i64)> {
        let st = self.resizable()?;
        let (cur, model) = (st.ctx?, st.model_path.clone()?);
        // Model yeniden yüklenince sohbet diskten sürer. Saklanamayacaksa (disk dolu) her şey baştan okunurdu: büyütülmez.
        if !self.llama.keeper().is_some_and(|k| k.can_keep(need.max(0) as u64)) {
            tracing::info!("bağlam büyütülmedi: sohbetin okunmuş hali saklanamıyor (gereken ~{need})");
            return None;
        }
        let base = st.base_ctx.unwrap_or(cur);
        let m = model.clone();
        let info = tokio::task::spawn_blocking(move || crate::gguf::read(&m)).await.ok().flatten()?;
        let train = (info.context_length as i64).min(GROW_MAX);
        let s = self.settings();
        let mut target = None;
        for c in growth_candidates(cur, need, train) {
            let req = StartRequest { model: model.clone(), mode: s.model.compute_mode, ctx: c as u32, auto_base: Some(base) };
            let Ok((plan, _, _)) = self.llama.preview_plan(&s, &req).await else { continue };
            // Sığmalı, istenen bağlamı tam vermeli ve yerleşim değişmemeli (GPU'dan RAM'e kaymak modeli çok yavaşlatır).
            if plan.can_start() && plan.ctx >= c && Some(&plan.placement) == st.placement.as_ref() {
                target = Some(c);
                break;
            }
        }
        let Some(target) = target else {
            tracing::info!("bağlam büyütülemedi: gereken ~{need}, şu an {cur}, model sınırı {train} (bellek ya da sınır yetmiyor)");
            return None;
        };
        on_status(format!(
            "Bağlam büyütülüyor: {}K → {}K (bellek yeterli). Model yeniden yükleniyor; sohbet kaldığı yerden sürecek…",
            cur / 1024,
            target / 1024
        ));
        tracing::info!("otomatik bağlam büyütülüyor: {cur} → {target} (gereken ~{need})");
        let req = StartRequest { model: model.clone(), mode: s.model.compute_mode, ctx: target as u32, auto_base: Some(base) };
        match self.llama.restart(&s, req).await {
            Ok(new) if new.state == "ready" => self.client_for(&new),
            other => {
                tracing::warn!("bağlam büyütülemedi: {:?}", other.err());
                on_status("Bağlam büyütülemedi; model önceki bağlamla yeniden açılıyor…".into());
                let back = StartRequest { model, mode: s.model.compute_mode, ctx: cur as u32, auto_base: Some(base) };
                let _ = self.llama.restart(&s, back).await;
                None
            }
        }
    }

    /// Otomatik bağlam büyütülmüştü; model uzun süredir kullanılmıyor ve son sohbet (`tokens`) taban bağlama rahat sığıyor:
    /// model tabanla yeniden açılır, büyük bağlamın belleği serbest kalır. Yalnızca boştayken yapılır. Eskiden yeni bir
    /// sohbetin ilk mesajında yapılıyordu; kullanıcı modelin yeniden yüklenmesini (1–2 dakika) beklerdi.
    async fn shrink_context(&self, tokens: i64) {
        let Some(st) = self.resizable() else { return };
        let (Some(cur), Some(base), Some(model)) = (st.ctx, st.base_ctx, st.model_path) else { return };
        if cur <= base || tokens > base / 2 {
            return;
        }
        tracing::info!("otomatik bağlam küçültülüyor: {cur} → taban ({base})");
        let s = self.settings();
        let req = StartRequest { model, mode: s.model.compute_mode, ctx: 0, auto_base: None };
        if let Err(e) = self.llama.restart(&s, req).await {
            tracing::warn!("model tabanla yeniden açılamadı: {e}");
        }
    }

    pub fn shutdown(&self) {
        tracing::info!("FerIDE kapanıyor");
        for r in self.runs.lock().unwrap().values() {
            r.cancel.cancel();
        }
        self.background.kill_all();
        self.browser.shutdown();
        self.terminals.close_all();
        self.mcp.stop_all();
        self.voice.shutdown();
        self.expert.shutdown();
        self.llama.shutdown();
    }
}

/// Otomatik bağlam en çok bu boya kadar büyütülür. Daha uzun sohbetin okunmuş hali diske sığmaz (yaklaşık 4–6 GB), her
/// adımı yavaşlar ve bir kez baştan okunması gerekirse çeyrek saati aşar; onun yerine eski kısım özetlenir.
pub const GROW_MAX: i64 = 262_144;

/// Kullanıcı bu kadar süredir modelden bir şey istemediyse ara vermiştir (bkz. `Core::idle_work`).
const PAUSE: std::time::Duration = std::time::Duration::from_secs(60);
/// Bağlamın bu yüzdesi dolunca sohbet ilk arada toparlanır.
const TIDY_AT: i64 = 70;
/// Büyütülmüş bağlam, model bu kadar süre kullanılmayınca küçültülür.
const SHRINK_AFTER: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Otomatik bağlamı büyütürken denenecek boylar (büyükten küçüğe), modelin eğitim sınırına kadar: ihtiyacın 1,5 katı ya
/// da iki katı (sık yeniden yüklemeyi önler); o sığmazsa bir buçuk katı. Bellek bir anda modelin en büyük bağlamına
/// ayrılmaz, adım adım büyür. Boy, gereken istem + çıktı payını almıyorsa aday olmaz (büyütmek işe yaramaz, özetlenir).
pub fn growth_candidates(cur: i64, need: i64, train: i64) -> Vec<i64> {
    use crate::agent::context::out_reserve;
    let round = |v: i64| (v + 8191) / 8192 * 8192;
    let mut cands = vec![round((need * 3 / 2).max(cur * 2)).min(train), round(cur * 3 / 2).min(train)];
    cands.retain(|c| *c > cur && *c <= train && *c >= need + out_reserve(*c));
    cands.sort_unstable_by(|a, b| b.cmp(a));
    cands.dedup();
    cands
}

#[cfg(test)]
mod tests {
    use super::{growth_candidates, pick_expert, suggest_orchestrator};
    use crate::gguf::GgufInfo;
    use std::path::{Path, PathBuf};

    const GIB: u64 = 1 << 30;

    /// Diskteki modeller (kullanıcının bilgisayarındakilere benzer).
    fn disk(p: &Path) -> Option<GgufInfo> {
        let n = p.to_string_lossy();
        let moe = |w: u64| GgufInfo { expert_count: 128, expert_bytes: w * 9 / 10, weight_bytes: w, has_chat_template: true, ..Default::default() };
        let dense = |w: u64, mtp: u64| GgufInfo { weight_bytes: w, nextn_layers: mtp, has_chat_template: true, ..Default::default() };
        Some(match n.as_ref() {
            "gemma-26b-a4b.gguf" => moe(27 * GIB),
            "qwen4-35b-a3b.gguf" => moe(36 * GIB),
            "tiny-moe.gguf" => moe(4 * GIB),
            "huihui-27b-q4.gguf" => dense(16 * GIB, 1),
            "huihui-27b-q8.gguf" => dense(28 * GIB, 1),
            "gemma-31b-q4.gguf" => dense(18 * GIB, 0),
            "gemma-12b.gguf" => dense(12 * GIB, 0),
            _ => return None,
        })
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn expert_is_a_big_dense_model_next_to_a_fast_moe() {
        let all = paths(&["gemma-26b-a4b.gguf", "huihui-27b-q4.gguf", "huihui-27b-q8.gguf", "gemma-31b-q4.gguf", "gemma-12b.gguf"]);
        // MoE ana model: hızlandırma katmanı (MTP) olanlardan en büyüğü uzman olur.
        assert_eq!(pick_expert(Path::new("gemma-26b-a4b.gguf"), &all, disk), Some(PathBuf::from("huihui-27b-q8.gguf")));
        // Ana model zaten yoğun (derin) bir model: uzman gerekmez.
        assert_eq!(pick_expert(Path::new("huihui-27b-q4.gguf"), &all, disk), None);
        // MTP'li model yoksa en büyük yoğun model.
        let no_mtp = paths(&["gemma-26b-a4b.gguf", "gemma-31b-q4.gguf", "gemma-12b.gguf"]);
        assert_eq!(pick_expert(Path::new("gemma-26b-a4b.gguf"), &no_mtp, disk), Some(PathBuf::from("gemma-31b-q4.gguf")));
    }

    #[test]
    fn a_dense_main_model_gets_the_orchestrator_layout_suggested() {
        let all = paths(&["gemma-26b-a4b.gguf", "tiny-moe.gguf", "huihui-27b-q4.gguf", "huihui-27b-q8.gguf"]);
        // Kullanıcının durumu: ana model Huihui Q4 (yoğun) → Gemma 26B-A4B orkestratör, Huihui Q8 uzman.
        assert_eq!(
            suggest_orchestrator(Path::new("huihui-27b-q4.gguf"), &all, disk),
            Some((PathBuf::from("gemma-26b-a4b.gguf"), PathBuf::from("huihui-27b-q8.gguf")))
        );
        // Qwen4-35B-A3B yeniden inerse daha büyük MoE olduğu için o önerilir.
        let with_qwen4 = paths(&["gemma-26b-a4b.gguf", "qwen4-35b-a3b.gguf", "huihui-27b-q4.gguf", "huihui-27b-q8.gguf"]);
        assert_eq!(suggest_orchestrator(Path::new("huihui-27b-q4.gguf"), &with_qwen4, disk).unwrap().0, PathBuf::from("qwen4-35b-a3b.gguf"));
        // Ana model zaten MoE: öneri yok. Diskte MoE yoksa öneri yok.
        assert_eq!(suggest_orchestrator(Path::new("gemma-26b-a4b.gguf"), &all, disk), None);
        assert_eq!(suggest_orchestrator(Path::new("huihui-27b-q4.gguf"), &paths(&["huihui-27b-q4.gguf", "huihui-27b-q8.gguf"]), disk), None);
    }

    #[test]
    fn context_grows_stepwise_up_to_the_model_limit() {
        // Kullanıcının durumu: 128K doldu, model 256K destekliyor → önce 256K, sığmazsa 192K.
        assert_eq!(growth_candidates(131072, 120_000, 262144), vec![262144, 196608]);
        // Model zaten sınırında: büyütülmez (özetlenir).
        assert!(growth_candidates(262144, 250_000, 262144).is_empty());
        // Çok büyük sınırlı modelde bir anda en büyüğüne atlanmaz.
        assert_eq!(growth_candidates(131072, 120_000, 1_048_576)[0], 262144);
        // İhtiyaç iki katı aşıyorsa 1,5 katına göre (ör. sabit taban yüklü uzun bir sohbet açılınca).
        assert_eq!(growth_candidates(24576, 60_000, 131072)[0], 90112);
        // Modelin sınırı ihtiyacı karşılamıyorsa aday yok.
        assert!(growth_candidates(131072, 255_000, 262144).is_empty());
    }
}
