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
//! Hangi durumun bir isteğe yaradığını mesajların özetleri ([`Trail`]) söyler. Yinelemeli (Qwen 3.5+) ve kayan pencereli
//! (Gemma) modeller okuduklarını istenen bir noktaya geri saramaz; sunucu yalnızca birkaç kontrol noktasına dönebilir
//! ([`Rewind`]). Sohbet son noktadan öncesinde değişirse tamamı baştan okunur: uzun sohbette dakikalar. Bu yüzden sohbetin
//! modele gitmiş kısmı hiçbir zaman değiştirilmez (bkz. `agent::context`).
//!
//! Diske yazmada ya da yüklemede sorun olursa (dosya bozuk, disk dolu, sunucu desteklemiyor) yalnızca disk bırakılır; yuvada
//! ne olduğu izlenmeye devam eder, çünkü uzun sohbetin baştan okunmasını önleyen kısaltma buna dayanır.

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
/// Sunucunun istemin sonuna bu kadar token kala koyduğu ek kontrol noktası (`-ub` + 4).
const NEAR_END: u64 = 2052;
/// Bütün durum dosyalarının toplamı en çok bu kadar (ve boş diskin beşte biri).
const MAX_TOTAL: u64 = 12 * GIB;
/// Bundan büyük bir durum saklanmaz (yoğun bir modelde çok uzun sohbet).
const MAX_FILE: u64 = 6 * GIB;
/// Diskte her zaman boş bırakılan yer.
const DISK_RESERVE: u64 = 8 * GIB;
/// Art arda bu kadar sorunda (kaydetme ya da yükleme) bu sunucu için bırakılır.
const MAX_TROUBLES: u32 = 3;
/// Yüklenen durumla sunucu art arda bu kadar kez çökerse diskten yükleme `CRASH_REST` süresince (sn) bırakılır.
const MAX_CRASHES: u32 = 2;
const CRASH_REST: u64 = 24 * 3600;
/// Yüklendikten sonra işe yaradığı bu kadar kez görülemeyen dosya (FerIDE o sırada kapandı) bir daha denenmez.
const MAX_TRIES: u32 = 2;
/// Bu kadar süre kullanılmayan durum silinir.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
/// Kapanırken durumun yazılması en çok bu kadar beklenir (ölçülen: 2,2 GB için 5–13 sn).
const CLOSE_WAIT: Duration = Duration::from_secs(20);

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

/// Sunucu okuduğu metnin hangi noktalarına geri dönebilir?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rewind {
    /// Her noktasına (tam dikkatli model).
    Anywhere,
    /// Yalnızca kontrol noktalarına; sunucu son bu kadarını tutar (yinelemeli ve kayan pencereli modeller).
    Points(usize),
}

/// Sunucunun dönebildiği yer: ilk `n` özetin (bkz. [`Trail`]) bittiği nokta ve oraya kadarki yaklaşık token sayısı.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Point {
    n: usize,
    tokens: u64,
    /// Nokta `n`. özetin sonunda değil içindedir.
    #[serde(default)]
    mid: bool,
}

/// Bir durumun hangi mesajlardan oluştuğu: araçlar + şablon ayarları, ardından her mesajın özeti.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Trail {
    hashes: Vec<u64>,
    /// Özetlerin yaklaşık uzunluğu (karakter): bir mesajın başına kadarki token sayısı bunlardan kestirilir.
    #[serde(default)]
    lens: Vec<u32>,
    /// Kontrol noktaları, eskiden yeniye.
    #[serde(default)]
    points: Vec<Point>,
    /// Son mesaj kullanıcının mı? Sunucu son kullanıcı mesajının başına bir kontrol noktası koyar.
    #[serde(skip)]
    user_end: bool,
}

impl Trail {
    /// İki isteğin baştan kaç özeti aynı?
    fn same(&self, other: &Trail) -> usize {
        self.hashes.iter().zip(&other.hashes).take_while(|(a, b)| a == b).count()
    }

    /// `prompt` tokenlık istemin ilk `n` özeti yaklaşık kaç token?
    fn at(&self, n: usize, prompt: u64) -> u64 {
        let sum = |l: &[u32]| l.iter().map(|x| *x as u64).sum::<u64>();
        prompt * sum(&self.lens[..n.min(self.lens.len())]) / sum(&self.lens).max(1)
    }
}

impl Want<'_> {
    fn seed(&self) -> u64 {
        hash(&[&tools_hash(self.tools).to_string(), &self.kwargs.to_string()])
    }

    fn trail(&self) -> Trail {
        let (mut hashes, mut lens) = (vec![self.seed()], vec![self.tools.iter().map(|t| t.to_string().len()).sum::<usize>() as u32]);
        for m in self.messages {
            hashes.push(hash(&[&m.to_string()]));
            // Görselin kendisi değil modele giden boyu sayılır (yaklaşık 800 token).
            let images = m["content"].as_array().map_or(0, |a| a.iter().filter(|p| p["type"] != "text").count());
            let calls = m["tool_calls"].as_array().map_or(0, |c| c.iter().map(|c| c.to_string().len()).sum());
            lens.push((content_text(&m["content"]).len() + calls + images * 2400 + 36) as u32);
        }
        Trail { hashes, lens, points: vec![], user_end: self.messages.last().is_some_and(|m| m["role"] == "user") }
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

/// Okunmuş bir sohbet: yuvadaki ya da diskteki durum.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct State {
    trail: Trail,
    /// Durumdaki token sayısı; `base`i temelden zaten geri alınabilir.
    tokens: u64,
    base: u64,
    /// Son isteğin istemi (token).
    #[serde(default)]
    prompt: u64,
    /// Okuma yarıda durduruldu: durumda isteğin yalnızca ilk `tokens` tokenı var.
    #[serde(default)]
    partial: bool,
}

impl State {
    /// Bu durumun `want` isteğine yarayan kısmı: tamamı okunmuş özetlerin ve tokenların sayısı. (0, 0): yaramaz, sunucu her
    /// şeyi baştan okur.
    fn reach(&self, want: &Trail, rewind: Rewind) -> (usize, u64) {
        let same = self.trail.same(want);
        if same < 2 {
            return (0, 0); // araçlar ya da sistem istemi farklı
        }
        // Yarıda kalmış okumadaki her şey isteğin başıysa sunucu geri dönmeden oradan sürer.
        if self.partial && (same == self.trail.hashes.len() || self.trail.at(same, self.prompt) >= self.tokens) {
            let whole = (1..=same).rev().find(|n| self.trail.at(*n, self.prompt) <= self.tokens);
            return (whole.unwrap_or(1), self.tokens);
        }
        match rewind {
            Rewind::Anywhere => (same, self.trail.at(same, self.prompt).min(self.tokens)),
            Rewind::Points(_) => {
                self.trail.points.iter().rev().find(|p| p.n <= same).map_or((0, 0), |p| (p.n - usize::from(p.mid), p.tokens))
            }
        }
    }

