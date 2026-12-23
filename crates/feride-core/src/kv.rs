//! Modelin okuduğu sohbetin (KV durumu) diskte saklanması.
//!
//! llama-server tek yuvalıdır: başka bir sohbete geçilince, araya bir alt ajan ya da kısa bir soru girince, bağlam
//! büyütülünce ve FerIDE kapanınca okunmuş sohbet silinir. Geri dönülünce her şey baştan okunurdu: uzun sohbette
//! dakikalar, yeni sohbette yalnızca FerIDE'nin talimatları ve araç tanımları için ölçülen ~27 sn. Burada iki şey saklanır:
//!
//! - **Temel**: sistem isteminin bütün sohbetlerde aynı olan başı (araç tanımları + sabit talimatlar). Bir kez okutulur,
//!   her yeni sohbet onunla başlar.
//! - **Sohbet**: yuvadaki sohbet; yerine başkası gelmeden, model kapanmadan ve kullanıcı ara verince saklanır, sohbete
//!   dönülünce geri yüklenir.
//!
//! Hangi durumun bir isteğe yaradığını mesajların özetleri ([`Trail`]) söyler. Yinelemeli modeller (Qwen 3.5+) durumlarını
//! istenen bir noktaya geri saramaz: durum ya isteğin tam başı olmalı ya da yalnızca kısa son mesajda ayrılmalıdır.
//!
//! Her sorunda (dosya bozuk, disk dolu, sunucu desteklemiyor) sessizce eski davranışa dönülür: metin baştan okunur.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio_util::sync::CancellationToken;

use crate::llm::{Delta, LlmError, Progress, Turn};
use crate::sessions::content_text;

const GIB: u64 = 1 << 30;
/// Bundan az kazanç (token) için dosya yazılmaz: baştan okumak 1–2 saniye sürer.
const MIN_GAIN: u64 = 1500;
/// Kullanıcı ara verince yazmak için en az kazanç: bu yalnızca çökmeye karşıdır (sohbet değişince ve kapanırken zaten
/// saklanır), yüzlerce MB sık sık yazılmasın.
const IDLE_GAIN: u64 = 4000;
/// Bütün durum dosyalarının toplamı en çok bu kadar (ve boş diskin beşte biri).
const MAX_TOTAL: u64 = 12 * GIB;
/// Bundan büyük bir durum saklanmaz (yoğun bir modelde çok uzun sohbet).
const MAX_FILE: u64 = 4 * GIB;
/// Diskte her zaman boş bırakılan yer.
const DISK_RESERVE: u64 = 8 * GIB;
/// Art arda bu kadar sorunda (kaydetme ya da yükleme) bu sunucu için bırakılır.
const MAX_TROUBLES: u32 = 3;
/// Durum yüklenirken art arda bu kadar kez çöken model/sunucu ikilisinde özellik bir süre kapatılır.
const MAX_CRASHES: u32 = 2;
/// Bu kadar süre kullanılmayan durum silinir.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
const CRASH_REST: u64 = 7 * 24 * 3600;

fn hash(parts: &[&str]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in parts {
        p.hash(&mut h);
    }
    h.finish()
}

/// Modele giden bir isteğin önbellek bilgisi (bkz. `CompleteOptions::cache`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Cache<'a> {
    /// İsteğin sohbeti. `None`: geçici iş (alt ajan, kısa soru, özet); durumu saklanmaz.
    pub owner: Option<&'a str>,
    /// Sistem mesajının bütün sohbetlerde aynı olan başının uzunluğu (bayt). 0: temel kullanılmaz.
    pub fixed: usize,
}

/// Yuvaya girecek istek.
pub struct Want<'a> {
    pub cache: Cache<'a>,
    pub messages: &'a [Value],
    pub tools: &'a [Value],
    /// Sohbet şablonunun ayarları (düşünme seviyesi): istemin başını değiştirir.
    pub kwargs: &'a Value,
}

/// Araç tanımlarının özeti.
pub fn tools_hash(tools: &[Value]) -> u64 {
    hash(&[&tools.iter().map(|t| t.to_string()).collect::<String>()])
}

/// Bir durumun hangi mesajlardan oluştuğu: araçlar + şablon ayarları, ardından her mesajın özeti.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Trail {
    hashes: Vec<u64>,
    /// Son mesaj kısa bir kullanıcı mesajı: sunucu onun başında bir kontrol noktası tutar, değişse de durum işe yarar.
    soft_end: bool,
    /// Araç sonuçlarında görsel var (ekran görüntüsü). Sohbet dosyasına yazılmadığı için sonraki turun geçmişi bu durumu
    /// sürdürmez: saklanmaz, sohbetin daha eski dosyası kalır.
    #[serde(skip)]
    passing: bool,
    /// Son mesajın yaklaşık token sayısı.
    #[serde(skip)]
    last: u64,
}

impl Trail {
    /// Bu durumdaki mesajlardan kaçı `want` isteğinin başıyla aynı (sunucu yalnızca kalanını okur)? 0: durum o isteğe
    /// yaramaz.
    fn covers(&self, want: &Trail) -> usize {
        let n = self.hashes.len();
        let same = self.hashes.iter().zip(&want.hashes).take_while(|(a, b)| a == b).count();
        if n > 1 && (same == n || (self.soft_end && n > 2 && same + 1 == n)) {
            same
        } else {
            0
        }
    }
}

/// Bir durumun bir isteğe yarayan kısmı: ortak mesaj ve token sayısı. (0, 0): yaramaz.
fn useful(trail: &Trail, tokens: u64, head: u64, want: &Trail) -> (usize, u64) {
    match trail.covers(want) {
        0 => (0, 0),
        n if n == trail.hashes.len() => (n, tokens),
        // Son mesajı farklı: yalnızca ondan öncesi işe yarar.
        n => (n, head.min(tokens)),
    }
}

