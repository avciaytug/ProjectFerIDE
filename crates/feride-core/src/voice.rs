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
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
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
/// "Hey Feride" denetiminde Whisper'a bağlam ipucu: asistanın adını doğru yazması için.
///
/// Sohbette ipucu **verilmez**: ipucu verilince Whisper gürültüden söz uyduruyor. Ölçüm (2026-12-23): kalabalık sesi bu ipucuyla
/// 11 kayıttan 10'unda yazıya dönüştü, ipuçsuz hiçbirinde; kısa komut ipucuyla kısa gürültüler "Hayır." ve "İptal." oldu.
/// Gerçek sözde belirgin fark yok: 33 cümlenin 31'i iki durumda da aynı yazıldı, 121 tek sözcüğün ipuçlu 91'i, ipuçsuz 87'si
/// doğru (fark, aşağıdaki ikinci çeviriyle azalıyor).
const STT_PROMPT: &str = "Bu Türkçe bir konuşmadır. Feride bir yapay zeka asistanıdır.";
/// Komut ipucu. Feride konuşurken duyulan kısa sözde (`Purpose::Word`) ve kısa bir kaydın ipuçsuz çevirisi komutlardan birine
/// çok yakınsa ("ibtal", "sıs"; bkz. `near_command`) kullanılır. "Evet" ve "tamam" bilerek yok: bir söz kırıntısı onay sanılmasın.
const STT_SHORT_PROMPT: &str = "Dur. Sus. Hayır. Yeter. İptal.";
const COMMANDS: [&str; 5] = ["dur", "sus", "hayir", "yeter", "iptal"];
/// Bundan kısa kayıt (sn) tek sözcüktür (başındaki ~0,45 ve sonundaki en çok 0,8 sn sessizlikle birlikte).
const SHORT_SECS: f64 = 1.8;

/// [BLANK_AUDIO], (müzik) gibi işaretler.
static SOUND_TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\[[^\]]*\]|\([^)]*müzik[^)]*\)").unwrap());
/// "Bugün günlerden ne?" ile "bugün günlerde anne" aynı duyulur; Whisper ikincisini yazıyor. Yalnızca cümle sonunda: "o günlerde
/// anne babalar" gerçek sözdür.
static DAY_QUESTION: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\b(günlerde) anne([.?!…]+|$)").unwrap());
/// Whisper'ın gürültüde ve sessizlikte uydurduğu cümleler (video altyazılarından öğrenmiş); klavye sesi ya da kapı vuruşu çoğu
/// kez "İzlediğiniz için teşekkür ederim." oluyor. Küçük harfe çevrilmiş, aksansız ve noktalamasız **bütün** cümleyle
/// karşılaştırılır: "sonuna izlediğiniz için teşekkürler yaz" ya da "videoya altyazı ekle" gerçek sözdür, dokunulmaz.
static INVENTED: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"^((beni |bizi |videomu |videomuzu )?(izlediginiz|dinlediginiz|seyrettiginiz) icin (cok )?tesekkur(ler| ederim| ederiz)|(.* )?abone olmayi( .*)? unutmayin|(.* )?begenmeyi( .*)? unutmayin|(bir )?sonraki videoda gorus(mek uzere|uruz|elim)|iyi seyirler|(.* )?sesli betimleme.* (tarafindan|dernegi).*|(ceviri ve )?altyazi( m( k)?)?|altya|muzik|.*amara org.*)$",
    )
    .unwrap()
});
/// Gürültüden uydurulan video vedaları. Yazdırılan bir mektup da böyle bitebilir; bu yüzden yalnızca canlı sohbette ve metnin
/// tamamı buysa elenir (bkz. `not_the_user`). Tekiline dokunulmaz: Feride'ye "hoşça kal" denir.
static FAREWELL: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^((hosca ?kalin|saglicakla kalin|esen kalin|kendinize iyi bakin|allah a emanet olun|abone ol(un)?)( |$))+$").unwrap()
});
/// Yalnızca seslerden oluşan cümle ("Aaaaah!", "Huuu!", "Mmmm.", "Ha ha ha.", "Awww."): esneme, gülme, oyundaki yaratıklar.
/// "Ama", "hem", "he" ve "hı hı" sözdür, dokunulmaz.
static SOUND_ONLY: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"^((a{2,}h*|e{2,}h*|i{2,}h*|h*o{2,}[hw]*|h*u{2,}[hw]*|h*[ao]*w{2,}|[ao]+w|[aeou]h+|(h+a+)+h*|(h+e+){2,}h*|(h+[ou]+){2,}h*|h+i?m+|m{2,})( |$))+$",
    )
    .unwrap()
});

// Yabancı dil denetiminin sözcükleri (bkz. `foreign`).
/// Türkçede anlamı olmayan yaygın İngilizce sözcükler.
const ENGLISH: &[&str] = &[
    "the", "you", "your", "yours", "what", "this", "that", "these", "those", "have", "with", "without", "my", "are", "was",
    "were", "will", "would", "we", "they", "them", "their", "there", "here", "then", "than", "when", "where", "who", "why",
    "how", "from", "for", "been", "being", "she", "our", "until", "before", "after", "should", "could", "did", "does", "doing",
    "done", "didn", "doesn", "isn", "cannot", "back", "again", "never", "every", "something", "nothing", "anything",
    "everything", "someone", "please", "come", "coming", "going", "want", "need", "know", "think", "leave", "alone", "stand",
    "take", "more", "much", "many", "old", "good", "great", "right", "brother", "friend", "and", "to", "by", "yes",
    "greetings", "traveler", "traveller", "stranger", "met",
];
/// Türkçede de geçebilenler ("on", "at", "not", "her"): yalnızca yukarıdakilerden biriyle birlikte sayılır.
const ENGLISH_MAYBE: &[&str] = &[
    "is", "it", "be", "so", "me", "of", "not", "no", "on", "in", "an", "at", "as", "or", "can", "all", "but", "us", "her",
    "had", "has", "he", "his", "him", "do", "don", "go", "get", "let", "light", "i", "m", "re", "ll", "s", "t", "well", "day",
    "see",
];
/// Türkçe harf içermeyen yaygın Türkçe sözcükler ve kesme işaretinden sonraki ekler.
const TURKISH: &[&str] = &[
    "ve", "bir", "bu", "ne", "mi", "mu", "var", "yok", "ben", "sen", "biz", "siz", "bana", "sana", "beni", "seni", "bunu",
    "onu", "ona", "ile", "ama", "daha", "gibi", "kadar", "sonra", "evet", "tamam", "merhaba", "selam", "feride", "peki", "olur",
    "kapat", "bul", "ara", "yaz", "oku", "ver", "getir", "indir", "kaydet", "oynat", "dinlet", "izlet", "sustur", "devam", "et",
    "eder", "misin", "musun", "olsun", "nerede", "neden", "kim", "hangi", "hava", "saat", "dakika", "haber", "haberleri",
    "filmi", "dizi", "diziyi", "oyun", "oyunu", "sesi", "videoyu", "sayfa", "dosya", "ekran", "bilgisayar", "bak", "gir", "sil",
    "kur", "dur", "sus", "iptal", "yeter", "da", "de", "dan", "den", "nin", "nun", "yi", "yu", "ye", "ya", "yla", "yle",
];
/// Tek başına da söylenen sözcükler (yanıtlar, sorular, seslenmeler, sayılar, günler), aksansız. Bkz. `not_the_user`.
const SHORT_ANSWERS: &str = "evet hayir tamam olur olmaz peki dur sus yeter iptal bekle merhaba selam gunaydin hey feride alo efendim \
    devam et basla kapat ac oku anlat tekrarla gonder sil gec ileri geri neden niye nicin nasil nerede nereye ne kim kac hangisi zaman \
    var yok mi mu simdi sonra once bugun yarin dun sabah ogle oglen aksam gece hafta sonu pazartesi sali carsamba persembe cuma \
    cumartesi pazar bir iki uc dort bes alti yedi sekiz dokuz on yirmi otuz kirk elli altmis yetmis seksen doksan yuz bin ilki \
    hemen birinci birincisi ikinci ikincisi ucuncu ucuncusu ikisi de hepsi hicbiri istanbul ankara izmir kirmizi mavi yesil sari beyaz \
    siyah guzel harika super dogru yanlis anladim anlamadim bilmiyorum duymadim tesekkur tesekkurler ederim sag ol sagol lutfen \
    fark etmez farketmez istiyorum istemiyorum isterim istemem ses sesi muzik muzigi isik isigi daha az cok biraz buyuk kucuk";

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
    /// Feride konuşurken duyulan kısa söz: yalnızca "dur", "sus" gibi komutlar aranır.
    Word,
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
            "word" => Self::Word,
            _ => Self::Speech,
        }
    }

    /// Kullanıcının sözü (ara denetim değil): işlemcide de doğru modelle yapılır, sırası beklenir.
    fn is_speech(self) -> bool {
        matches!(self, Self::Speech | Self::Word)
    }
}