    /// Sunucu `trail` isteğini `upto`ya kadar okudu: istemin tamamı `prompt` token, `cached` tokenı hazırdı. Kontrol noktaları
    /// güncellenir.
    fn read(&mut self, mut trail: Trail, prompt: u64, cached: Option<u64>, upto: u64, rewind: Rewind) {
        if let Rewind::Points(keep) = rewind {
            let (same, n) = (self.trail.same(&trail), trail.hashes.len());
            // Sunucu, döndüğü yerden sonraki noktaları siler. Noktaların yeri yaklaşık bilinir: küçük bir pay bırakılır.
            let back = cached.unwrap_or(u64::MAX);
            let slack = 64 + back / 100;
            let mut points: Vec<Point> = std::mem::take(&mut self.trail.points);
            points.retain(|p| p.n <= same && p.tokens <= back.saturating_add(slack));
            // Okudukça koyduğu noktalar: son kullanıcı mesajının başı, uzun okumada istemin sonuna yakın bir yer ve sonu.
            let back = cached.unwrap_or(0);
            let start = Point { n: n - 1, tokens: trail.at(n - 1, prompt), mid: false };
            let near = prompt.saturating_sub(NEAR_END);
            let holder = (1..n).find(|k| trail.at(*k, prompt) >= near).unwrap_or(n);
            let made = [
                (start, trail.user_end && n > 2 && start.tokens + slack >= back),
                (Point { n: holder, tokens: near, mid: true }, near > back),
                (Point { n, tokens: prompt, mid: false }, true),
            ];
            for (p, _) in made.iter().filter(|(p, made)| *made && (upto >= prompt || p.tokens + 64 < upto)) {
                points.retain(|q| (q.n, q.mid) != (p.n, p.mid));
                points.push(*p);
            }
            points.sort_by_key(|p| (p.n, !p.mid));
            points.drain(..points.len().saturating_sub(keep));
            trail.points = points;
        }
        (self.trail, self.prompt, self.partial) = (trail, prompt, upto < prompt);
    }
}

/// Sunucunun tek yuvasında şu an ne var?
#[derive(Default)]
struct Slot {
    owner: Option<String>,
    state: State,
    /// Sahibinin diskteki dosyasından geri alınabilen token.
    saved: u64,
    used: Option<Instant>,
}

impl Slot {
    /// Şimdi kaydedilse baştan okunmaktan kurtulacak token.
    fn gain(&self) -> u64 {
        self.state.tokens.saturating_sub(self.saved.max(self.state.base))
    }
}

/// Bir isteğin ne kadarı baştan okunmayacak (bkz. [`Keeper::prepared`])?
#[derive(Clone, Copy, Debug, Default)]
pub struct Ready {
    /// Yuvada ya da diskte hazır token ve bütünüyle okunmuş mesaj sayısı (baştan).
    pub tokens: u64,
    pub messages: usize,
    /// Sohbetin tamamı şu an yuvada: yalnızca son yanıt ve yeni mesaj okunacak.
    pub seated: bool,
    /// Sunucunun ölçülen okuma hızı (token/sn).
    pub speed: Option<f64>,
}

/// Bir süredir kullanılmayan yuva (bkz. [`Keeper::idle`]).
pub struct Idle {
    /// Yuvadaki sohbet; geçici bir işse `None`.
    pub chat: Option<String>,
    pub tokens: u64,
    /// Son isteğin bittiği an.
    pub since: Instant,
}

/// Model klasöründeki kayıt (`bilgi.json`).
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Info {
    /// Yüklenen bir durumla art arda kaç kez çökme oldu ve sonuncusu ne zaman (Unix, sn)? Eski sürümler bunu `crashes` adıyla
    /// ve yanlış sayıyordu (FerIDE'nin kapanması da çökme sayılıyor, özellik bir hafta kapanıyordu): o alan okunmaz.
    failed: u32,
    failed_at: u64,
    /// Ölçülen okuma hızı (token/sn).
    speed: f64,
}

/// Token sayısına göre durum dosyasının boyut tahmini (bayt).
pub type SizeOf = Box<dyn Fn(u64) -> u64 + Send + Sync>;

/// Çalışan bir llama-server'ın durum bekçisi. Sunucuya giden bütün istekler [`Keeper::enter`]'dan geçer.
pub struct Keeper {
    root: PathBuf,
    /// Sunucunun `--slot-save-path` klasörü. `None`: sunucu durum saklamıyor; yuva yine izlenir.
    dir: Option<PathBuf>,
    server: String,
    key: Option<String>,
    http: reqwest::Client,
    slot: Arc<tokio::sync::Mutex<Slot>>,
    /// Yuvadaki durumun kopyası: yuva kilitliyken (ör. durum diske yazılırken) de bilinsin. İstek sürerken `None`.
    shown: std::sync::Mutex<Option<State>>,
    /// Yüklenen ama sunucunun henüz üstüne bir şey okumadığı durumun adı (bkz. [`Keeper::restore`]).
    trial: std::sync::Mutex<Option<String>>,
    size: SizeOf,
    ctx: u64,
    rewind: Rewind,
    /// Yüklenen durumlarla art arda çöküldü: diskten bir süre yükleme yapılmaz.
    resting: AtomicBool,
    /// Sunucu kapatıldı: elinde eski istemci kalan işler dosyalara dokunmaz.
    closed: AtomicBool,
    troubles: AtomicU32,
    speed: AtomicU64,
}

/// Yuvada oturan istek; bitince [`Seat::finish`] yuvada ne kaldığını yazar.
pub struct Seat {
    keeper: Arc<Keeper>,
    slot: tokio::sync::OwnedMutexGuard<Slot>,
    owner: Option<String>,
    trail: Trail,
    /// Sunucunun bu istekten okuduğu token (ilerleme bildiriminden): yarıda durdurulan istekte yuvada bu kadarı kalır.
    read: u64,
    /// İstemin tamamı ve hazır bulunan başı (token).
    total: u64,
    cached: u64,
    /// İstem bütünüyle okundu, yanıt yazılıyor.
    began: bool,
    /// Yuvada bu isteğe yaradığı düşünülen token (sunucunun gerçekte bulduğuyla karşılaştırılır).
    hoped: u64,
    finished: bool,
}