impl Want<'_> {
    fn seed(&self) -> u64 {
        hash(&[&tools_hash(self.tools).to_string(), &self.kwargs.to_string()])
    }

    fn trail(&self) -> Trail {
        let mut hashes = vec![self.seed()];
        hashes.extend(self.messages.iter().map(|m| hash(&[&m.to_string()])));
        let len = self.messages.last().map_or(0, |m| content_text(&m["content"]).len());
        let soft_end = len < 4000 && self.messages.last().is_some_and(|m| m["role"] == "user" && m["content"].is_string());
        let passing = self.messages.iter().any(|m| m["role"] == "tool" && m["content"].is_array());
        Trail { hashes, soft_end, passing, last: len as u64 / 3 + 12 }
    }

    /// Sistem mesajının sabit başı ve sohbete özel kalanı.
    fn split(&self) -> Option<(&str, &str)> {
        let s = self.messages.first().filter(|m| m["role"] == "system")?["content"].as_str()?;
        let n = self.cache.fixed;
        (n >= 2000 && n < s.len() && s.is_char_boundary(n)).then(|| s.split_at(n))
    }

    fn base_name(&self) -> Option<String> {
        let (fixed, _) = self.split()?;
        Some(format!("temel-{:016x}", hash(&[&self.seed().to_string(), fixed])))
    }
}

/// Sunucunun tek yuvasında şu an ne var?
#[derive(Default)]
struct Slot {
    owner: Option<String>,
    trail: Trail,
    /// Yuvadaki token sayısı; `base`i temelden, `saved`i sahibinin diskteki dosyasından zaten geri alınabilir.
    tokens: u64,
    base: u64,
    saved: u64,
    /// Son mesajdan önceki token sayısı (yaklaşık): sunucu bir kullanıcı mesajının başına dönebilir.
    head: u64,
    /// Okuma yarıda durduruldu: yuvada isteğin yalnızca başı var.
    partial: bool,
    used: Option<Instant>,
    /// Bu durum yüklendi ama henüz başarılı bir yanıt gelmedi: sunucu çökerse dosya bir daha denenmez.
    marker: Option<PathBuf>,
}

impl Slot {
    /// Yuvada ne olduğu bilinmiyor.
    fn clear(&mut self) {
        *self = Slot { marker: self.marker.take(), ..Default::default() };
    }

    /// Şimdi kaydedilse baştan okunmaktan kurtulacak token.
    fn gain(&self) -> u64 {
        self.tokens.saturating_sub(self.saved.max(self.base))
    }
}

/// Durum dosyasının yanındaki bilgi (sohbetin metni burada yoktur, yalnızca özetler).
#[derive(Serialize, Deserialize)]
struct Side {
    trail: Trail,
    tokens: u64,
    base: u64,
    #[serde(default)]
    head: u64,
    #[serde(default)]
    partial: bool,
}

/// Bir isteğin ne kadarı baştan okunmayacak (bkz. [`Keeper::prepared`])?
#[derive(Clone, Copy, Debug, Default)]
pub struct Ready {
    /// Yuvada ya da diskte hazır token.
    pub tokens: u64,
    /// Sohbetin tamamı şu an yuvada: yalnızca son yanıt ve yeni mesaj okunacak.
    pub seated: bool,
    /// Sunucunun ölçülen okuma hızı (token/sn).
    pub speed: Option<f64>,
}

/// Model klasöründeki kayıt (`bilgi.json`).
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Info {
    crashes: u32,
    /// Son çökmenin zamanı (Unix, sn).
    crashed_at: u64,
    /// Ölçülen okuma hızı (token/sn).
    speed: f64,
}

/// Token sayısına göre durum dosyasının boyut tahmini (bayt).
pub type SizeOf = Box<dyn Fn(u64) -> u64 + Send + Sync>;

/// Çalışan bir llama-server'ın durum bekçisi. Sunucuya giden bütün istekler [`Keeper::enter`]'dan geçer.
pub struct Keeper {
    root: PathBuf,
    dir: PathBuf,
    server: String,
    key: Option<String>,
    http: reqwest::Client,
    slot: Arc<tokio::sync::Mutex<Slot>>,
    size: SizeOf,
    ctx: u64,
    /// Sunucu kapatıldı: elinde eski istemci kalan işler dosyalara dokunmaz.
    closed: AtomicBool,
    troubles: AtomicU32,
    speed: AtomicU64,
}

/// Yuvada oturan istek; bitince [`Seat::finish`] yuvada ne kaldığını yazar.
pub struct Seat {
    keeper: Arc<Keeper>,
    slot: tokio::sync::OwnedMutexGuard<Slot>,
    trail: Trail,
    /// Sunucunun bu istekten okuduğu token (ilerleme bildiriminden): yarıda durdurulan istekte yuvada bu kadarı kalır.
    pub read: u64,
    finished: bool,
}

impl Drop for Seat {
    /// İstek sonucu beklenmeden bırakıldı (görev iptal edildi): yuvada ne kaldığı bilinmiyor.
    fn drop(&mut self) {
        if !self.finished {
            self.slot.clear();
        }
    }
}

/// Bütün modellerin durum klasörü.
pub fn root(paths: &crate::paths::Paths) -> PathBuf {
    paths.cache().join("kv")
}

/// Bir model ve sunucu derlemesinin durum klasörü. Durum yalnızca aynı ağırlıklar ve aynı sunucuyla geçerlidir: `parts`
/// onları belirleyen her şeydir.
pub fn dir_for(root: &Path, model: &str, parts: &[&str]) -> PathBuf {
    let name: String = model.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '-' }).take(48).collect();
    root.join(format!("{name}-{:016x}", hash(parts)))
}

fn chat_file(session: &str) -> String {
    format!("s-{session}")
}

/// Silinen sohbetin durum dosyalarını kaldırır (her modelin klasöründen).
pub fn forget(root: &Path, session: &str) {
    for d in std::fs::read_dir(root).into_iter().flatten().flatten() {
        remove(&d.path(), &chat_file(session));
    }
}

fn remove(dir: &Path, name: &str) {
    for ext in ["json", "kv", "tmp"] {
        let _ = std::fs::remove_file(dir.join(format!("{name}.{ext}")));
    }
}

/// Bir aydır kullanılmayan (ör. silinen bir modelin ya da eski bir llama.cpp sürümünün) ve sınırı aşan en eski durumları
/// siler; `keep` kalır.
fn prune(root: &Path, keep: &[PathBuf], limit: u64) {
    let mut files: Vec<(SystemTime, u64, PathBuf)> = vec![];
    for d in std::fs::read_dir(root).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let p = f.path();
            if p.extension().is_some_and(|e| e == "kv") {
                if let Ok(m) = f.metadata() {
                    files.push((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), p));
                }
            }
        }
    }
    files.sort();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (used, len, p) in files {
        let stale = used.elapsed().is_ok_and(|d| d > MAX_AGE);
        if (total <= limit && !stale) || keep.contains(&p) {
            continue;
        }
        if let (Some(dir), Some(stem)) = (p.parent(), p.file_stem()) {
            remove(dir, &stem.to_string_lossy());
            total -= len;
        }
    }
}