/// Bir kaydın nasıl yazıya döküleceği.
#[derive(Clone, Copy, Debug)]
pub struct Ask<'a> {
    pub mime: &'a str,
    /// false: sunucudaki Silero VAD atlanır (kayıt arayüzde zaten konuşma olarak ayrıldıysa).
    pub vad: bool,
    /// auto | fast | accurate (bkz. `VoiceSettings::stt_quality`)
    pub quality: &'a str,
    pub purpose: Purpose,
}

impl Ask<'_> {
    /// Konuşması zaten ayrılmış WAV kaydı.
    fn wav(purpose: Purpose) -> Self {
        Ask { mime: "audio/wav", vad: false, quality: "auto", purpose }
    }
}

/// Kaydın Türkçe olma olasılığı birincinin altındaysa söz uydurulmuş ya da yabancıdır, ikincinin üstündeyse gerçektir; arası
/// kuşkuludur (bkz. `not_the_user`; `live.js` DOUBT ile aynı).
const LANGUAGE_MIN: f32 = 0.005;
const LANGUAGE_SURE: f32 = 0.05;
/// Tek başına da söylenen bir iki sözcükte (`SHORT_ANSWERS`) ölçü zayıftır: gürültülü ortamda onlar için ikincinin yerine geçer.
const LANGUAGE_WORD: f32 = 0.02;
/// En olası dil buysa da söz Türkçedir: Whisper, arkasında başka konuşmalar da duyulan Türkçeyi İzlandaca sanıyor (olasılığı
/// 0,8–0,99). Yabancı konuşmada, uğultuda ve oyun seslerinde en olası dil hiç bu çıkmadı (500 kayıt).
const LIKE_TURKISH: &str = "icelandic";
/// Kaydın diline bakmak için beklenecek en uzun süre (ekran kartı meşgulken söz bekletilmesin).
const LANGUAGE_LIMIT: Duration = Duration::from_secs(8);

/// Yazıya dökülen kayıt.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Transcript {
    pub text: String,
    /// gpu | cpu | cpu-fast (küçük model: kaba sonuç)
    pub engine: &'static str,
    /// Sözü kim söyledi; ses ayırma kapalıysa yok (bkz. `speaker`). Çevirinin yanında bulunur, onu etkilemez.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub who: Option<crate::speaker::Who>,
    /// Kaydın Türkçe olma olasılığı (0..1); bakılmadıysa yok (bkz. `not_the_user`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turkish: Option<f32>,
    /// Kullanıcının sözü sayılmayan metin; `text` o zaman boştur (bkz. `not_the_user`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ambient: Option<String>,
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
    /// Son yarışı işlemci motoru kazandı: ekran kartı bu ana kadar yavaş sayılır, boştaki işlemci motoru kullanılır.
    gpu_slow_until: Mutex<Option<Instant>>,
    /// Ekran kartı bir ara çeviriyi yetiştiremedi: hemen ardından gelen sözde işlemci motoru beklemeden yarışa girer.
    gpu_late_until: Mutex<Option<Instant>>,
    /// İşlemci motoru arka planda başlatılıyor.
    cpu_starting: AtomicBool,
    /// İşlemcide aynı anda tek çeviri. Kilit, sonucu artık beklenmese de sunucu o kaydı bitirene kadar tutulur.
    cpu_job: Arc<tokio::sync::Mutex<()>>,
    /// İşlemcide doğru modelle yapılan son çevirinin süresi (ms; 0: henüz ölçülmedi). Oyun açıkken iki katına çıkar.
    cpu_ms: Arc<AtomicU64>,
    /// Konuşma tanıma programının yerine başka bir program konmuş (`genuine_server`).
    replaced: AtomicBool,
    /// Değiştirilmiş ve özgün dosya klasörde yok: ses paketi yeniden kurulmalı.
    server_missing: AtomicBool,
}

/// İşlemci motoru yarışı kazanınca bu süre o kullanılır; sonra GPU yeniden denenir.
const GPU_SLOW_HOLD: Duration = Duration::from_secs(20);
/// Yetişmeyen bir ara çeviriden sonra gelen söz bu süre içindeyse işlemci motoru hemen yarışa girer.
const GPU_LATE_HOLD: Duration = Duration::from_secs(5);
/// İşlemci motoru ancak bu kadar boş bellek varken yüklenir (doğru model ~2 GB, gerisi pay); yoksa ekran kartı beklenir.
/// Oyun ve büyük bir model açıkken belleğin son parçası da alınırsa açık programlar çöker.
const CPU_ENGINE_BYTES: u64 = 4 << 30;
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

/// GPU çevirisi bu süreyi aşarsa işlemci motoru da yarışa girer. Ekran kartı boşken kısa kayıt ~0,5 sn (20 sn'lik ~1,5 sn),
/// oyun açıkken 1-5 sn sürer. `cpu`: işlemci motorunun son çevirisinin süresi; yüklü değilse yok (yüklenmesi ~6 sn ve ~2 GB
/// bellek ister). İşlemci de yavaşsa (oyun açıkken ~7 sn) yarış geç başlar: kazanamayacağı iş oyunu boşuna yavaşlatırdı.
fn gpu_limit(audio_secs: f64, cpu: Option<Duration>) -> Duration {
    let least = cpu.map_or(5.0, |d| (d.as_secs_f64() / 2.0).clamp(2.5, 5.0));
    Duration::from_secs_f64((audio_secs * 0.6).max(least))
}