impl Drop for Seat {
    /// İstek sonucu beklenmeden bırakıldı (görev iptal edildi): yuvada ne kaldığı bilinmiyor.
    fn drop(&mut self) {
        if !self.finished {
            *self.slot = Slot::default();
            self.keeper.show(&self.slot);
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

fn unix_now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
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
    /// Hazır olan sunucu için bekçi. `dir`: sunucunun `--slot-save-path` klasörü (yoksa durum saklanmaz, yalnızca yuva
    /// izlenir).
    pub fn open(root: PathBuf, dir: Option<PathBuf>, server: &str, key: Option<String>, ctx: u64, rewind: Rewind, size: SizeOf) -> Arc<Self> {
        let info = dir.as_deref().map(read_info).unwrap_or_default();
        let resting = info.failed >= MAX_CRASHES && unix_now().saturating_sub(info.failed_at) < CRASH_REST;
        if resting {
            tracing::warn!("sohbet durumu bir süre diskten yüklenmeyecek: sunucu yüklenen durumla {} kez kapandı", info.failed);
        }
        // Yarım kalmış yazmalar ve dosyası silinmiş durumların izleri.
        for f in dir.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
            let p = f.path();
            let ext = p.extension().unwrap_or_default();
            if ext == "tmp" || (ext == "dene" && !p.with_extension("kv").is_file()) {
                let _ = std::fs::remove_file(p);
            }
        }
        Arc::new(Self {
            root,
            dir,
            server: server.trim_end_matches('/').to_string(),
            key,
            http: reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).build().unwrap_or_default(),
            slot: Arc::default(),
            shown: std::sync::Mutex::new(Some(State::default())),
            trial: Default::default(),
            size,
            ctx,
            rewind,
            resting: AtomicBool::new(resting),
            closed: AtomicBool::new(false),
            troubles: AtomicU32::new(0),
            speed: AtomicU64::new(info.speed.to_bits()),
        })
    }

    /// Bu isteğin baştan okunmayacak kısmı: yuvadaki, diskteki sohbet ya da temel.
    pub fn prepared(&self, want: &Want<'_>) -> Ready {
        let (trail, speed) = (want.trail(), self.speed());
        let (partial, (n, here)) = {
            let s = self.shown.lock().unwrap();
            s.as_ref().map_or((false, (0, 0)), |s| (s.partial, s.reach(&trail, self.rewind)))
        };
        let ready = |(n, tokens): (usize, u64), seated| Ready { tokens, messages: n.saturating_sub(1), seated, speed };
        if !partial && n > 1 && n + 2 >= trail.hashes.len() {
            return ready((n, here), true);
        }
        let mut best = (n, here);
        if self.disk() {
            let base = want.base_name().and_then(|b| self.side(&b)).map(|s| (1, s.tokens));
            for there in self.chat_side(want, &trail).map(|(_, r)| r).into_iter().chain(base) {
                best = if there.1 > best.1 { there } else { best };
            }
        }
        ready(best, false)
    }

    /// Süren istek (ör. az önce kesilen hazırlık) yuvadan kalkana kadar kısa süre bekler: yuvada ne kaldığı ancak o zaman
    /// bilinir. Bilinmeden sorulursa okunmuş sohbet okunmamış sanılırdı.
    pub async fn settle(&self) {
        let until = Instant::now() + Duration::from_secs(2);
        while self.shown.lock().unwrap().is_none() && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }

    /// Yuva en az `quiet` süredir kullanılmıyorsa içindeki.
    pub fn idle(&self, quiet: Duration) -> Option<Idle> {
        let slot = self.slot.try_lock().ok()?;
        let since = slot.used.filter(|t| t.elapsed() >= quiet)?;
        Some(Idle { chat: slot.owner.clone(), tokens: slot.state.tokens, since })
    }

    /// Sunucunun ölçülen okuma hızı (token/sn).
    pub fn speed(&self) -> Option<f64> {
        Some(f64::from_bits(self.speed.load(Ordering::Relaxed))).filter(|v| *v > 1.0)
    }

    /// Bu kadar tokenlık bir sohbet diske saklanabilir mi (model yeniden yüklenince oradan sürebilir mi)?
    pub fn can_keep(&self, tokens: u64) -> bool {
        self.disk() && self.room_for(tokens).is_ok()
    }

    /// Dosya için yer var mı? Yoksa gereken ve boş yer.
    fn room_for(&self, tokens: u64) -> Result<(), (u64, u64)> {
        let need = (self.size)(tokens);
        let free = self.dir.as_deref().and_then(crate::hub::free_space).unwrap_or(0);
        if need > MAX_FILE || free < need + DISK_RESERVE {
            return Err((need, free));
        }
        Ok(())
    }

    /// Sohbetin diskteki durumu ve bu isteğe yarayan kısmı (bkz. [`State::reach`]).
    fn chat_side(&self, want: &Want<'_>, trail: &Trail) -> Option<(State, (usize, u64))> {
        let s = self.side(&chat_file(want.cache.owner?))?;
        let reach = s.reach(trail, self.rewind);
        Some((s, reach))
    }

    /// Yuvadaki durumu yuvayı kilitlemeden bakanlara gösterir (bkz. `shown`).
    fn show(&self, slot: &Slot) {
        *self.shown.lock().unwrap() = Some(slot.state.clone());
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
        let hoped = self.prepare(&mut slot, want, &trail, cancel, on_delta).await;
        if cancel.is_cancelled() {
            self.show(&slot);
            return Err(LlmError::Cancelled);
        }
        *self.shown.lock().unwrap() = None;
        let owner = want.cache.owner.map(String::from);
        Ok(Seat { keeper: Arc::clone(self), slot, owner, trail, read: 0, total: 0, cached: 0, began: false, hoped, finished: false })
    }