impl Keeper {
    /// Hazır olan sunucu için bekçi. `dir`: sunucunun `--slot-save-path` klasörü. Son günlerde durum yüklerken art arda
    /// çöktüyse `None`.
    pub fn open(root: PathBuf, dir: PathBuf, server: &str, key: Option<String>, ctx: u64, size: SizeOf) -> Option<Arc<Self>> {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut info = read_info(&dir);
        for f in std::fs::read_dir(&dir).ok()?.flatten() {
            let p = f.path();
            match p.extension().and_then(|e| e.to_str()) {
                Some("dene") => {
                    // Sunucu bu dosyayı yükledikten sonra kapandı.
                    remove(&dir, &p.file_stem().unwrap_or_default().to_string_lossy());
                    let _ = std::fs::remove_file(&p);
                    (info.crashes, info.crashed_at) = (info.crashes + 1, now);
                }
                Some("tmp") => {
                    let _ = std::fs::remove_file(&p);
                }
                _ => {}
            }
        }
        if info.crashes >= MAX_CRASHES && now.saturating_sub(info.crashed_at) > CRASH_REST {
            info.crashes = 0;
        }
        write_info(&dir, &info);
        if info.crashes >= MAX_CRASHES {
            tracing::warn!("sohbet durumu saklama bu modelde kapalı: sunucu durum yüklerken {} kez kapandı", info.crashes);
            return None;
        }
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).build().ok()?;
        Some(Arc::new(Self {
            root,
            dir,
            server: server.trim_end_matches('/').to_string(),
            key,
            http,
            slot: Arc::default(),
            size,
            ctx,
            closed: AtomicBool::new(false),
            troubles: AtomicU32::new(0),
            speed: AtomicU64::new(info.speed.to_bits()),
        }))
    }

    /// Bu isteğin baştan okunmayacak kısmı: yuvadaki, diskteki sohbet ya da temel.
    pub fn prepared(&self, want: &Want<'_>) -> Ready {
        let trail = want.trail();
        let speed = Some(f64::from_bits(self.speed.load(Ordering::Relaxed))).filter(|v| *v > 1.0);
        let (n, here) = self.slot.try_lock().map_or((0, 0), |s| match useful(&s.trail, s.tokens, s.head, &trail) {
            (n, tokens) if s.partial => (n.min(1), tokens),
            u => u,
        });
        if n > 1 && n + 2 >= trail.hashes.len() {
            return Ready { tokens: here, seated: true, speed };
        }
        let there = match self.enabled() {
            true => self.chat_side(want, &trail).map_or(0, |(_, t)| t).max(want.base_name().and_then(|b| self.side(&b)).map_or(0, |s| s.tokens)),
            false => 0,
        };
        Ready { tokens: here.max(there), seated: false, speed }
    }

    /// Sohbetin diskteki durumu ve bu isteğe yarayan token sayısı (yaramıyorsa 0).
    fn chat_side(&self, want: &Want<'_>, trail: &Trail) -> Option<(Side, u64)> {
        let s = self.side(&chat_file(want.cache.owner?))?;
        let (_, tokens) = useful(&s.trail, s.tokens, s.head, trail);
        Some((s, tokens))
    }

    /// Yuvaya oturur: sırası gelince (sunucu istekleri tek tek işler) yuvada bu isteğe yarayan durumu hazırlar.
    pub async fn enter(
        self: &Arc<Self>,
        want: &Want<'_>,
        cancel: &CancellationToken,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> Result<Seat, LlmError> {
        let mut slot = tokio::select! {
            g = Arc::clone(&self.slot).lock_owned() => g,
            _ = cancel.cancelled() => return Err(LlmError::Cancelled),
        };
        let trail = want.trail();
        let owner = want.cache.owner.map(String::from);
        if self.enabled() {
            self.prepare(&mut slot, want, &trail, cancel, on_delta).await;
            if cancel.is_cancelled() {
                return Err(LlmError::Cancelled);
            }
        }
        if slot.owner != owner {
            slot.owner = owner;
            slot.saved = 0;
        }
        Ok(Seat { keeper: Arc::clone(self), slot, trail, read: 0, finished: false })
    }

    async fn prepare(
        &self,
        slot: &mut Slot,
        want: &Want<'_>,
        trail: &Trail,
        cancel: &CancellationToken,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) {
        // Yerini başka bir sohbete bırakan sohbet saklanır. Aynı sohbetin durumu işe yaramıyorsa geçmişi değişmiştir
        // (özetlendi, eski sayfalar kısaltıldı): eskisi saklanmaz.
        if slot.owner.as_deref() != want.cache.owner {
            self.save(slot, MIN_GAIN).await;
        }
        // Yuvadaki durum isteğin yalnızca başını (ör. açılışta hazırlanan yeni sohbetin talimatlarını) kapsıyor, diskteki ise
        // sohbetin kendisini kapsıyor olabilir: hangisinden sonra daha az okunacaksa o kullanılır.
        let (n, here) = useful(&slot.trail, slot.tokens, slot.head, trail);
        let file = self.chat_side(want, trail);
        if n > 0 && file.as_ref().is_none_or(|(_, there)| *there < here + MIN_GAIN) {
            return;
        }
        *slot = Slot::default();
        if let (Some(owner), Some((s, there))) = (want.cache.owner, file) {
            let name = chat_file(owner);
            if there == 0 {
                remove(&self.dir, &name);
            } else if let Some(n) = self.restore(slot, &name).await {
                (slot.owner, slot.trail) = (Some(owner.to_string()), s.trail);
                (slot.tokens, slot.base, slot.saved, slot.head, slot.partial) = (n, s.base, n, s.head, s.partial);
                return;
            }
        }
        let Some(name) = want.base_name() else { return };
        let mut n = None;
        if self.side(&name).is_some() {
            n = self.restore(slot, &name).await;
        }
        if n.is_none() && self.enabled() {
            n = tokio::select! {
                r = self.build_base(want, &name, on_delta) => match r {
                    Ok(n) => Some(n),
                    Err(e) => {
                        self.trouble("temel hazırlanamadı", &e.to_string());
                        None
                    }
                },
                _ = cancel.cancelled() => None,
            };
        }
        (slot.tokens, slot.base) = (n.unwrap_or(0), n.unwrap_or(0));
    }

    /// Sistem isteminin sabit başını bir kez okutup saklar. İstek zaten bunu okuyacaktı: ek bekleme yalnızca kaydetmedir.
    async fn build_base(&self, want: &Want<'_>, name: &str, on_delta: &mut (dyn FnMut(Delta) + Send)) -> anyhow::Result<u64> {
        let (_, rest) = want.split().ok_or_else(|| anyhow::anyhow!("sistem mesajı bölünemedi"))?;
        let mark: String = rest.chars().take(160).collect();
        let mut body = json!({"messages": [want.messages[0], {"role": "user", "content": "."}], "chat_template_kwargs": want.kwargs});
        if !want.tools.is_empty() {
            body["tools"] = json!(want.tools);
        }
        let r = self.post("/apply-template", &body, 60).await?;
        let prompt = r["prompt"].as_str().unwrap_or_default();
        let cut = prompt.rfind(mark.trim_end()).ok_or_else(|| anyhow::anyhow!("şablonda sohbete özel kısım bulunamadı"))?;
        // Metin ortadan bölününce son sözcük farklı parçalanabilir: yalnızca bütün istemle ortak olan kısım okutulur.
        let (full, head) = (self.tokens(prompt).await?, self.tokens(&prompt[..cut]).await?);
        let n = full.iter().zip(&head).take_while(|(a, b)| a == b).count();
        if (n as u64) < MIN_GAIN {
            anyhow::bail!("ortak kısım kısa ({n} token)");
        }
        let started = Instant::now();
        let body = json!({"prompt": &head[..n], "n_predict": 0, "cache_prompt": true, "stream": true, "return_progress": true});
        let mut resp = self.request("/completion").json(&body).send().await?.error_for_status()?;
        let (mut buf, mut progress, mut done) = (Vec::new(), Progress::default(), false);
        while let Some(chunk) = resp.chunk().await? {
            buf.extend_from_slice(&chunk);
            while let Some(i) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=i).collect();
                let line = String::from_utf8_lossy(&line);
                let Some(j) = line.trim().strip_prefix("data:").and_then(|d| serde_json::from_str::<Value>(d.trim()).ok()) else { continue };
                if let Some(d) = progress.read(&j) {
                    on_delta(d);
                }
                done |= j["stop"] == true;
                if j.get("error").is_some() {
                    anyhow::bail!("{}", j["error"]);
                }
            }
        }
        if !done {
            anyhow::bail!("okuma yarıda kaldı");
        }
        let n = n as u64;
        self.store(name, &Side { trail: Trail::default(), tokens: n, base: n, head: n, partial: false }).await?;
        tracing::info!("temel hazırlandı: {n} token, {:.1} sn", started.elapsed().as_secs_f64());
        Ok(n)
    }

    /// Yuvadaki sohbeti, en az `min_gain` token kazandıracaksa saklar.
    async fn save(&self, slot: &mut Slot, min_gain: u64) {
        let Some(owner) = slot.owner.clone().filter(|_| slot.gain() >= min_gain && !slot.trail.passing && self.enabled()) else { return };
        let need = (self.size)(slot.tokens);
        let free = crate::hub::free_space(&self.dir).unwrap_or(0);
        if need > MAX_FILE || free < need + DISK_RESERVE {
            tracing::info!("sohbet durumu saklanmadı: ~{} gerekiyor, boş disk {}", crate::util::human_bytes(need), crate::util::human_bytes(free));
            slot.saved = slot.tokens; // her turda yeniden denenmesin
            return;
        }
        let name = chat_file(&owner);
        let side = Side { trail: slot.trail.clone(), tokens: slot.tokens, base: slot.base, head: slot.head, partial: slot.partial };
        match self.store(&name, &side).await {
            Ok(()) => slot.saved = slot.tokens,
            Err(e) => {
                let _ = std::fs::remove_file(self.dir.join(format!("{name}.tmp")));
                self.trouble("sohbet durumu saklanamadı", &e.to_string());
            }
        }
    }

    /// Yuvayı dosyaya yazdırır (önce geçici ada) ve eski dosyalardan yer açar.
    async fn store(&self, name: &str, side: &Side) -> anyhow::Result<()> {
        let started = Instant::now();
        let tmp = format!("{name}.tmp");
        let r = self.slot_action("save", &tmp).await?;
        let _ = std::fs::remove_file(self.dir.join(format!("{name}.json")));
        std::fs::rename(self.dir.join(&tmp), self.path(name))?;
        crate::util::write_atomic(&self.dir.join(format!("{name}.json")), &serde_json::to_vec(side)?)?;
        tracing::info!(
            "durum saklandı: {name}, {} token, {}, {:.1} sn",
            r["n_saved"],
            crate::util::human_bytes(r["n_written"].as_u64().unwrap_or(0)),
            started.elapsed().as_secs_f64()
        );
        let free = crate::hub::free_space(&self.dir).unwrap_or(0);
        prune(&self.root, &[self.path(name)], MAX_TOTAL.min(free / 5));
        Ok(())
    }

    /// Diskteki durumu yuvaya yükler; token sayısını döner. Yüklenemeyen dosya silinir.
    async fn restore(&self, slot: &mut Slot, name: &str) -> Option<u64> {
        let started = Instant::now();
        let marker = self.dir.join(format!("{name}.dene"));
        let _ = std::fs::write(&marker, b"");
        match self.slot_action("restore", &format!("{name}.kv")).await {
            Ok(r) => {
                // En son kullanılan en son silinir.
                let _ = std::fs::File::options().write(true).open(self.path(name)).and_then(|f| f.set_modified(SystemTime::now()));
                slot.marker = Some(marker);
                let n = r["n_restored"].as_u64().unwrap_or(0);
                tracing::info!("durum yüklendi: {name}, {n} token, {:.1} sn", started.elapsed().as_secs_f64());
                Some(n)
            }
            Err(e) => {
                let sent = e.downcast_ref::<reqwest::Error>();
                // İz yalnızca sunucu yüklerken koptuysa kalır; yanıt verdiyse ya da zaten kapalıysa dosya yüzünden çökmedi.
                let gone = sent.is_some_and(|e| e.is_connect());
                if gone || sent.is_none() {
                    let _ = std::fs::remove_file(&marker);
                }
                if !gone {
                    remove(&self.dir, name);
                }
                self.trouble("sohbet durumu yüklenemedi", &e.to_string());
                None
            }
        }
    }

    /// Kullanıcı ara verdiyse (çağıran bunu bilir) yuvadaki sohbeti saklar: FerIDE çökse ya da bilgisayar kapansa da sohbet
    /// baştan okunmaz. Dosyası olan sohbet yalnızca yeterince uzadıysa yeniden yazılır.
    pub async fn save_idle(&self, quiet: Duration) {
        let Ok(mut slot) = self.slot.try_lock() else { return };
        if slot.used.is_some_and(|t| t.elapsed() >= quiet) {
            let min = IDLE_GAIN.max(slot.saved / 5);
            self.save(&mut slot, min).await;
        }
    }

    /// Sunucu kapatılmadan önce: yuvadaki sohbeti saklar. Yuva meşgulse (istek kesildiyse birazdan boşalır) kısa süre beklenir.
    pub async fn close(&self) {
        let Ok(mut slot) = tokio::time::timeout(Duration::from_millis(1500), self.slot.lock()).await else {
            self.closed.store(true, Ordering::Relaxed);
            return;
        };
        if tokio::time::timeout(Duration::from_secs(12), self.save(&mut slot, MIN_GAIN)).await.is_err() {
            tracing::warn!("sohbet durumu zamanında saklanamadı");
        }
        self.closed.store(true, Ordering::Relaxed);
        if let Some(m) = slot.marker.take() {
            let _ = std::fs::remove_file(m);
        }
        *slot = Slot::default();
    }

    /// Silinen sohbet yuvadan da unutulur (yoksa yerini bırakırken yeniden saklanırdı).
    pub async fn forget(&self, session: &str) {
        let mut slot = self.slot.lock().await;
        if slot.owner.as_deref() == Some(session) {
            slot.owner = None;
        }
        remove(&self.dir, &chat_file(session));
    }

    fn enabled(&self) -> bool {
        !self.closed.load(Ordering::Relaxed) && self.troubles.load(Ordering::Relaxed) < MAX_TROUBLES
    }

    fn trouble(&self, what: &str, why: &str) {
        let n = self.troubles.fetch_add(1, Ordering::Relaxed) + 1;
        tracing::warn!("{what} ({n}/{MAX_TROUBLES}): {why}");
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.kv"))
    }

    /// Diskte bu adla, bu sunucunun bağlamına sığan bir durum varsa bilgisi.
    fn side(&self, name: &str) -> Option<Side> {
        let s: Side = serde_json::from_slice(&std::fs::read(self.dir.join(format!("{name}.json"))).ok()?).ok()?;
        (s.tokens < self.ctx && self.path(name).is_file()).then_some(s)
    }

    fn request(&self, path: &str) -> reqwest::RequestBuilder {
        let r = self.http.post(format!("{}{path}", self.server));
        match &self.key {
            Some(k) => r.bearer_auth(k),
            None => r,
        }
    }

    async fn post(&self, path: &str, body: &Value, secs: u64) -> anyhow::Result<Value> {
        let r = self.request(path).json(body).timeout(Duration::from_secs(secs)).send().await?;
        let status = r.status();
        let text = r.text().await?;
        if !status.is_success() {
            anyhow::bail!("{path}: HTTP {} {}", status.as_u16(), crate::util::truncate_end(&text, 300));
        }
        Ok(serde_json::from_str(&text)?)
    }

    async fn slot_action(&self, action: &str, file: &str) -> anyhow::Result<Value> {
        self.post(&format!("/slots/0?action={action}"), &json!({"filename": file}), 120).await
    }

    async fn tokens(&self, text: &str) -> anyhow::Result<Vec<i64>> {
        let r = self.post("/tokenize", &json!({"content": text, "add_special": true, "parse_special": true}), 60).await?;
        Ok(r["tokens"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect())
    }
}