/// İşlemci motorunu yüklemeye yetecek boş bellek var mı (`avail`: Windows'ta kullanılabilir taahhüt; bilinmiyorsa var sayılır)?
fn room_for_cpu(avail: Option<u64>) -> bool {
    avail.is_none_or(|b| b >= CPU_ENGINE_BYTES)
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
            gpu_late_until: Mutex::new(None),
            cpu_starting: AtomicBool::new(false),
            cpu_job: Arc::default(),
            cpu_ms: Arc::default(),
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
        if server != Server::Tts {
            // Konuşma tanıma 16 iş parçacığı kullanır: açık oyunu yavaşlatmasın.
            crate::proc::background(&mut cmd);
        }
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
                let _ = tokio::time::timeout(Duration::from_secs(20), self.transcribe_gpu(port, &key, &silent_wav(1000), Ask::wav(Purpose::Speech))).await;
                return Ok((port, key));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        kill.kill_tree();
        Err(anyhow::anyhow!("whisper-server 60 saniyede başlamadı").into())
    }

    async fn transcribe_gpu(&self, port: u16, key: &str, wav: &[u8], ask: Ask<'_>) -> anyhow::Result<Transcript> {
        let started = Instant::now();
        let purpose = ask.purpose;
        // Uyandırma denetiminde sunucunun kendi ipucu (STT_PROMPT) geçerli; sohbette ipucu yok. Feride konuşurken söylenen "dur"
        // onun sesiyle karışınca ipuçsuz boş çıkabiliyor; o metin mesaj olmadığı, yalnızca komut arandığı için ipucu verilir.
        let hint = match purpose {
            Purpose::Wake => None,
            Purpose::Word => Some(STT_SHORT_PROMPT),
            _ => Some(""),
        };
        let mut text = self.ask_gpu(port, key, wav, hint).await?;
        let word = plain_words(&text);
        if purpose == Purpose::Word && ["iptal", "yeter"].contains(&word.as_str()) {
            // İpucu gürültüden "iptal" de yazabiliyor ("dur" ve "sus" hiç yazmadı): ipuçsuz çeviri doğrulamıyorsa kullanılmaz.
            let plain = self.ask_gpu(port, key, wav, Some("")).await.unwrap_or_default();
            if plain_words(&plain) != word && near_command(&plain) != Some(word.as_str()) {
                text = plain;
            }
        } else if !matches!(purpose, Purpose::Wake | Purpose::Word) && wav_seconds(wav) < SHORT_SECS {
            // İkinci çeviri yalnızca yazımı düzeltir: ipuçsuz çevirinin yaklaştığı komutu doğrulamıyorsa kullanılmaz.
            if let Some(command) = near_command(&text) {
                match self.ask_gpu(port, key, wav, Some(STT_SHORT_PROMPT)).await {
                    Ok(t) if plain_words(&t) == command => text = t,
                    _ => {}
                }
            }
        }
        // Gizlilik: söylenenler günlüğe yazılmaz ("Hey Feride" açıkken ortamdaki konuşmalar da çevrilir).
        tracing::info!("GPU konuşma tanıma: {:.2} sn → {} karakter", started.elapsed().as_secs_f64(), text.chars().count());
        Ok(Transcript { text, engine: "gpu", who: None, turkish: None, ambient: None })
    }

    /// Kaydı ekran kartı motorunda çevirir. `prompt`: sunucunun ipucunun yerine geçer (boş: ipucu yok).
    async fn ask_gpu(&self, port: u16, key: &str, wav: &[u8], prompt: Option<&str>) -> anyhow::Result<String> {
        let mut fields = vec![("response_format", "json")];
        fields.extend(prompt.map(|p| ("prompt", p)));
        let j = self.post_gpu(port, key, wav, &fields).await?;
        Ok(clean_transcript(j["text"].as_str().unwrap_or_default()))
    }

    /// Kaydın Türkçe olma olasılığını ekler (canlı sohbet; bkz. `not_the_user`). Yalnızca söz çıkan kayda bakılır: gürültülerin
    /// çoğundan söz çıkmaz, onlar ekran kartını iki kez uğraştırmaz. Cümlede önce yalnızca en olası dil sorulur (çabuk biter);
    /// Türkçe çıkmazsa ("Spotify'da The Sound of Silence oynat") ve bir iki sözcükte olasılığın kendisi istenir. İşlemci motoru
    /// olasılığı çeviriyle birlikte verir. Bakılamazsa söz elenmez.
    pub async fn check_language(&self, audio_b64: &str, t: &mut Transcript) {
        if t.turkish.is_some() || t.engine != "gpu" || t.text.is_empty() || not_the_user(t, Doubt::Keep) {
            return;
        }
        let Some((port, key)) = self.gpu.lock().unwrap().as_mut().map(Srv::touch) else { return };
        let Ok(wav) = base64::engine::general_purpose::STANDARD.decode(audio_b64) else { return };
        let ask = async |name_only| {
            let fields = [("response_format", "verbose_json"), ("detect_language", "true"), ("no_language_probabilities", name_only)];
            self.post_gpu(port, &key, &wav, &fields).await
        };
        let turkish = async {
            if !few_words(&plain_words(&t.text)) {
                let top = &ask("true").await?["language"];
                if top == "turkish" || top == LIKE_TURKISH {
                    return anyhow::Ok(Some(1.0));
                }
            }
            // Listede yalnızca olasılığı binde birden büyük diller bulunur.
            let all = ask("false").await?;
            let of = |code: &str| all["language_probabilities"][code].as_f64().unwrap_or(0.0);
            let like = if all["language"] == LIKE_TURKISH { of("is") } else { 0.0 };
            Ok(all["language_probabilities"].is_object().then(|| (of("tr") + like) as f32))
        };
        match tokio::time::timeout(LANGUAGE_LIMIT, turkish).await {
            Ok(Ok(p)) => t.turkish = p,
            Ok(Err(e)) => tracing::warn!("kaydın diline bakılamadı: {e}"),
            Err(_) => tracing::info!("kaydın diline bakılamadı: ekran kartı meşgul"),
        }
    }

    /// Ekran kartı motoruna tek istek.
    async fn post_gpu(&self, port: u16, key: &str, wav: &[u8], fields: &[(&str, &str)]) -> anyhow::Result<serde_json::Value> {
        // multipart/form-data elle kurulur (reqwest'in multipart özelliğine gerek yok).
        let boundary = format!("feride{}", uuid::Uuid::new_v4().simple());
        let mut body: Vec<u8> = Vec::with_capacity(wav.len() + 1024);
        let field = |b: &mut Vec<u8>, name: &str, value: &str| {
            b.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
        };
        field(&mut body, "language", "tr");
        field(&mut body, "temperature", "0.0");
        for (name, value) in fields {
            field(&mut body, name, value);
        }
        body.extend(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"ses.wav\"\r\nContent-Type: audio/wav\r\n\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(wav);
        body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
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
        Ok(j)
    }

    fn gpu_slow(&self) -> bool {
        self.gpu_slow_until.lock().unwrap().is_some_and(|t| Instant::now() < t)
    }

    /// İşlemci motoru yüklüyse son çevirisinin süresi (ölçülmediyse ~3 sn: boştaki bilgisayarda kısa kayıt).
    fn cpu_time(&self) -> Option<Duration> {
        self.stt.lock().unwrap().as_ref().map(|_| match self.cpu_ms.load(Ordering::Relaxed) {
            0 => Duration::from_secs(3),
            ms => Duration::from_millis(ms),
        })
    }

    /// İşlemci motoru yüklü ve o sırada çeviri yapmıyor.
    fn cpu_free(&self) -> bool {
        self.stt.lock().unwrap().is_some() && self.cpu_job.try_lock().is_ok()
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
    pub async fn transcribe(&self, audio_b64: &str, mime: &str, vad: bool, quality: &str) -> anyhow::Result<String> {
        let ask = Ask { mime, vad, quality, purpose: Purpose::Speech };
        self.transcribe_with(audio_b64, ask, false, &|| {}).await.map(|t| t.text)
    }

    /// `gpu_busy`: ekran kartının uzun bir istemle meşgul olduğu biliniyor (model sunucusu; bkz. `flights`): gecikme
    /// beklenmeden işlemci motoru da devreye girer. `start_cpu`: işlemci motorunu ayrı bir görevde başlatır
    /// (`Voice::start_cpu`).
    pub async fn transcribe_with(
        &self,
        audio_b64: &str,
        ask: Ask<'_>,
        gpu_busy: bool,
        start_cpu: &(dyn Fn() + Sync),
    ) -> anyhow::Result<Transcript> {
        let Ask { purpose, quality, .. } = ask;
        // Yalnızca boştaki ekran kartında yapılan ara işler: orada yapılamıyorsa atlanır.
        let optional = purpose == Purpose::Early || (purpose == Purpose::Check && self.health.usable() && self.gpu_model().is_file());
        let bytes = base64::engine::general_purpose::STANDARD.decode(audio_b64)?;
        if bytes.len() > 50 << 20 {
            anyhow::bail!("ses kaydı çok büyük");
        }
        // GPU motoru: en doğru model, hızlı. "fast" kipinde ve WAV dışı kayıtlarda Python motoru kullanılır. Ekran kartının uzun
        // süre dolu olduğu biliniyorsa ya da son yarışı işlemci kazandıysa ve işlemci motoru boştaysa yalnızca o kullanılır.
        // O da doluysa söz onun kuyruğunda bekletilmez: iki motor yarışır, önce biten kullanılır.
        let busy = gpu_busy || self.gpu_slow();
        if optional && busy {
            anyhow::bail!("ekran kartı meşgul; ara çeviri atlandı");
        }
        if quality != "fast" && ask.mime.contains("wav") && !(busy && self.cpu_free()) {
            if let Some((port, key)) = self.ensure_gpu().await {
                let gpu = self.transcribe_gpu(port, &key, &bytes, ask);
                tokio::pin!(gpu);
                let late = self.gpu_late_until.lock().unwrap().is_some_and(|t| Instant::now() < t);
                let limit = if busy || (late && !optional) {
                    Duration::from_millis(300)
                } else {
                    // Ara çeviri işlemciye geçmez: erken kesilirse söz bitince baştan başlar, bu yüzden daha uzun beklenir.
                    gpu_limit(wav_seconds(&bytes), if optional { None } else { self.cpu_time() })
                };
                match tokio::time::timeout(limit, &mut gpu).await {
                    Ok(Ok(t)) => {
                        self.unload_idle_cpu();
                        return Ok(t);
                    }
                    Ok(Err(e)) => tracing::warn!("GPU konuşma tanıma hatası, işlemciye geçiliyor: {e}"),
                    Err(_) if !self.installed() => return gpu.await,
                    Err(_) if optional => {
                        *self.gpu_late_until.lock().unwrap() = Some(Instant::now() + GPU_LATE_HOLD);
                        anyhow::bail!("ekran kartı meşgul; ara çeviri atlandı");
                    }
                    Err(_) if self.cpu_time().is_none() && !room_for_cpu(crate::hardware::commit_available()) => {
                        tracing::info!("GPU konuşma tanıma gecikti; boş bellek az, işlemci motoru yüklenmedi, ekran kartı bekleniyor");
                        return gpu.await;
                    }
                    Err(_) => {
                        // GPU kuyrukta bekliyor: işlemci motoru hazırlanır, önce biten kullanılır.
                        tracing::info!("GPU konuşma tanıma gecikti (ekran kartı meşgul); işlemci motoru da deneniyor");
                        start_cpu();
                        let cpu = self.transcribe_cpu_when_ready(&bytes, ask);
                        tokio::pin!(cpu);
                        return tokio::select! {
                            r = &mut gpu => match r {
                                Ok(t) => Ok(t),
                                Err(e) => {
                                    tracing::warn!("GPU konuşma tanıma hatası: {e}");
                                    cpu.await
                                }
                            },
                            r = &mut cpu => match r {
                                Ok(t) => {
                                    // Ekran kartı gerçekten dolu: sıradaki sözler bir süre doğrudan işlemciye gider.
                                    // Yalnızca gecikme yetmez: oyun açıkken GPU 2-5 sn'de, işlemci 7 sn'de çevirir.
                                    *self.gpu_slow_until.lock().unwrap() = Some(Instant::now() + GPU_SLOW_HOLD);
                                    tracing::info!("konuşma işlemci motorunda çevrildi (GPU beklenmedi)");
                                    Ok(t)
                                }
                                Err(e) => {
                                    tracing::warn!("işlemci konuşma tanıma kullanılamadı: {e}");
                                    gpu.await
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
        self.transcribe_cpu(port, &key, &bytes, ask).await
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
    async fn transcribe_cpu_when_ready(&self, bytes: &[u8], ask: Ask<'_>) -> anyhow::Result<Transcript> {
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
        self.transcribe_cpu(port, &key, bytes, ask).await
    }

    async fn transcribe_cpu(&self, port: u16, key: &str, bytes: &[u8], ask: Ask<'_>) -> anyhow::Result<Transcript> {
        let purpose = ask.purpose;
        // Aynı anda tek çeviri. Uyandırma denetimi sıra beklemez (bir sonraki parça denenir) ve küçük, çabuk modelle yapılır.
        let job = if purpose.is_speech() {
            Arc::clone(&self.cpu_job).lock_owned().await
        } else {
            Arc::clone(&self.cpu_job).try_lock_owned().map_err(|_| anyhow::anyhow!("konuşma tanıma meşgul"))?
        };
        let quality = if purpose.is_speech() { ask.quality } else { "fast" };
        let request = self
            .http
            .post(format!("http://127.0.0.1:{port}/transcribe"))
            .header("X-Feride-Key", key)
            .header("Content-Type", ask.mime)
            .header("X-Language", "tr")
            .header("X-Vad", if ask.vad { "on" } else { "off" })
            .header("X-Quality", quality)
            .header(
                "X-Hint",
                match purpose {
                    Purpose::Wake => "wake",
                    Purpose::Word => "word",
                    _ => "off",
                },
            )
            .body(bytes.to_vec());
        // Başlayan çeviri yarıda kesilemez: sonucu beklenmese de (ekran kartı önce bitirdi) sunucu o kaydı sonuna kadar işler.
        // İstek bu yüzden ayrı görevde biter ve kilit o zaman açılır; yoksa sıradaki söz sunucuda onun arkasında beklerdi.
        let ms = (quality != "fast").then(|| Arc::clone(&self.cpu_ms));
        let answer = tokio::spawn(async move {
            let started = Instant::now();
            let r = match request.send().await {
                Ok(r) => r.json::<serde_json::Value>().await,
                Err(e) => Err(e),
            };
            if let (Some(ms), Ok(_)) = (ms, &r) {
                ms.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
            }
            drop(job);
            r
        });
        let j = match answer.await? {
            Ok(j) => j,
            Err(e) => {
                // Sunucu yanıt vermiyor: kapatılır, sonraki konuşmada yenisi açılır.
                self.drop_server(&self.stt, port);
                return Err(e.into());
            }
        };
        if let Some(e) = j["error"].as_str() {
            anyhow::bail!("{e}");
        }
        let text = clean_transcript(j["text"].as_str().unwrap_or_default().trim());
        let turkish = j["turkish"].as_f64().map(|p| p as f32);
        Ok(Transcript { text, engine: if quality == "fast" { "cpu-fast" } else { "cpu" }, who: None, turkish, ambient: None })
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
    Server::Stt { accurate: purpose.is_speech() && quality != "fast" }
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

/// Küçük harfli, aksansız ve noktalamasız sözcükler, aralarında tek boşlukla.
fn plain_words(t: &str) -> String {
    let t = crate::browser::safety::fold(t);
    t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Metin bir komuttan tek harfle ayrılıyorsa o komut ("İbtal" → "iptal"). Komutun kendisi ve başka sözler için `None`.
fn near_command(text: &str) -> Option<&'static str> {
    let word: Vec<char> = plain_words(text).chars().collect();
    COMMANDS.into_iter().find(|c| {
        let c: Vec<char> = c.chars().collect();
        let start = word.iter().zip(&c).take_while(|(a, b)| a == b).count();
        let end = word[start..].iter().rev().zip(c[start..].iter().rev()).take_while(|(a, b)| a == b).count();
        word.len().max(c.len()) - start - end == 1
    })
}

/// Konuşma Türkçe değil mi? Oyundaki ve videodaki kişilerin İngilizce sözleri canlı sohbete gidiyordu. Kuşkuda "hayır" der:
/// Türkçe harf ya da sözcük geçen ve şarkı ya da film adı gibi büyük harflerle başlayan metinler kullanıcının sözü sayılır.
fn foreign(text: &str) -> bool {
    let words: Vec<&str> = text.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).collect();
    let low: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    // Gürültüden Vietnamca, Korece, Rusça video cümleleri de uyduruyor. Tek yabancı ad ("Señorita") bunun için yetmez.
    let alien = |w: &&&str| w.contains(|c: char| c.is_alphabetic() && !c.is_ascii() && !"çğıöşüÇĞİÖŞÜâîûÂÎÛé".contains(c));
    if words.iter().filter(alien).count() >= 2 {
        return true;
    }
    let turkish = |w: &String| TURKISH.contains(&w.as_str()) || w.contains("iyor") || w.contains("uyor");
    if text.contains(|c: char| "çğıöşüÇĞİÖŞÜâîû".contains(c)) || low.iter().any(turkish) {
        return false;
    }
    if let [word] = low.as_slice() {
        return ["greetings", "traveler", "traveller", "stranger"].contains(&word.as_str());
    }
    let capital = |w: &&&str| w.chars().enumerate().all(|(i, c)| c.is_uppercase() == (i == 0));
    let mut long = words.iter().filter(|w| w.chars().count() >= 4).peekable();
    // "Greetings, Traveler." ad değil, seslenmedir; "The Good, the Bad and the Ugly" gibi uzun adlarda virgül olabilir.
    let call = text.contains(',') && words.len() <= 3;
    if !call && long.peek().is_some() && long.all(|w| capital(&w)) && words.iter().filter(capital).count() >= 2 {
        return false;
    }
    let sure = words.iter().zip(&low).filter(|(w, l)| **w == "I" || ENGLISH.contains(&l.as_str())).count();
    let maybe = words.iter().zip(&low).filter(|(w, l)| **w != "I" && ENGLISH_MAYBE.contains(&l.as_str())).count();
    sure >= 1 && sure + maybe >= 2 && (sure + maybe) * 4 >= words.len()
}

/// Sürekli dinleyen canlı sohbette kullanıcının sözü sayılmayan kayıt: Türkçe olmayan konuşma, bütünüyle bir video vedası ya da
/// kalabalık uğultusundan ve yaratık seslerinden uydurulmuş bir söz. Uydurulan söz Türkçedir ("Tamam, bu ne?"), kayıt değildir.
/// Yabancı konuşma da Türkçe yazılabilir ("Yes" → "Evet.", 0,001).
pub fn not_the_user(t: &Transcript, doubt: Doubt) -> bool {
    let words = plain_words(&t.text);
    let answer = |w: &str| w.parse::<u32>().is_ok() || SHORT_ANSWERS.split_whitespace().any(|a| a == w);
    let alone = few_words(&words) && words.split(' ').all(answer);
    let limit = match doubt {
        Doubt::Keep => LANGUAGE_MIN,
        Doubt::KeepAnswers if alone => LANGUAGE_MIN,
        Doubt::Drop if alone => LANGUAGE_WORD,
        _ => LANGUAGE_SURE,
    };
    foreign(&t.text) || FAREWELL.is_match(&words) || (!words.is_empty() && t.turkish.is_some_and(|p| p < limit))
}

/// Türkçe olduğu kuşkulu söz ne olsun?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doubt {
    /// Geçer: aynı söz az önce de kuşkuluydu.
    Keep,
    /// Elenir; tek başına da söylenen sözcükler geçer (uzaktan "Merhaba" 0,007, "Evet" 0,013).
    KeepAnswers,
    /// Gürültülü ortam: onların en kuşkulusu da elenir (kalabalık uğultusundan "Tamam, tamam." 0,007; kısık "Merhaba" 0,034).
    Drop,
}

impl Doubt {
    pub fn parse(s: &str) -> Self {
        match s {
            "keep" => Self::Keep,
            "drop" => Self::Drop,
            _ => Self::KeepAnswers,
        }
    }
}

fn few_words(plain: &str) -> bool {
    plain.split(' ').count() < 3
}

/// Whisper'ın uydurduğu cümleleri, söz olmayan sesleri, [BLANK_AUDIO] gibi işaretleri ve bütün sözü saran tırnağı siler.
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
        let words = plain_words(sentence);
        if !INVENTED.is_match(&words) && !SOUND_ONLY.is_match(&words) {
            kept.push_str(sentence);
        }
        rest = tail;
    }
    let t = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = DAY_QUESTION.replace_all(&t, "${1}n ne?");
    let t = t.trim_start_matches(|c: char| c == '.' || c == ',' || c == '?' || c == '!' || c.is_whitespace());
    // Bazı sözleri bütünüyle tırnak içinde yazıyor (''Yarın hava nasıl olacak?''), bazılarının sonuna fazladan bir tırnak koyuyor.
    let bare = |q: &str| match t.matches(q).count() {
        2 => t.strip_prefix(q)?.strip_suffix(q),
        n if n % 2 == 1 => t.strip_suffix(q).or_else(|| t.strip_prefix(q)),
        _ => None,
    };
    bare("''").or_else(|| bare("\"")).unwrap_or(t).to_string()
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
        let e = v.transcribe_with(&wav, Ask::wav(Purpose::Early), false, &|| {}).await.unwrap_err();
        assert!(e.to_string().contains("atlandı"), "{e}");
        // Bitmiş söz ise motoru ister (burada ses paketi kurulu değil).
        let e = v.transcribe_with(&wav, Ask::wav(Purpose::Speech), false, &|| {}).await.unwrap_err();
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
        let secs = Duration::from_secs_f64;
        let idle = Some(secs(3.0));
        // Boşta: kısa kayıt ~0,5 sn, 20 sn'lik kayıt ~1,5 sn; sınırı aşmaz.
        assert!(gpu_limit(3.0, idle) > secs(0.6));
        assert!(gpu_limit(20.0, idle) > secs(1.5));
        // Ekran kartı model sunucusuyla meşgulken: 3 sn'lik kayıt 15 sn, 20 sn'lik kayıt 14 sn; sınırı aşar.
        for cpu in [None, idle, Some(secs(7.4)), Some(secs(60.0))] {
            assert!(gpu_limit(3.0, cpu) < secs(15.0));
            assert!(gpu_limit(20.0, cpu) < secs(14.0));
        }
        // Oyun açıkken GPU 1-5 sn'de, işlemci 7,4 sn'de çevirir: yarış geç başlar; motor yüklü değilse daha da geç.
        assert_eq!(gpu_limit(2.0, idle), secs(2.5));
        assert!(gpu_limit(2.0, Some(secs(7.4))) > secs(3.5));
        assert!(gpu_limit(2.0, None) >= secs(5.0));
    }

    #[test]
    fn a_nearly_full_memory_does_not_get_the_cpu_engine() {
        assert!(room_for_cpu(None)); // ölçülemeyen sistemde engel yok
        assert!(room_for_cpu(Some(8 << 30)));
        assert!(!room_for_cpu(Some(1 << 30)));
    }

    /// Verilen süre bekleyip sabit metin döndüren tek iş parçacıklı sahte konuşma tanıma sunucusu.
    fn fake_server(delay: Duration, text: &'static str) -> (u16, Arc<AtomicU32>) {
        fake_server_with(delay, move |_| text)
    }

    /// Aynısı; yanıtı isteğin gövdesine göre `answer` seçer.
    fn fake_server_with(delay: Duration, answer: impl Fn(&str) -> &'static str + Send + 'static) -> (u16, Arc<AtomicU32>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let jobs = Arc::new(AtomicU32::new(0));
        let n = Arc::clone(&jobs);
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let (mut buf, mut got) = (vec![0u8; 1 << 16], Vec::new());
                // Başlıklar ve gövde bütünüyle okunur.
                loop {
                    let k = c.read(&mut buf).unwrap_or(0);
                    got.extend_from_slice(&buf[..k]);
                    let head = got.windows(4).position(|w| w == b"\r\n\r\n");
                    let len = head.and_then(|h| {
                        let s = String::from_utf8_lossy(&got[..h]).to_lowercase();
                        s.lines().find_map(|x| x.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()))
                    });
                    if k == 0 || head.zip(len).is_some_and(|(h, n)| got.len() >= h + 4 + n) {
                        break;
                    }
                }
                n.fetch_add(1, Ordering::Relaxed);
                std::thread::sleep(delay);
                let text = answer(&String::from_utf8_lossy(&got));
                let body = format!("{{\"text\":\"{text}\"}}");
                let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        (port, jobs)
    }

    fn slot_for(paths: &Paths, port: u16) -> Srv {
        let (prog, args): (&str, Vec<String>) =
            if cfg!(windows) { ("cmd.exe", vec!["/C".into(), "exit 0".into()]) } else { ("sh", vec!["-c".into(), "exit 0".into()]) };
        let (_child, kill) = crate::proc::spawn(&mut crate::proc::command(paths, prog, &args)).unwrap();
        Srv { port, kill, key: String::new(), used: Instant::now() }
    }

    /// Oyun açıkken: ekran kartı gecikir ama işlemciden çabuk bitirir. Sözler işlemcinin kuyruğunda birikmemeli.
    #[tokio::test]
    async fn a_slow_cpu_engine_does_not_collect_a_queue() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::with_data_dir(dir.path().to_path_buf());
        let v = Voice::new(paths.clone());
        let (gpu, gpu_jobs) = fake_server(Duration::from_millis(900), "ekran");
        let (cpu, cpu_jobs) = fake_server(Duration::from_millis(3000), "islemci");
        *v.gpu.lock().unwrap() = Some(slot_for(&paths, gpu));
        *v.stt.lock().unwrap() = Some(slot_for(&paths, cpu));
        // Ses paketi kurulu görünsün.
        std::fs::create_dir_all(paths.pyenv_python().parent().unwrap()).unwrap();
        std::fs::write(paths.pyenv_python(), b"").unwrap();
        std::fs::write(paths.pyenv().join(".feride-voice"), b"").unwrap();
        assert!(v.installed());
        let wav = base64::engine::general_purpose::STANDARD.encode(silent_wav(300));
        let no_start = || {};
        // Uzun istem okunuyor (gpu_busy): işlemci motoru boşta, yalnızca o kullanılır.
        let started = Instant::now();
        let t = v.transcribe_with(&wav, Ask::wav(Purpose::Speech), true, &no_start);
        // İşlemci doluyken gelen ikinci söz onun arkasında beklemez: iki motor yarışır, ekran kartı önce bitirir.
        let u = async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let r = v.transcribe_with(&wav, Ask::wav(Purpose::Speech), true, &no_start).await;
            (r, started.elapsed())
        };
        let (t, (u, took)) = tokio::join!(t, u);
        assert_eq!(t.unwrap().text, "islemci");
        assert_eq!(u.unwrap().text, "ekran");
        assert!(took < Duration::from_millis(2500), "{took:?}");
        assert_eq!((gpu_jobs.load(Ordering::Relaxed), cpu_jobs.load(Ordering::Relaxed)), (1, 1));
        assert!(!v.gpu_slow(), "yarışı ekran kartı kazandı: yavaş sayılmamalı");
        assert!(v.cpu_time().unwrap() >= Duration::from_millis(2900));
    }

    /// Yarışı kaybeden işlemci çevirisi sunucuda sürer: bitene kadar yenisi gönderilmez.
    #[tokio::test]
    async fn an_abandoned_cpu_job_keeps_the_engine_busy() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::with_data_dir(dir.path().to_path_buf());
        let v = Voice::new(paths.clone());
        let (cpu, jobs) = fake_server(Duration::from_millis(1200), "islemci");
        *v.stt.lock().unwrap() = Some(slot_for(&paths, cpu));
        assert!(v.cpu_free());
        let wav = silent_wav(300);
        let job = v.transcribe_cpu(cpu, "", &wav, Ask::wav(Purpose::Speech));
        assert!(tokio::time::timeout(Duration::from_millis(300), job).await.is_err());
        assert!(!v.cpu_free(), "sunucu hâlâ o kaydı işliyor");
        let waited = Instant::now();
        while !v.cpu_free() && waited.elapsed() < Duration::from_secs(20) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(v.cpu_free());
        assert!(waited.elapsed() > Duration::from_millis(400), "kilit çeviri bitmeden açıldı");
        assert_eq!(jobs.load(Ordering::Relaxed), 1);
    }

    /// Sohbette ipucu verilmez (gürültüden söz uydurtuyor); kısa komut ipucu yalnızca neredeyse doğru yazılmış komutta denenir.
    #[tokio::test]
    async fn hints_do_not_turn_noise_into_words() {
        let dir = tempfile::tempdir().unwrap();
        let v = Voice::new(Paths::with_data_dir(dir.path().to_path_buf()));
        let empty = "name=\"prompt\"\r\n\r\n\r\n";
        let heard = async |port, wav: &[u8], purpose| v.transcribe_gpu(port, "", wav, Ask::wav(purpose)).await.unwrap().text;
        // Gürültü: ipucu verilirse "Hayır." uydurulur.
        let (port, jobs) = fake_server_with(Duration::ZERO, move |b| if b.contains(empty) { "Altyazı M.K." } else { "Hayır." });
        let short = silent_wav(900);
        for p in [Purpose::Speech, Purpose::Early, Purpose::Check] {
            assert_eq!(heard(port, &short, p).await, "");
        }
        assert_eq!(jobs.load(Ordering::Relaxed), 3, "boş sonuç ipucuyla yeniden çevrilmemeli");
        // Uyandırma denetimi sunucunun kendi ipucunu kullanır.
        assert_eq!(heard(port, &short, Purpose::Wake).await, "Hayır.");
        // "İbtal": komuta çok yakın, ipucuyla doğrulanır. Uzun kayıtta ikinci çeviri yok.
        let (port, jobs) = fake_server_with(Duration::ZERO, |b| if b.contains("Yeter. İptal.") { "İptal." } else { "İbtal" });
        assert_eq!(heard(port, &short, Purpose::Speech).await, "İptal.");
        assert_eq!(jobs.load(Ordering::Relaxed), 2);
        assert_eq!(heard(port, &silent_wav(2500), Purpose::Speech).await, "İbtal");
        assert_eq!(jobs.load(Ordering::Relaxed), 3);
        // İpucu başka bir komut duyuyorsa ilk çeviri kalır; komut olmayan söz yeniden çevrilmez.
        let (port, _) = fake_server_with(Duration::ZERO, |b| if b.contains("Yeter. İptal.") { "Hayır." } else { "Dar." });
        assert_eq!(heard(port, &short, Purpose::Speech).await, "Dar.");
        let (port, jobs) = fake_server(Duration::ZERO, "Merhaba.");
        assert_eq!(heard(port, &short, Purpose::Speech).await, "Merhaba.");
        assert_eq!(jobs.load(Ordering::Relaxed), 1);
        // Feride konuşurken söylenen kısa söz: onun sesiyle karışınca ipuçsuz çeviri boş çıkabiliyor, komut ipucu kullanılır.
        let (port, jobs) = fake_server_with(Duration::ZERO, move |b| if b.contains(empty) { "Altyazı M.K." } else { "Dur." });
        assert_eq!(heard(port, &short, Purpose::Word).await, "Dur.");
        assert_eq!(jobs.load(Ordering::Relaxed), 1);
        // İpucunun gürültüden yazdığı "iptal" doğrulanmaz; gerçekten söylenen doğrulanır.
        let (port, jobs) = fake_server_with(Duration::ZERO, move |b| if b.contains(empty) { "Altyazı M.K." } else { "İptal." });
        assert_eq!(heard(port, &short, Purpose::Word).await, "");
        assert_eq!(jobs.load(Ordering::Relaxed), 2);
        let (port, _) = fake_server_with(Duration::ZERO, move |b| if b.contains(empty) { "İbtal" } else { "İptal." });
        assert_eq!(heard(port, &short, Purpose::Word).await, "İptal.");
    }

    #[test]
    fn near_commands() {
        assert_eq!(near_command("İbtal"), Some("iptal"));
        assert_eq!(near_command("Sıs."), Some("sus"));
        assert_eq!(near_command("Durr!"), Some("dur"));
        assert_eq!(near_command("Haır"), Some("hayir"));
        for t in ["İptal.", "Dur.", "Hayır.", "", "Merhaba.", "Evet.", "Dört", "Bir", "Dur artık."] {
            assert_eq!(near_command(t), None, "{t}");
        }
    }

    #[test]
    fn speech_in_another_language() {
        for t in [
            "Greetings, traveler. The road ahead is dangerous.",
            "\"You there, have you seen my brother?\"",
            "Take this letter to the captain before nightfall.",
            "Fresh fish, the finest catch on the coast.",
            "\"SOMETHING STIRRES BENEAT THE OLD RUINS.\"",
            "No, no, no. Not again.",
            "It is done.",
            "Leave me alone.",
            "I cannot believe you made it back alive.",
            "Greetings, Traveler.",
            "Well met.",
            "Good day, stranger.",
            "Greetings.",
            "Hãy subscribe cho kênh Ghiền Mì Gõ Để không bỏ lỡ những video hấp dẫn",
            "Спасибо за просмотр!",
            "시청해주셔서 감사합니다.",
        ] {
            assert!(foreign(t), "{t}");
        }
        // Türkçe sözler, komutlar, şarkı, film ve program adları.
        for t in [
            "",
            "Dur.",
            "Yes.",
            "On",
            "Bana bir film bul",
            "Can on dakika sonra ara",
            "Her sabah haberleri oku",
            "Not al",
            "We Will Rock You",
            "The Lord of the Rings",
            "Let It Be",
            "Spotify'da The Sound of Silence oynat",
            "The Elder Scrolls Online'i kapat",
            "How I Met Your Mother",
            "commit at ve push et",
            "git push origin main",
            "Python'da for",
            "Yarın hava nasıl olacak?",
            "Señorita",
            "Señorita şarkısını aç",
            "Beyoncé dinlet",
        ] {
            assert!(!foreign(t), "{t}");
        }
    }

    fn heard(text: &str, turkish: Option<f32>) -> Transcript {
        Transcript { text: text.into(), engine: "gpu", who: None, turkish, ambient: None }
    }

    #[test]
    fn video_farewells_in_live_chat() {
        for t in ["Allah'a emanet olun.", "Kendinize iyi bakın, hoşça kalın.", "Hoşçakalın.", "Greetings, Traveler.", "abone ol"] {
            assert!(not_the_user(&heard(t, None), Doubt::Keep), "{t}");
        }
        let said = ["Hoşça kal.", "Allah'a emanet ol.", "Kendine iyi bak.", "Mektubun sonuna hoşça kalın yaz.", "Kanala abone ol düğmesi ekle.", ""];
        for t in said {
            assert!(!not_the_user(&heard(t, None), Doubt::KeepAnswers), "{t}");
        }
    }

    /// Kalabalık uğultusundan uydurulan söz Türkçedir, kayıt değildir. Dile bakılmadıysa söz elenmez.
    #[test]
    fn words_invented_from_a_crowd() {
        for (t, p) in [("-Tamam, bu ne? -Tamam, bu ne?", 0.0), ("Teşekkürler.", 0.001), ("Şarkı söylüyor.", 0.0)] {
            assert!(not_the_user(&heard(t, Some(p)), Doubt::Keep), "{t}");
            assert!(!not_the_user(&heard(t, None), Doubt::KeepAnswers), "{t}");
        }
        // Kuşkulu söz de elenir; tek başına da söylenen sözcüklerin yalnızca en kuşkulusu, o da gürültülü ortamda.
        for (t, p) in [("Bir hatla ayette.", 0.03), ("GitHub'a push et.", 0.02), ("O.", 0.01), ("Hırmızı.", 0.02)] {
            assert!(!not_the_user(&heard(t, Some(p)), Doubt::Keep), "{t}");
            assert!(not_the_user(&heard(t, Some(p)), Doubt::KeepAnswers), "{t}");
        }
        for (t, p) in [("Evet.", 0.013), ("Tamam.", 0.0065), ("Dur!", 0.011), ("Yarın hava nasıl olacak?", 0.94), ("", 0.0)] {
            assert!(!not_the_user(&heard(t, Some(p)), Doubt::KeepAnswers), "{t}");
        }
        for (t, p, noise) in [("Tamam, tamam.", 0.0073, true), ("Merhaba.", 0.034, false), ("Hırmızı.", 0.034, true)] {
            assert_eq!(not_the_user(&heard(t, Some(p)), Doubt::Drop), noise, "{t}");
        }
        for (t, p) in [("Merhaba.", 0.007), ("Salı.", 0.02), ("İkisi de.", 0.01), ("15", 0.01), ("Işığı kapat.", 0.02), ("Kırmızı.", 0.02)] {
            assert!(!not_the_user(&heard(t, Some(p)), Doubt::KeepAnswers), "{t}");
        }
    }

    /// Kaydın diline yalnızca söz çıkınca bakılır. Cümlede en olası dil Türkçeyse yeter; değilse ve bir iki sözcükte olasılığın
    /// kendisi istenir.
    #[tokio::test]
    async fn the_language_is_checked_only_for_words() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::with_data_dir(dir.path().to_path_buf());
        let v = Voice::new(paths.clone());
        let name_only = "name=\"no_language_probabilities\"\r\n\r\ntrue";
        let (port, jobs) = fake_server_with(Duration::ZERO, move |b| {
            assert!(b.contains("name=\"detect_language\"\r\n\r\ntrue"), "çeviri istenmemeli");
            match b.contains(name_only) {
                true => r#"","language":"english","x":""#,
                false => r#"","language":"english","language_probabilities":{"en":0.7,"tr":0.25,"is":0.04},"x":""#,
            }
        });
        *v.gpu.lock().unwrap() = Some(slot_for(&paths, port));
        let wav = base64::engine::general_purpose::STANDARD.encode(silent_wav(900));
        let turkish = async |text: &str| {
            let mut t = heard(text, None);
            v.check_language(&wav, &mut t).await;
            t.turkish
        };
        assert_eq!(turkish("Evet.").await, Some(0.25));
        assert_eq!(jobs.load(Ordering::Relaxed), 1);
        assert_eq!(turkish("Let It Be şarkısını aç.").await, Some(0.25));
        assert_eq!(jobs.load(Ordering::Relaxed), 3);
        for t in ["", "Take this letter to the captain before nightfall."] {
            assert_eq!(turkish(t).await, None, "{t}");
        }
        assert_eq!(jobs.load(Ordering::Relaxed), 3);
        let (port, jobs) = fake_server_with(Duration::ZERO, move |b| {
            assert!(b.contains(name_only));
            r#"","language":"turkish","x":""#
        });
        *v.gpu.lock().unwrap() = Some(slot_for(&paths, port));
        assert_eq!(turkish("Yarın hava nasıl olacak?").await, Some(1.0));
        assert_eq!(jobs.load(Ordering::Relaxed), 1);
        // Arkasında başkaları konuşurken söylenen Türkçe.
        let (port, _) = fake_server_with(Duration::ZERO, |_| r#"","language":"icelandic","language_probabilities":{"is":0.75,"tr":0.125},"x":""#);
        *v.gpu.lock().unwrap() = Some(slot_for(&paths, port));
        assert_eq!(turkish("Ekonomik kriz yüzünden yaz tatiline çıkamıyor musunuz?").await, Some(1.0));
        assert_eq!(turkish("Evet.").await, Some(0.875));
        // Motor o anda yoksa bakılamaz; söz elenmez.
        *v.gpu.lock().unwrap() = None;
        assert_eq!(turkish("Evet.").await, None);
    }

    #[test]
    fn transcript_cleanup() {
        assert_eq!(clean_transcript(" [BLANK_AUDIO]"), "");
        assert_eq!(clean_transcript(" Merhaba, beni duyabiliyor musun?"), "Merhaba, beni duyabiliyor musun?");
        assert_eq!(clean_transcript("''Yarın İstanbul'da hava nasıl olacak?''"), "Yarın İstanbul'da hava nasıl olacak?");
        assert_eq!(clean_transcript("''Nasılsın?'' diye cevap ver.''"), "''Nasılsın?'' diye cevap ver.");
        assert_eq!(clean_transcript("Ona \"geliyorum\" yaz."), "Ona \"geliyorum\" yaz.");
        assert_eq!(clean_transcript("\"Bana bir hikaye anlat.\""), "Bana bir hikaye anlat.");
        assert_eq!(clean_transcript("\"Evet\" yaz, altına \"hayır\""), "\"Evet\" yaz, altına \"hayır\"");
        assert_eq!(clean_transcript("Altyazı M.K."), "");
        assert_eq!(clean_transcript("Awww. Huuu!"), "");
        assert_eq!(clean_transcript("Altyazı M."), "");
        assert_eq!(clean_transcript("Yarın hava nasıl olacak? Altyazı M."), "Yarın hava nasıl olacak?");
        assert_eq!(clean_transcript("Çeviri ve Altyazı M.K."), "");
        assert_eq!(clean_transcript("Altya."), "");
        assert_eq!(clean_transcript("Altyapı hazır."), "Altyapı hazır.");
        assert_eq!(clean_transcript("Tamam. (müzik)"), "Tamam.");
        assert_eq!(clean_transcript("Bugün günlerde anne."), "Bugün günlerden ne?");
        assert_eq!(clean_transcript("Günlerde anne? Saat kaç?"), "Günlerden ne? Saat kaç?");
        for t in ["O günlerde annemle kalıyordum.", "O günlerde anne babalar masal anlatırdı.", "Zor günlerde anne, baba hep yanımdaydı."] {
            assert_eq!(clean_transcript(t), t);
        }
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
            "Videoyu beğenmeyi unutmayın.",
            "Bu dizinin sesli betimlemesi TRT tarafından yaptırılmıştır.",
            "Aaaaaaaaaaaah!",
            "MMMMMMMMMM.",
            "Hımm.",
            "Ah.",
            "Ha ha ha.",
            "Hahaha! Altyazı M.K.",
            "- Huuu!",
            "Awww.",
            "-Oooh!",
            "Hoo hoo.",
        ] {
            assert_eq!(clean_transcript(t), "", "{t}");
        }
        assert_eq!(clean_transcript("Yarın hava nasıl olacak? İzlediğiniz için teşekkür ederim."), "Yarın hava nasıl olacak?");
        // Aynı sözcüklerin geçtiği gerçek cümlelere dokunulmaz.
        for t in [
            "Bu videoya altyazı ekle.",
            "Şu metnin çevirisini yap, sonuna izlediğiniz için teşekkür ederim yaz.",
            "Müzik aç.",
            "Sesli betimleme nedir?",
            "Toplantı yarın saat onda. Hoşça kalın.",
            "Teşekkür ederim.",
            "Ama neden?",
            "Hem de nasıl.",
            "Hı hı.",
            "He.",
            "Aa, tamam.",
            "Hayııır!",
            "Suuus!",
            "Saat 9.30'da toplantım var. Bana hatırlat",
            "Abone olduğum siteleri listele.",
        ] {
            assert_eq!(clean_transcript(t), t);
        }
    }
}