    /// Yuvada bu istek için hazır olan token sayısını döner.
    async fn prepare(
        &self,
        slot: &mut Slot,
        want: &Want<'_>,
        trail: &Trail,
        cancel: &CancellationToken,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> u64 {
        // Yerini başka bir sohbete bırakan sohbet saklanır. Aynı sohbetin durumu işe yaramıyorsa geçmişi değişmiştir
        // (özetlendi): eskisi saklanmaz.
        if slot.owner.as_deref() != want.cache.owner {
            self.save(slot, MIN_GAIN).await;
        }
        // Yuvadaki durum isteğin yalnızca başını (ör. açılışta hazırlanan yeni sohbetin talimatlarını) kapsıyor, diskteki ise
        // sohbetin kendisini kapsıyor olabilir: hangisinden sonra daha az okunacaksa o kullanılır.
        let (n, here) = slot.state.reach(trail, self.rewind);
        let file = self.disk().then(|| self.chat_side(want, trail)).flatten();
        let there = file.as_ref().map_or(0, |(_, r)| r.1);
        if want.cache.owner.is_some() && slot.owner.as_deref() == want.cache.owner {
            self.note_change(&slot.state, want, trail, here.max(there));
        }
        if (n > 0 && there < here + MIN_GAIN) || !self.disk() {
            // Dosyanın yalnızca bu isteğe yarayan kısmı kazançtır: kısaltılan sohbet yeniden saklanır.
            slot.saved = slot.saved.min(there);
            return here;
        }
        *slot = Slot::default();
        if let (Some(owner), Some((state, _))) = (want.cache.owner, file) {
            let name = chat_file(owner);
            if there == 0 {
                self.remove(&name);
            } else if let Some(n) = self.restore(&name).await {
                (slot.owner, slot.saved) = (Some(owner.to_string()), n);
                slot.state = State { tokens: n, ..state };
                return there;
            }
        }
        let Some(name) = want.base_name() else { return 0 };
        let mut n = None;
        if self.side(&name).is_some() {
            n = self.restore(&name).await;
        }
        if n.is_none() && self.disk() {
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
        let n = n.unwrap_or(0);
        slot.state = State { tokens: n, base: n, ..Default::default() };
        n
    }

    /// Sohbetin modele gitmiş kısmı değiştiyse günlüğe yazar: uzun sohbetin baştan okunmasının nedeni budur ve sıkıştırma
    /// dışında olmamalıdır.
    fn note_change(&self, old: &State, want: &Want<'_>, trail: &Trail, ready: u64) {
        let (same, len) = (old.trail.same(trail), old.trail.hashes.len());
        let lost = old.tokens.saturating_sub(ready);
        if same + 1 >= len || lost < 8000 {
            return;
        }
        let what = match same {
            0 => "araç tanımları ya da düşünme ayarı".to_string(),
            n => {
                let m = &want.messages[(n - 1).min(want.messages.len() - 1)];
                format!("{n}/{len}. ileti ({} {})", m["role"].as_str().unwrap_or("?"), m["name"].as_str().unwrap_or(""))
            }
        };
        tracing::warn!("sohbetin okunmuş kısmı değişti: {what}; ~{lost} tokenlık okuma geçersiz");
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
        self.store(name, &State { tokens: n, base: n, prompt: n, ..Default::default() }).await?;
        tracing::info!("temel hazırlandı: {n} token, {:.1} sn", started.elapsed().as_secs_f64());
        Ok(n)
    }

    /// Yuvadaki sohbeti, en az `min_gain` token kazandıracaksa saklar.
    async fn save(&self, slot: &mut Slot, min_gain: u64) {
        let Some(owner) = slot.owner.clone().filter(|_| slot.gain() >= min_gain && self.disk()) else { return };
        if let Err((need, free)) = self.room_for(slot.state.tokens) {
            tracing::info!("sohbet durumu saklanmadı: ~{} gerekiyor, boş disk {}", crate::util::human_bytes(need), crate::util::human_bytes(free));
            slot.saved = slot.state.tokens; // her turda yeniden denenmesin
            return;
        }
        let name = chat_file(&owner);
        match self.store(&name, &slot.state).await {
            Ok(()) => slot.saved = slot.state.tokens,
            Err(e) => {
                let _ = std::fs::remove_file(self.path(&name, "tmp"));
                self.trouble("sohbet durumu saklanamadı", &e.to_string());
            }
        }
    }

    /// Yuvayı dosyaya yazdırır (önce geçici ada) ve eski dosyalardan yer açar.
    async fn store(&self, name: &str, state: &State) -> anyhow::Result<()> {
        let started = Instant::now();
        let r = self.slot_action("save", &format!("{name}.tmp")).await?;
        let _ = std::fs::remove_file(self.path(name, "json"));
        let file = self.path(name, "kv");
        std::fs::rename(self.path(name, "tmp"), &file)?;
        crate::util::write_atomic(&self.path(name, "json"), &serde_json::to_vec(state)?)?;
        self.troubles.store(0, Ordering::Relaxed);
        tracing::info!(
            "durum saklandı: {name}, {} token, {}, {:.1} sn",
            r["n_saved"],
            crate::util::human_bytes(r["n_written"].as_u64().unwrap_or(0)),
            started.elapsed().as_secs_f64()
        );
        let free = file.parent().and_then(crate::hub::free_space).unwrap_or(0);
        prune(&self.root, &[file], MAX_TOTAL.min(free / 5));
        Ok(())
    }

    /// Diskteki durumu yuvaya yükler; token sayısını döner. Yüklenemeyen dosya silinir.
    ///
    /// Yanına bir iz (`.dene`, içinde deneme sayısı) bırakılır ve sunucu o durumla bir şey okuyunca silinir. Sunucu arada
    /// çökerse suçlu bu dosyadır ([`Keeper::crashed`]). FerIDE arada kapanırsa iz kalır, bu çökme sayılmaz; dosya bir kez
    /// daha denenir, yine kalırsa silinir (yüklenmesi bilgisayarı donduruyor olabilir).
    async fn restore(&self, name: &str) -> Option<u64> {
        let started = Instant::now();
        self.passed();
        let marker = self.path(name, "dene");
        let tries = std::fs::read_to_string(&marker).map_or(0, |s| s.trim().parse().unwrap_or(1));
        if tries >= MAX_TRIES {
            tracing::warn!("{name} {tries} kez yüklendi ama işe yaradığı görülmedi; silindi");
            self.remove(name);
            let _ = std::fs::remove_file(&marker);
            return None;
        }
        let _ = std::fs::write(&marker, (tries + 1).to_string());
        *self.trial.lock().unwrap() = Some(name.to_string());
        match self.slot_action("restore", &format!("{name}.kv")).await {
            Ok(r) => {
                // En son kullanılan en son silinir.
                let _ = std::fs::File::options().write(true).open(self.path(name, "kv")).and_then(|f| f.set_modified(SystemTime::now()));
                self.troubles.store(0, Ordering::Relaxed);
                let n = r["n_restored"].as_u64().unwrap_or(0);
                tracing::info!("durum yüklendi: {name}, {n} token, {:.1} sn", started.elapsed().as_secs_f64());
                Some(n)
            }
            Err(e) => {
                // Bağlantı yükleme sırasında koptuysa iz kalır: sunucu çöktüyse `crashed` onu görür. Sunucuya hiç
                // ulaşılamadıysa dosyanın suçu yoktur.
                let sent = e.downcast_ref::<reqwest::Error>();
                let gone = sent.is_some_and(|e| e.is_connect());
                if gone || sent.is_none_or(|e| e.is_timeout()) {
                    self.passed();
                }
                if !gone {
                    self.remove(name);
                }
                self.trouble("sohbet durumu yüklenemedi", &e.to_string());
                None
            }
        }
    }

    /// Yüklenen durum sunucuyu çökertmedi: iz silinir. Dönüş: denenen bir durum var mıydı?
    fn passed(&self) -> bool {
        let name = self.trial.lock().unwrap().take();
        if let Some(n) = &name {
            let _ = std::fs::remove_file(self.path(n, "dene"));
        }
        name.is_some()
    }

    /// Sunucu beklenmedik biçimde kapandı. Az önce bir durum yüklendiyse ve sunucu onunla henüz bir şey okumadıysa suçlu
    /// odur: silinir. Art arda ikinci kezse diskten yükleme bir gün bırakılır (sohbetler yine izlenir ve kısaltılır).
    pub fn crashed(&self) {
        self.closed.store(true, Ordering::Relaxed);
        let name = self.trial.lock().unwrap().clone();
        let (Some(name), Some(dir)) = (name, &self.dir) else { return };
        self.passed();
        self.remove(&name);
        tracing::warn!("sunucu {name} yüklendikten sonra kapandı; dosya silindi");
        let info = read_info(dir);
        write_info(dir, &Info { failed: info.failed + 1, failed_at: unix_now(), ..info });
    }

    /// Kullanıcı ara verdiyse (çağıran bunu bilir) yuvadaki sohbeti saklar: FerIDE çökse ya da bilgisayar kapansa da sohbet
    /// baştan okunmaz. Dosyası olan sohbet yalnızca yeterince uzadıysa yeniden yazılır.
    pub async fn save_idle(&self, quiet: Duration) {
        let Ok(mut slot) = self.slot.try_lock() else { return };
        if slot.used.is_some_and(|t| t.elapsed() >= quiet) {
            let min = IDLE_GAIN.max(slot.saved / 10);
            self.save(&mut slot, min).await;
        }
    }

    /// Sunucu kapatılmadan önce: yuvadaki sohbeti saklar. Yuva meşgulse (istek kesildiyse birazdan boşalır) kısa süre beklenir.
    pub async fn close(&self) {
        if let Ok(mut slot) = tokio::time::timeout(Duration::from_millis(1500), self.slot.lock()).await {
            if tokio::time::timeout(CLOSE_WAIT, self.save(&mut slot, MIN_GAIN)).await.is_err() {
                tracing::warn!("sohbet durumu zamanında saklanamadı");
            }
            *slot = Slot::default();
        }
        self.closed.store(true, Ordering::Relaxed);
        *self.shown.lock().unwrap() = Some(State::default());
        self.passed(); // sunucuyu FerIDE kapatıyor
    }

    /// Silinen sohbet yuvadan da unutulur (yoksa yerini bırakırken yeniden saklanırdı).
    pub async fn forget(&self, session: &str) {
        let mut slot = self.slot.lock().await;
        if slot.owner.as_deref() == Some(session) {
            slot.owner = None;
        }
        self.remove(&chat_file(session));
    }

    /// Durumlar diske yazılıp oradan yüklenebilir mi?
    fn disk(&self) -> bool {
        self.dir.is_some()
            && !self.closed.load(Ordering::Relaxed)
            && !self.resting.load(Ordering::Relaxed)
            && self.troubles.load(Ordering::Relaxed) < MAX_TROUBLES
    }

    fn remove(&self, name: &str) {
        if let Some(d) = &self.dir {
            remove(d, name);
        }
    }

    fn trouble(&self, what: &str, why: &str) {
        let n = self.troubles.fetch_add(1, Ordering::Relaxed) + 1;
        tracing::warn!("{what} ({n}/{MAX_TROUBLES}): {why}");
    }

    fn path(&self, name: &str, ext: &str) -> PathBuf {
        self.dir.as_deref().unwrap_or(Path::new("")).join(format!("{name}.{ext}"))
    }

    /// Diskte bu adla, bu sunucunun bağlamına sığan bir durum varsa bilgisi.
    fn side(&self, name: &str) -> Option<State> {
        let v: Value = serde_json::from_slice(&std::fs::read(self.path(name, "json")).ok()?).ok()?;
        let mut s: State = serde_json::from_value(v.clone()).ok()?;
        let n = s.trail.hashes.len();
        if n > 1 && s.trail.points.is_empty() {
            // v5.4.36–37'nin dosyası: noktalar yazılmazdı, son mesajın kısa olup olmadığı (`soft_end`) yazılırdı.
            s.prompt = s.tokens;
            s.trail.lens = vec![1; n];
            if v["trail"]["soft_end"] == true {
                s.trail.points.push(Point { n: n - 1, tokens: v["head"].as_u64().unwrap_or(0), mid: false });
            }
            if !s.partial {
                s.trail.points.push(Point { n, tokens: s.tokens, mid: false });
            }
        }
        (s.tokens < self.ctx && self.path(name, "kv").is_file()).then_some(s)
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
    /// Sunucudan bu istek için bir bildirim geldi. `began`: yanıtın ilk parçası geldi.
    pub fn saw(&mut self, p: &Progress, began: bool) {
        (self.read, self.total, self.cached) = (p.read, p.total, p.cached);
        self.began |= began;
        if self.began || self.read > self.cached {
            self.prove();
        }
    }

    /// Sunucu yüklenen durumun üstüne okudu: durum sağlam.
    fn prove(&self) {
        if let Some(dir) = self.keeper.dir.as_ref().filter(|_| self.keeper.passed()) {
            let info = read_info(dir);
            if info.failed > 0 {
                write_info(dir, &Info { failed: 0, ..info });
            }
        }
    }

    /// İstek bitti: yuvada artık bu istek ve yanıtı var.
    pub fn finish(mut self, res: &Result<Turn, LlmError>) {
        self.finished = true;
        if res.is_ok() {
            self.prove();
        }
        let keeper = Arc::clone(&self.keeper);
        let trail = std::mem::take(&mut self.trail);
        let (read, total, cached, hoped) = (self.read, self.total, self.cached, self.hoped);
        let whole = self.began || (total > 0 && read >= total);
        let slot = &mut *self.slot;
        // Sunucu isteği okumaya başladıysa yuva artık bu sohbetindir.
        if slot.owner != self.owner && (res.is_ok() || total > 0) {
            (slot.owner, slot.saved) = (self.owner.take(), 0);
        }
        let st = &mut slot.state;
        match res {
            Ok(t) => {
                // Yarıda kesilen akışta (tekrar) sunucu token sayısını bildirmez; ilerleme bildiriminden bilinir.
                let prompt = t.prompt_tokens.unwrap_or(if total > 0 { total } else { st.tokens.max(read) });
                let ready = t.cached_tokens.or((total > 0).then_some(cached));
                st.read(trail, prompt, ready, prompt, keeper.rewind);
                st.tokens = prompt + t.prompt_tokens.and(t.completion_tokens).unwrap_or(0);
                let ready = ready.unwrap_or(prompt);
                if hoped > ready + 8000 {
                    tracing::warn!("sunucu sohbetin okunmuş kısmını kullanmadı: ~{hoped} token hazır sanılıyordu, {ready} hazırdı");
                }
                if let Some(v) = t.prompt_per_second.filter(|_| prompt.saturating_sub(ready) >= 512) {
                    let old = f64::from_bits(keeper.speed.swap(v.to_bits(), Ordering::Relaxed));
                    if let Some(dir) = keeper.dir.as_deref().filter(|_| (v - old).abs() > old * 0.2) {
                        write_info(dir, &Info { speed: v, ..read_info(dir) });
                    }
                }
            }
            // Sunucuya ulaşılamadı ya da akış koptu: yuvada ne kaldığı bilinmiyor.
            Err(LlmError::Other(_)) => *slot = Slot::default(),
            // Yanıt yazılırken durduruldu: istem bütünüyle okunmuştu.
            Err(LlmError::Cancelled) if whole => {
                let prompt = if total > 0 { total } else { st.tokens.max(read) };
                st.read(trail, prompt, (total > 0).then_some(cached), prompt, keeper.rewind);
                st.tokens = prompt;
            }
            // Okuma yarıda durduruldu: yuvadaki, isteğin bir başıdır; aynı sohbet oradan sürer.
            Err(LlmError::Cancelled) if total > 0 => {
                st.read(trail, total, Some(cached), read, keeper.rewind);
                st.tokens = read;
            }
            // Sunucu okumaya başlamadan durduruldu: yuva değişmedi.
            Err(LlmError::Cancelled) => {}
            // Sunucu isteği hiç işlemeden reddetti: yuva değişmedi.
            Err(_) => {}
        }
        slot.used = Some(Instant::now());
        keeper.show(slot);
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

    /// Tek yuvalı bir llama-server taklidi (bir karakter = bir token). Okuduğunu geri saramaz, yalnızca kontrol noktalarına
    /// döner; noktaların kuralları b13269'dan (gerçek sunucuda da ölçüldü). Yuva ve yapılan işler dışarıdan görülür.
    #[derive(Default)]
    struct Fake {
        slot: String,
        points: Vec<usize>,
        /// Dosyadan yükleme isteği gelince çök: o andan sonra hiçbir istek yanıtlanmaz.
        crash: bool,
        dead: bool,
        log: Vec<String>,
    }

    /// Tutulan kontrol noktası (`--ctx-checkpoints`).
    const KEPT: usize = 3;

    impl Fake {
        /// İstemi okur ya da okuma yarıda kesilirse (`part`: yeni kısmın yüzde kaçı) yalnızca başını. Dönüş: hazır bulunan
        /// ve okunan token sayısı.
        fn read(&mut self, prompt: &str, part: usize) -> (usize, usize) {
            let common = prompt.chars().zip(self.slot.chars()).take_while(|(a, b)| a == b).count();
            let live = common == self.slot.chars().count();
            let cached = if live { common } else { self.points.iter().copied().filter(|p| *p <= common).max().unwrap_or(0) };
            let total = prompt.chars().count();
            let read = cached + (total - cached) * part / 100;
            let start = prompt.rfind("<user>").map_or(0, |i| prompt[..i].chars().count());
            let near = total.saturating_sub(NEAR_END as usize);
            self.points.retain(|p| *p <= cached);
            // Noktalar okuma ilerledikçe konur: son kullanıcı mesajının başı ve istemin sonu (yanıtın açılışından önce).
            let end = total - "<assistant>".len();
            for (p, made) in [(start, start >= cached), (near, near > cached), (end, end > cached)] {
                if made && p < read.max(1) && !self.points.contains(&p) {
                    self.points.push(p);
                    self.points.sort();
                    self.points.drain(..self.points.len().saturating_sub(KEPT));
                }
            }
            self.slot = prompt.chars().take(read).collect();
            (cached, read)
        }
    }

    /// Her mesajın başlığı ve sonu gerçek şablonlardaki gibi yer tutar (bkz. `Want::trail`: 36 karakter).
    fn render(body: &Value) -> String {
        let tools = if body["tools"].is_array() { body["tools"].to_string() } else { String::new() };
        let list = body["messages"].as_array().unwrap().iter().map(|m| {
            let head = format!("<{}>", m["role"].as_str().unwrap());
            format!("{head}{}\n{}", content_text(&m["content"]), "·".repeat(35 - head.len()))
        });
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
                        _ if s.dead => None,
                        "/slots/0?action=save" => {
                            let points = s.points.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
                            std::fs::write(&file, format!("{points}\n{}", s.slot)).unwrap();
                            s.log.push(format!("kaydet {}", s.slot.chars().count()));
                            Some((200, json!({"n_saved": s.slot.chars().count(), "n_written": s.slot.len()}).to_string()))
                        }
                        "/slots/0?action=restore" if s.crash => {
                            s.dead = true;
                            None
                        }
                        "/slots/0?action=restore" => match std::fs::read_to_string(&file) {
                            Ok(t) if !t.starts_with("bozuk") => {
                                let (points, slot) = t.split_once('\n').unwrap();
                                s.points = points.split(',').filter_map(|p| p.parse().ok()).collect();
                                s.slot = slot.to_string();
                                let n = s.slot.chars().count();
                                s.log.push(format!("yükle {n}"));
                                Some((200, json!({"n_restored": n}).to_string()))
                            }
                            _ => {
                                (s.slot, s.points) = Default::default();
                                Some((400, "{}".into()))
                            }
                        },
                        "/apply-template" => Some((200, json!({"prompt": render(&body)}).to_string())),
                        "/tokenize" => Some((200, json!({"tokens": body["content"].as_str().unwrap().chars().map(|c| c as u32).collect::<Vec<_>>()}).to_string())),
                        "/completion" => {
                            s.points.clear();
                            s.slot = body["prompt"].as_array().unwrap().iter().map(|t| char::from_u32(t.as_u64().unwrap() as u32).unwrap()).collect();
                            s.log.push(format!("temel oku {}", s.slot.chars().count()));
                            Some((200, event(json!({"stop": true}))))
                        }
                        _ => {
                            let prompt = render(&body);
                            let (cached, _) = s.read(&prompt, 100);
                            let total = prompt.chars().count();
                            s.slot += "tamam\n";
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
            let keeper = Self::open(&root, &dir, &url);
            let llm = LlmClient::new(&format!("{url}/v1"), "m", None).with_keeper(Some(keeper.clone()));
            Self { root, dir, url, state, llm, keeper }
        }
        fn open(root: &tempfile::TempDir, dir: &Path, url: &str) -> Arc<Keeper> {
            Keeper::open(root.path().into(), Some(dir.into()), url, None, 1 << 20, Rewind::Points(KEPT), Box::new(|n| n))
        }
        /// Sunucu (ya da FerIDE) yeniden başladı: yuva boş, bekçi yeni.
        fn restart(&mut self) {
            let s = &mut *self.state.lock().unwrap();
            (s.slot, s.points, s.dead) = Default::default();
            self.keeper = Self::open(&self.root, &self.dir, &self.url);
            self.llm = self.llm.clone().with_keeper(Some(self.keeper.clone()));
        }
        fn ready(&self, owner: Option<&str>, m: &[Value], fixed: usize) -> Ready {
            self.llm.prepared(m, &[], Thinking::none(), Cache { owner, fixed }).unwrap()
        }
        async fn try_ask(&self, owner: Option<&str>, m: &[Value], fixed: usize) -> Result<Turn, LlmError> {
            let opts = CompleteOptions { tools: &[], temperature: 0.0, max_tokens: 1, thinking: Thinking::none(), anti_repeat: 0, cache: Cache { owner, fixed } };
            self.llm.complete(m, &opts, &CancellationToken::new(), &mut |_| {}).await
        }
        async fn ask(&self, owner: Option<&str>, m: &[Value], fixed: usize) -> Turn {
            self.try_ask(owner, m, fixed).await.unwrap()
        }
        fn log(&self) -> Vec<String> {
            std::mem::take(&mut self.state.lock().unwrap().log)
        }
    }

    /// Günlük satırı bu iş mi ve yaklaşık bu kadar token mı ("kaydet 9101" ~ kaydet, 9000)?
    fn did(line: &str, what: &str, about: usize) -> bool {
        line.rsplit_once(' ').is_some_and(|(w, n)| w == what && (about..about + 500).contains(&n.parse().unwrap()))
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
        r.restart();
        let c = [&b[..], &["tamam", "son"]].concat();
        let want = chat(&sys, &c);
        let ready = |r: &Rig| r.ready(Some("a"), &want, fixed.len());
        assert!(ready(&r).tokens > 13_000 && !ready(&r).seated);
        assert!(r.ask(Some("a"), &want, fixed.len()).await.cached_tokens.unwrap() > 13_000);
        assert!(ready(&r).seated);
        // FerIDE açılınca önce yeni sohbet hazırlanır: yuvada yalnızca talimatlar vardır. Eski sohbet yine diskten yüklenir
        // ve "zaten okunmuş" sayılmaz (yoksa uzun geçmiş baştan okunurdu).
        r.keeper.close().await;
        r.restart();
        r.ask(None, &chat(&sys, &["."]), fixed.len()).await;
        assert!(ready(&r).tokens > 13_000 && !ready(&r).seated, "{:?}", ready(&r));
        r.log();
        assert!(r.ask(Some("a"), &want, fixed.len()).await.cached_tokens.unwrap() > 13_000);
        assert!(did(&r.log()[0], "yükle", 13_000));
        // Dosyası olmayan yeni bir sohbet ise hazırlanan yuvada başlar.
        r.keeper.save_idle(Duration::ZERO).await;
        r.ask(None, &chat(&sys, &["."]), fixed.len()).await;
        let fresh = chat(&sys, &["selam"]);
        assert!(r.ready(Some("yeni"), &fresh, fixed.len()).seated);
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
        assert!(r.keeper.slot.try_lock().unwrap().state.trail.hashes.is_empty());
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
        r.restart();
        assert_eq!(r.ask(Some("a"), &m, 0).await.cached_tokens, Some(0));
        assert!(!r.dir.join("s-a.kv").exists());
        // Sunucu yüklenen durumla iki kez çökerse diskten yükleme bir süre bırakılır; dosya bir daha denenmez.
        for crashes in 1..=2 {
            r.ask(Some("a"), &m, 0).await;
            r.keeper.close().await;
            r.restart();
            r.state.lock().unwrap().crash = true;
            assert!(r.try_ask(Some("a"), &m, 0).await.is_err());
            r.state.lock().unwrap().crash = false;
            r.keeper.crashed();
            assert!(!r.dir.join("s-a.kv").exists());
            assert_eq!(read_info(&r.dir).failed, crashes);
            r.restart();
        }
        assert!(!r.keeper.disk());
        // Yuvadaki sohbet yine izlenir: uzun sohbeti baştan okutmayan kısaltma buna dayanır.
        r.ask(Some("a"), &m, 0).await;
        assert!(r.ready(Some("a"), &m, 0).seated && !r.keeper.can_keep(10));
        // Bir gün sonra yeniden denenir ve işe yarayınca sayaç sıfırlanır.
        write_info(&r.dir, &Info { failed: 2, failed_at: unix_now() - CRASH_REST - 1, speed: 300.0 });
        r.restart();
        r.ask(Some("a"), &m, 0).await;
        r.keeper.close().await;
        r.restart();
        assert!(r.ask(Some("a"), &m, 0).await.cached_tokens.unwrap() > 0);
        assert_eq!(read_info(&r.dir).failed, 0);
    }

    #[tokio::test]
    async fn closing_feride_is_not_a_crash() {
        let mut r = Rig::new().await;
        let long = "uzun ".repeat(800);
        let m = chat("kısa", &[&long]);
        // v5.4.37 FerIDE'nin kapanmasını çökme sanıp özelliği bir hafta kapatıyordu; o kayıt geçersizdir.
        std::fs::write(r.dir.join("bilgi.json"), format!(r#"{{"crashes":2,"crashed_at":{},"speed":277.5}}"#, unix_now())).unwrap();
        r.restart();
        assert_eq!((r.keeper.disk(), r.keeper.speed()), (true, Some(277.5)));
        r.ask(Some("a"), &m, 0).await;
        r.keeper.close().await;
        // Durum yüklendi ama FerIDE ilk yanıttan önce kapandı: bir kez daha denenir, sonra dosya bırakılır.
        let json = json!({"enable_thinking": false});
        let want = Want { cache: Cache { owner: Some("a"), fixed: 0 }, messages: &m, tools: &[], kwargs: &json };
        for tries in 1..=3 {
            r.restart();
            drop(r.keeper.enter(&want, &CancellationToken::new(), &mut |_| {}).await.unwrap());
            assert_eq!(r.dir.join("s-a.kv").exists(), tries < 3, "{tries}");
            assert_eq!(r.dir.join("s-a.dene").exists(), tries < 3, "{tries}");
        }
        assert_eq!((read_info(&r.dir).failed, r.keeper.disk()), (0, true));
    }

    /// Bekçinin "hazır" dediği, sunucunun gerçekten hazır bulduğundan çok olmamalı (yoksa kullanıcı habersizce bekler), az da
    /// olmamalı (yoksa sohbet boşuna kısaltılır). Rastgele işler: yeni mesaj, düşen görsel, geri alınan söz, sıkıştırma,
    /// başka sohbete geçiş, araya giren kısa iş, yarıda kesilen okuma ve yeniden başlatma.
    #[tokio::test]
    async fn the_keeper_knows_what_the_server_can_reuse() {
        for seed in [1, 4, 13] {
            random_chats(seed).await;
        }
    }

    async fn random_chats(mut seed: u64) {
        let (mut r, seed0) = (Rig::new().await, seed);
        let mut dice = move |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let row = |role: &str, i: u64, n: u64| json!({"role": role, "content": format!("{i} {}", "laf ".repeat(n as usize))});
        let fixed = "ilke ".repeat(1000);
        let mut chats: Vec<Vec<Value>> = (0..3).map(|i| vec![json!({"role": "system", "content": format!("{fixed}# {i}\n")})]).collect();
        r.ask(None, &chats[0], fixed.len()).await; // ortak baş okunup saklanır
        let (mut full, mut at, mut did) = (0, 0, vec![]);
        for i in 0..400u64 {
            let len = chats[at].len();
            let what = dice(12);
            did.push(format!("{i}: iş {what}, sohbet {at} ({len}), yuva {:?}", r.keeper.shown.lock().unwrap().as_ref().map(|s| (s.tokens, s.partial, s.trail.points.clone()))));
            match what {
                0 => at = dice(3) as usize,
                1 => {
                    r.ask(None, &chat("kısa", &["2+2?"]), 0).await;
                }
                2 => {
                    r.keeper.close().await;
                    r.restart();
                }
                3 if len > 9 => {
                    // Sıkıştırma: eskisinin yerine özet.
                    let tail = chats[at].split_off(len - 2);
                    chats[at].truncate(1);
                    chats[at].push(row("user", i, 300));
                    chats[at].extend(tail);
                }
                4 if len > 3 => chats[at].truncate(len - 2), // geri alınan söz
                _ => {}
            }
            let n = if dice(4) == 0 { 900 } else { dice(60) };
            chats[at].push(row("user", i, n));
            let owner = ["a", "b", "c"][at];
            let hoped = r.ready(Some(owner), &chats[at], fixed.len());
            did.push(format!("   {} mesaj, {n} söz, sunucu {:?}, hazır {hoped:?}", chats[at].len(), { let s = r.state.lock().unwrap(); (s.slot.chars().count(), s.points.clone()) }));
            if dice(6) == 0 {
                // Okuma yarıda kesildi: sunucuda istemin yalnızca başı kaldı.
                let kw = json!({"enable_thinking": false});
                let want = Want { cache: Cache { owner: Some(owner), fixed: fixed.len() }, messages: &chats[at], tools: &[], kwargs: &kw };
                let mut seat = r.keeper.enter(&want, &CancellationToken::new(), &mut |_| {}).await.unwrap();
                let prompt = render(&json!({"messages": chats[at], "chat_template_kwargs": kw}));
                let total = prompt.chars().count();
                let (cached, read) = r.state.lock().unwrap().read(&prompt, dice(100) as usize);
                let mut p = Progress::default();
                p.read(&json!({"prompt_progress": {"processed": read, "total": total, "cache": cached}}));
                seat.saw(&p, false);
                seat.finish(&Err(LlmError::Cancelled));
                continue;
            }
            let t = r.ask(Some(owner), &chats[at], fixed.len()).await;
            let (cached, total) = (t.cached_tokens.unwrap(), t.prompt_tokens.unwrap());
            let slack = 60 + total / 25;
            let last = did[did.len().saturating_sub(10)..].join("\n");
            assert!(hoped.tokens <= cached + slack, "{seed0}/{i}: {} hazır sanıldı, {cached}/{total} hazırdı\n{last}", hoped.tokens);
            assert!(hoped.tokens + slack >= cached, "{seed0}/{i}: {cached}/{total} hazırdı, {} sanıldı\n{last}", hoped.tokens);
            full += usize::from(cached < 4000);
            chats[at].push(json!({"role": "assistant", "content": "tamam"}));
        }
        assert_eq!(full, 0, "{seed0}: hiçbir istek baştan okunmamalıydı");
    }

    #[test]
    fn a_server_that_can_rewind_keeps_the_common_part() {
        let m = |rows: &[&str]| chat("sistem", rows);
        let trail = |m: &[Value]| Want { cache: Cache::default(), messages: m, tools: &[], kwargs: &json!({}) }.trail();
        let long = "uzun ".repeat(1000);
        let mut st = State::default();
        st.read(trail(&m(&["a", &long, "b", &long, "c"])), 10_000, Some(0), 10_000, Rewind::Anywhere);
        st.tokens = 10_050;
        let (n, tokens) = st.reach(&trail(&m(&["a", &long, "b", "başka", "c"])), Rewind::Anywhere);
        assert_eq!(n, 5);
        assert!((4900..5200).contains(&tokens), "{tokens}");
        // Aynı değişiklikte kontrol noktasına bağlı model her şeyi baştan okur.
        st.read(trail(&m(&["a", &long, "b", &long, "c"])), 10_000, Some(0), 10_000, Rewind::Points(3));
        assert_eq!(st.reach(&trail(&m(&["a", &long, "b", "başka", "c"])), Rewind::Points(3)), (0, 0));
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
        let open = || {
            let (root, url, key) = (dir.parent().unwrap().into(), var("FERIDE_TEST_SERVER"), var("FERIDE_TEST_KEY"));
            Keeper::open(root, Some(dir.clone()), &url, Some(key), 262_144, Rewind::Points(KEPT), Box::new(|n| n * 1000))
        };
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