impl Seat {
    /// İstek bitti: yuvada artık bu istek ve yanıtı var.
    pub fn finish(mut self, res: &Result<Turn, LlmError>) {
        self.finished = true;
        let trail = std::mem::take(&mut self.trail);
        let slot = &mut *self.slot;
        match res {
            Ok(t) => {
                if let Some(m) = slot.marker.take() {
                    let _ = std::fs::remove_file(m);
                    let mut info = read_info(&self.keeper.dir);
                    if info.crashes > 0 {
                        info.crashes = 0;
                        write_info(&self.keeper.dir, &info);
                    }
                }
                // Yarıda kesilen akışta (tekrar) sunucu token sayısını bildirmez.
                let prompt = t.prompt_tokens.unwrap_or(slot.tokens.max(self.read));
                slot.tokens = prompt + t.prompt_tokens.and(t.completion_tokens).unwrap_or(0);
                slot.head = prompt.saturating_sub(trail.last);
                (slot.trail, slot.partial) = (trail, false);
                let read = t.prompt_tokens.unwrap_or(0).saturating_sub(t.cached_tokens.unwrap_or(0));
                if let Some(v) = t.prompt_per_second.filter(|_| read >= 512) {
                    let old = f64::from_bits(self.keeper.speed.swap(v.to_bits(), Ordering::Relaxed));
                    if (v - old).abs() > old * 0.2 {
                        let info = Info { speed: v, ..read_info(&self.keeper.dir) };
                        write_info(&self.keeper.dir, &info);
                    }
                }
            }
            // Sunucuya ulaşılamadı ya da akış koptu: yuvada ne kaldığı bilinmiyor.
            Err(LlmError::Other(_)) => slot.clear(),
            // Durduruldu: yuvadaki, isteğin bir başıdır; aynı sohbet oradan sürer.
            Err(LlmError::Cancelled) => {
                (slot.trail, slot.partial) = (trail, true);
                slot.tokens = slot.tokens.max(self.read);
                slot.head = slot.tokens;
            }
            // Sunucu isteği hiç işlemeden reddetti: yuva değişmedi.
            Err(_) => {}
        }
        slot.used = Some(Instant::now());
    }
}

fn read_info(dir: &Path) -> Info {
    std::fs::read(dir.join("bilgi.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_info(dir: &Path, info: &Info) {
    let _ = crate::util::write_atomic(&dir.join("bilgi.json"), &serde_json::to_vec(info).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::{CompleteOptions, LlmClient, Thinking};
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Tek yuvalı, durumunu geri saramayan bir llama-server taklidi (bir karakter = bir token). Yuva ve yapılan işler dışarıdan
    /// görülür.
    #[derive(Default)]
    struct Fake {
        slot: String,
        /// Dosyadan yükleme isteği gelince bağlantıyı yanıtsız kapat (çökme).
        crash: bool,
        log: Vec<String>,
    }

    fn render(body: &Value) -> String {
        let tools = if body["tools"].is_array() { body["tools"].to_string() } else { String::new() };
        let list = body["messages"].as_array().unwrap().iter().map(|m| format!("<{}>{}\n", m["role"].as_str().unwrap(), content_text(&m["content"])));
        format!("{tools}{}{}<assistant>", body["chat_template_kwargs"], list.collect::<String>())
    }

    async fn serve(dir: PathBuf) -> (String, Arc<Mutex<Fake>>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let state = Arc::new(Mutex::new(Fake::default()));
        let st = state.clone();
        tokio::spawn(async move {
            while let Ok((mut c, _)) = l.accept().await {
                let mut buf = vec![];
                let (head, body) = loop {
                    let mut b = [0u8; 65536];
                    let n = c.read(&mut b).await.unwrap_or(0);
                    buf.extend_from_slice(&b[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some((h, _)) = text.split_once("\r\n\r\n") {
                        let len: usize = h.to_lowercase().split("content-length: ").nth(1).and_then(|x| x.lines().next()?.trim().parse().ok()).unwrap_or(0);
                        if buf.len() >= h.len() + 4 + len {
                            break (h.to_string(), serde_json::from_slice::<Value>(&buf[h.len() + 4..]).unwrap_or_default());
                        }
                    }
                    if n == 0 {
                        break Default::default();
                    }
                };
                let path = head.split(' ').nth(1).unwrap_or("").to_string();
                let answer = {
                    let s = &mut *st.lock().unwrap();
                    let file = dir.join(body["filename"].as_str().unwrap_or("yok"));
                    let event = |v: Value| format!("data: {v}\n\n");
                    match path.as_str() {
                        "/slots/0?action=save" => {
                            std::fs::write(&file, &s.slot).unwrap();
                            s.log.push(format!("kaydet {}", s.slot.chars().count()));
                            Some((200, json!({"n_saved": s.slot.chars().count(), "n_written": s.slot.len()}).to_string()))
                        }
                        "/slots/0?action=restore" if s.crash => None,
                        "/slots/0?action=restore" => match std::fs::read_to_string(&file) {
                            Ok(t) if !t.starts_with("bozuk") => {
                                s.slot = t;
                                let n = s.slot.chars().count();
                                s.log.push(format!("yükle {n}"));
                                Some((200, json!({"n_restored": n}).to_string()))
                            }
                            _ => {
                                s.slot.clear();
                                Some((400, "{}".into()))
                            }
                        },
                        "/apply-template" => Some((200, json!({"prompt": render(&body)}).to_string())),
                        "/tokenize" => Some((200, json!({"tokens": body["content"].as_str().unwrap().chars().map(|c| c as u32).collect::<Vec<_>>()}).to_string())),
                        "/completion" => {
                            s.slot = body["prompt"].as_array().unwrap().iter().map(|t| char::from_u32(t.as_u64().unwrap() as u32).unwrap()).collect();
                            s.log.push(format!("temel oku {}", s.slot.chars().count()));
                            Some((200, event(json!({"stop": true}))))
                        }
                        _ => {
                            let prompt = render(&body);
                            let cached = if prompt.starts_with(&s.slot) { s.slot.chars().count() } else { 0 };
                            let total = prompt.chars().count();
                            s.slot = format!("{prompt}tamam\n");
                            s.log.push(format!("oku {}", total - cached));
                            let out = event(json!({"choices": [{"delta": {"content": "tamam"}, "finish_reason": "stop"}],
                                "usage": {"prompt_tokens": total, "completion_tokens": 6},
                                "timings": {"cache_n": cached, "prompt_n": total - cached, "prompt_per_second": 700.0}}));
                            Some((200, out + "data: [DONE]\n\n"))
                        }
                    }
                };
                if let Some((code, text)) = answer {
                    let _ = c.write_all(format!("HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).as_bytes()).await;
                }
                let _ = c.shutdown().await;
            }
        });
        (url, state)
    }

    struct Rig {
        root: tempfile::TempDir,
        dir: PathBuf,
        url: String,
        state: Arc<Mutex<Fake>>,
        llm: LlmClient,
        keeper: Arc<Keeper>,
    }

    impl Rig {
        async fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path().join("model");
            std::fs::create_dir_all(&dir).unwrap();
            let (url, state) = serve(dir.clone()).await;
            let keeper = Keeper::open(root.path().into(), dir.clone(), &url, None, 1 << 20, Box::new(|n| n)).unwrap();
            let llm = LlmClient::new(&format!("{url}/v1"), "m", None).with_keeper(Some(keeper.clone()));
            Self { root, dir, url, state, llm, keeper }
        }
        /// Sunucu (ya da FerIDE) yeniden başladı: yuva boş, bekçi yeni.
        fn restart(&mut self) -> bool {
            self.state.lock().unwrap().slot.clear();
            let k = Keeper::open(self.root.path().into(), self.dir.clone(), &self.url, None, 1 << 20, Box::new(|n| n));
            if let Some(k) = &k {
                self.keeper = k.clone();
                self.llm = self.llm.clone().with_keeper(Some(k.clone()));
            }
            k.is_some()
        }
        async fn ask(&self, owner: Option<&str>, m: &[Value], fixed: usize) -> Turn {
            let opts = CompleteOptions { tools: &[], temperature: 0.0, max_tokens: 1, thinking: Thinking::none(), anti_repeat: 0, cache: Cache { owner, fixed } };
            self.llm.complete(m, &opts, &CancellationToken::new(), &mut |_| {}).await.unwrap()
        }
        fn log(&self) -> Vec<String> {
            std::mem::take(&mut self.state.lock().unwrap().log)
        }
    }

    /// Günlük satırı bu iş mi ve yaklaşık bu kadar token mı ("kaydet 9101" ~ kaydet, 9000)?
    fn did(line: &str, what: &str, about: usize) -> bool {
        line.rsplit_once(' ').is_some_and(|(w, n)| w == what && (about..about + 300).contains(&n.parse().unwrap()))
    }

    fn chat(system: &str, rows: &[&str]) -> Vec<Value> {
        let role = |i: usize| if i % 2 == 0 { "user" } else { "assistant" };
        let rows = rows.iter().enumerate().map(|(i, t)| json!({"role": role(i), "content": t}));
        std::iter::once(json!({"role": "system", "content": system})).chain(rows).collect()
    }

    #[tokio::test]
    async fn chats_and_the_shared_beginning_are_read_only_once() {
        let mut r = Rig::new().await;
        let fixed = "ilke ".repeat(1000);
        let sys = format!("{fixed}# Ortam: ev\n");
        let long = "uzun ".repeat(800);
        // İlk yeni sohbet: ortak baş bir kez okunur ve saklanır, sohbetin kendisi onun üstüne okunur.
        r.ask(Some("a"), &chat(&sys, &["merhaba"]), fixed.len()).await;
        let log = r.log();
        assert!(did(&log[0], "temel oku", 5000) && did(&log[1], "kaydet", 5000) && did(&log[2], "oku", 0) && log.len() == 3, "{log:?}");
        // Aynı sohbet yuvada sürer: hiçbir şey kaydedilmez ya da yüklenmez.
        r.ask(Some("a"), &chat(&sys, &["merhaba", "tamam", &long]), fixed.len()).await;
        assert_eq!(r.log().len(), 1);
        // İkinci yeni sohbet: uzayan ilk sohbet saklanır, ortak baş diskten gelir.
        r.ask(Some("b"), &chat(&format!("{fixed}# Ortam: iş\n"), &["selam"]), fixed.len()).await;
        let log = r.log();
        assert!(did(&log[0], "kaydet", 9000) && did(&log[1], "yükle", 5000) && did(&log[2], "oku", 0) && log.len() == 3, "{log:?}");
        // İlk sohbete dönüş, araya giren sahipsiz soru ve yeniden dönüş: her seferinde yalnızca yeni mesaj okunur.
        let a = ["merhaba", "tamam", &long, "tamam", "devam"];
        let t = r.ask(Some("a"), &chat(&sys, &a), fixed.len()).await;
        assert!(t.cached_tokens.unwrap() > 9000, "{t:?}");
        assert!(did(&r.log()[0], "yükle", 9000));
        r.ask(None, &chat("kısa", &["2+2?"]), 0).await;
        assert_eq!(r.log().len(), 1, "az uzayan sohbet yeniden yazılmaz");
        // Kullanıcı ara verince uzayan kısım da saklanır; FerIDE yeniden başlayınca sohbet kaldığı yerden sürer.
        let b = [&a[..], &["tamam", &long]].concat();
        r.ask(Some("a"), &chat(&sys, &b), fixed.len()).await;
        r.log();
        r.keeper.save_idle(Duration::from_secs(60)).await;
        assert!(r.log().is_empty(), "henüz ara verilmedi");
        r.keeper.save_idle(Duration::ZERO).await;
        assert!(did(&r.log()[0], "kaydet", 13_000));
        assert!(r.restart());
        let c = [&b[..], &["tamam", "son"]].concat();
        let want = chat(&sys, &c);
        let ready = |r: &Rig| r.llm.prepared(&want, &[], Thinking::none(), Cache { owner: Some("a"), fixed: fixed.len() }).unwrap();
        assert!(ready(&r).tokens > 13_000 && !ready(&r).seated);
        assert!(r.ask(Some("a"), &want, fixed.len()).await.cached_tokens.unwrap() > 13_000);
        assert!(ready(&r).seated);
        // FerIDE açılınca önce yeni sohbet hazırlanır: yuvada yalnızca talimatlar vardır. Eski sohbet yine diskten yüklenir
        // ve "zaten okunmuş" sayılmaz (yoksa uzun geçmiş baştan okunurdu).
        r.keeper.close().await;
        assert!(r.restart());
        r.ask(None, &chat(&sys, &["."]), fixed.len()).await;
        assert!(ready(&r).tokens > 13_000 && !ready(&r).seated, "{:?}", ready(&r));
        r.log();
        assert!(r.ask(Some("a"), &want, fixed.len()).await.cached_tokens.unwrap() > 13_000);
        assert!(did(&r.log()[0], "yükle", 13_000));
        // Dosyası olmayan yeni bir sohbet ise hazırlanan yuvada başlar.
        r.keeper.save_idle(Duration::ZERO).await;
        r.ask(None, &chat(&sys, &["."]), fixed.len()).await;
        let fresh = chat(&sys, &["selam"]);
        assert!(r.llm.prepared(&fresh, &[], Thinking::none(), Cache { owner: Some("yeni"), fixed: fixed.len() }).unwrap().seated);
        r.log();
        r.ask(Some("yeni"), &fresh, fixed.len()).await;
        assert_eq!(r.log().len(), 1, "yeni sohbet için yükleme yapılmaz");
        r.ask(Some("a"), &want, fixed.len()).await;
        // Geçmişi değişen (özetlenen) sohbetin eski durumu kullanılmaz ve silinir; ortak baştan başlanır.
        r.log();
        let t = r.ask(Some("a"), &chat(&sys, &["özet", "tamam", "devam"]), fixed.len()).await;
        assert!((5000..5100).contains(&t.cached_tokens.unwrap()), "{t:?}");
        assert!(!r.dir.join("s-a.kv").exists());
        // Yarıda bırakılan istekten sonra yuvadakine güvenilmez.
        let m = chat(&sys, &["yarım"]);
        let want = Want { cache: Cache { owner: Some("d"), fixed: fixed.len() }, messages: &m, tools: &[], kwargs: &json!({}) };
        drop(r.keeper.enter(&want, &CancellationToken::new(), &mut |_| {}).await.unwrap());
        assert!(r.keeper.slot.try_lock().unwrap().trail.hashes.is_empty());
        // Silinen sohbet geride bir şey bırakmaz.
        r.ask(Some("c"), &chat(&sys, &[&long]), fixed.len()).await;
        r.keeper.close().await;
        assert!(r.dir.join("s-c.kv").exists());
        forget(r.root.path(), "c");
        assert!(!r.dir.join("s-c.kv").exists() && !r.dir.join("s-c.json").exists());
    }

    #[tokio::test]
    async fn a_bad_file_never_breaks_the_chat() {
        let mut r = Rig::new().await;
        let long = "uzun ".repeat(800);
        let m = chat("kısa", &[&long]);
        r.ask(Some("a"), &m, 0).await;
        r.keeper.close().await;
        // Bozuk dosya: sunucu reddeder, sohbet baştan okunur ve dosya silinir.
        std::fs::write(r.dir.join("s-a.kv"), "bozuk").unwrap();
        assert!(r.restart());
        assert_eq!(r.ask(Some("a"), &m, 0).await.cached_tokens, Some(0));
        assert!(!r.dir.join("s-a.kv").exists());
        // Sunucu durum yüklerken iki kez çökerse özellik bir süre kapanır; dosya bir daha denenmez.
        for left in [true, false] {
            r.ask(Some("a"), &m, 0).await;
            r.keeper.close().await;
            assert!(r.dir.join("s-a.kv").exists());
            if !left {
                // Araya başarılı bir yanıt girseydi sayaç sıfırlanırdı; bu kez girmedi.
                let info = Info { crashes: 1, crashed_at: u64::MAX / 2, speed: 0.0 };
                write_info(&r.dir, &info);
            }
            assert!(r.restart());
            r.state.lock().unwrap().crash = true;
            r.ask(Some("a"), &m, 0).await;
            r.state.lock().unwrap().crash = false;
            assert!(!r.dir.join("s-a.kv").exists());
            // Çökme: iz dosyası kalır (gerçekte süreç kapanır, yanıt hiç gelmez).
            std::fs::write(r.dir.join("s-a.dene"), "").unwrap();
            assert_eq!(r.restart(), left);
        }
    }

    #[test]
    fn oldest_states_are_removed_first() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        std::fs::create_dir_all(&dir).unwrap();
        for (i, n) in ["temel-1", "s-eski", "s-yeni"].iter().enumerate() {
            std::fs::write(dir.join(format!("{n}.kv")), vec![0u8; 100]).unwrap();
            std::fs::write(dir.join(format!("{n}.json")), "{}").unwrap();
            let t = SystemTime::now() - Duration::from_secs(1000 - i as u64 * 100);
            std::fs::File::options().write(true).open(dir.join(format!("{n}.kv"))).unwrap().set_modified(t).unwrap();
        }
        prune(root.path(), &[dir.join("temel-1.kv")], 250);
        assert!(dir.join("temel-1.kv").exists() && !dir.join("s-eski.kv").exists() && !dir.join("s-eski.json").exists() && dir.join("s-yeni.kv").exists());
    }

    /// Gerçek sunucuyla: `FERIDE_TEST_SERVER`, `FERIDE_TEST_KEY`, `FERIDE_TEST_KV` (sunucunun `--slot-save-path` klasörü).
    #[tokio::test]
    #[ignore]
    async fn real_server() {
        let var = |k: &str| std::env::var(k).unwrap();
        let dir = PathBuf::from(var("FERIDE_TEST_KV"));
        let open = || Keeper::open(dir.parent().unwrap().into(), dir.clone(), &var("FERIDE_TEST_SERVER"), Some(var("FERIDE_TEST_KEY")), 32768, Box::new(|n| n * 1000)).unwrap();
        let client = |k: &Arc<Keeper>| LlmClient::new(&format!("{}/v1", var("FERIDE_TEST_SERVER")), "m", Some(var("FERIDE_TEST_KEY"))).with_keeper(Some(k.clone()));
        let words = |n: usize| (0..n).map(|i| format!("kelime{i} ")).collect::<String>();
        let fixed = format!("Sen bir asistansın. {}\n\n", words(700));
        let tools = vec![json!({"type": "function", "function": {"name": "oku", "description": "Dosya okur", "parameters": {"type": "object", "properties": {"yol": {"type": "string"}}}}})];
        let ask = |l: LlmClient, owner: Option<&'static str>, m: Vec<Value>, fixed: usize| {
            let tools = tools.clone();
            async move {
                let opts = CompleteOptions { tools: &tools, temperature: 0.0, max_tokens: 6, thinking: Thinking::none(), anti_repeat: 0, cache: Cache { owner, fixed } };
                let t = Instant::now();
                let r = l.complete(&m, &opts, &CancellationToken::new(), &mut |_| {}).await.unwrap();
                let (p, c) = (r.prompt_tokens.unwrap(), r.cached_tokens.unwrap());
                println!("{owner:?}: {p} token, {c} hazır, {} okundu, {:.2} sn", p - c, t.elapsed().as_secs_f64());
                (p, c, r.content)
            }
        };
        let k = open();
        let l = client(&k);
        let sys = format!("{fixed}# Ortam\n- ev\n");
        let (p, c, _) = ask(l.clone(), Some("a"), chat(&sys, &["merhaba"]), fixed.len()).await;
        assert!(p - c < 200, "ilk sohbet temelin üstünde okunmalı");
        let long = words(1500);
        let (p, c, said) = ask(l.clone(), Some("a"), chat(&sys, &["merhaba", "selam", &long]), fixed.len()).await;
        assert!(c > 2000 && p > 5000);
        let (p, c, _) = ask(l.clone(), Some("b"), chat(&format!("{fixed}# Ortam\n- iş\n"), &["selam"]), fixed.len()).await;
        assert!(p - c < 200, "ikinci sohbet temeli diskten almalı");
        let (p, c, _) = ask(l.clone(), None, chat("Kısa yanıt ver.", &["2+2?"]), 0).await;
        assert!(p < 300 && c < 100);
        let back = chat(&sys, &["merhaba", "selam", &long, &said, "devam et"]);
        let (p, c, _) = ask(l.clone(), Some("a"), back.clone(), fixed.len()).await;
        assert!(p - c < 100, "sohbete dönüşte yalnızca yeni mesaj okunmalı");
        // Kullanıcı yazmadan yapılan hazırlık: gerçek mesaj yalnızca kendisi kadar okunur.
        ask(l.clone(), None, chat(&sys, &["."]), fixed.len()).await;
        let (p, c, _) = ask(l.clone(), Some("yeni"), chat(&sys, &["bugün hava nasıl?"]), fixed.len()).await;
        assert!(p - c < 60, "hazırlanan yeni sohbet");
        k.close().await;
        // Yeniden başlayan FerIDE.
        let k = open();
        let l = client(&k);
        assert!(l.prepared(&back, &tools, Thinking::none(), Cache { owner: Some("a"), fixed: fixed.len() }).unwrap().tokens > 5000);
        let (p, c, _) = ask(l.clone(), None, chat("Başka bir iş.", &["?"]), 0).await;
        assert!(c < 100 && p < 300);
        let (p, c, _) = ask(l.clone(), Some("a"), back, fixed.len()).await;
        assert!(p - c < 100, "yeniden başlayınca sohbet diskten gelmeli");
    }
}
