//! Kullanıcı ayarları (`~/.feride/config.toml`).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeMode {
    /// Belleği ölç, en iyi yerleşimi seç.
    #[default]
    Auto,
    /// Tamamı GPU'da.
    Gpu,
    /// MoE uzmanları RAM'de, kalanı GPU'da.
    Hybrid,
    /// Yalnızca işlemci.
    Cpu,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Salt okunur: ajan inceler ve plan yapar, hiçbir şeyi değiştirmez.
    Plan,
    /// Okuma dışındaki her işlem için sor.
    Ask,
    /// Çalışma alanındaki dosya düzenlemelerine izin ver; komutları sor.
    #[default]
    AutoEdit,
    /// Hiçbir şey sorulmaz (yıkıcı komutlar yine engellenir).
    FullAuto,
}

/// Düşünce seviyesi (aç/kapa değil, kademeli): model yanıtlamadan önce ne kadar düşünsün. Yerel modelde llama-server'a
/// istek başına düşünme bütçesi (`thinking_budget_tokens`) ve şablon destekliyorsa `reasoning_effort` olarak gider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingLevel {
    /// Düşünmeden, en hızlı.
    #[default]
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl ThinkingLevel {
    pub const ALL: [ThinkingLevel; 6] =
        [ThinkingLevel::Minimal, ThinkingLevel::Low, ThinkingLevel::Medium, ThinkingLevel::High, ThinkingLevel::Xhigh, ThinkingLevel::Max];

    /// Bu seviyenin düşünme bütçesi (token): 0 = düşünmeden, -1 = sınırsız.
    pub fn budget(self) -> i32 {
        match self {
            ThinkingLevel::Minimal => 0,
            ThinkingLevel::Low => 1024,
            ThinkingLevel::Medium => 4096,
            ThinkingLevel::High => 8192,
            ThinkingLevel::Xhigh => 16384,
            ThinkingLevel::Max => -1,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ThinkingLevel::Minimal => "minimal",
            ThinkingLevel::Low => "low",
            ThinkingLevel::Medium => "medium",
            ThinkingLevel::High => "high",
            ThinkingLevel::Xhigh => "xhigh",
            ThinkingLevel::Max => "max",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThinkingLevel::Minimal => "En az (düşünmeden)",
            ThinkingLevel::Low => "Düşük",
            ThinkingLevel::Medium => "Orta",
            ThinkingLevel::High => "Yüksek",
            ThinkingLevel::Xhigh => "Çok yüksek",
            ThinkingLevel::Max => "En yüksek",
        }
    }

    /// İngilizce adlar ve Türkçe karşılıkları ("dusuk", "çok yüksek", "en_yuksek" …).
    pub fn parse(s: &str) -> Option<Self> {
        let t: String = s
            .trim()
            .to_lowercase()
            .chars()
            .map(|c| match c {
                'ç' => 'c',
                'ğ' => 'g',
                'ı' => 'i',
                'ö' => 'o',
                'ş' => 's',
                'ü' => 'u',
                ' ' | '-' => '_',
                c => c,
            })
            .collect();
        Some(match t.as_str() {
            "minimal" | "min" | "none" | "off" | "en_az" | "kapali" | "yok" | "dusunmeden" => ThinkingLevel::Minimal,
            "low" | "dusuk" | "az" => ThinkingLevel::Low,
            "medium" | "med" | "orta" => ThinkingLevel::Medium,
            "high" | "yuksek" => ThinkingLevel::High,
            "xhigh" | "x_high" | "cok_yuksek" => ThinkingLevel::Xhigh,
            "max" | "maximum" | "en_yuksek" | "maksimum" | "azami" => ThinkingLevel::Max,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: String,
    pub theme: String,
    pub workspace: Option<PathBuf>,
    pub recent_workspaces: Vec<PathBuf>,
    pub model: ModelSettings,
    pub provider: ProviderSettings,
    pub agent: AgentSettings,
    pub voice: VoiceSettings,
    pub editor: EditorSettings,
    pub disabled_skills: Vec<String>,
    pub updates: UpdateSettings,
    pub browser: BrowserSettings,
    pub computer: ComputerSettings,
    pub telegram: TelegramSettings,
    pub expert: ExpertSettings,
    pub window: WindowSettings,
}

/// Orkestratör + uzman: ana model (orkestratör) günlük sohbeti, planı ve yönlendirmeyi yapar; zor işleri (derin kod
/// mühendisliği, matematik, bilim, siber güvenlik) `uzmana_danis` aracıyla ayrı bir uzman modele verir.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ExpertSettings {
    /// auto: ana model hızlı bir MoE ise diskteki en uygun büyük yoğun model uzman olur | manual: `model` | off
    pub mode: String,
    /// Elle seçilmiş uzman modelin tam yolu (mode = manual).
    pub model: Option<PathBuf>,
    /// Uzmanın varsayılan düşünce seviyesi (orkestratör görev başına değiştirebilir).
    pub level: ThinkingLevel,
    /// Uzman bu kadar dakika kullanılmazsa kapatılır (belleği geri verir); 0 = iş bitince hemen kapat.
    pub idle_minutes: u32,
}

impl Default for ExpertSettings {
    fn default() -> Self {
        Self { mode: "auto".into(), model: None, level: ThinkingLevel::High, idle_minutes: 10 }
    }
}

/// Telegram'dan Feride'ye görev verme (bkz. `telegram`). Bot anahtarı ayarlarda değil, şifreli sır deposunda
/// (`telegram_bot_token`) tutulur.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramSettings {
    pub enabled: bool,
    /// Bota yazabilen Telegram hesapları (eşleştirme koduyla eklenir). Başka hesapların mesajları yok sayılır.
    pub allowed_users: Vec<TelegramUser>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramUser {
    /// Telegram'ın sayısal kullanıcı kimliği (özel sohbette sohbet kimliğiyle aynıdır).
    pub id: i64,
    /// Gösterim için ad (ör. "Aytuğ (@kullanici)").
    pub name: String,
}

/// FerIDE'nin kontrol ettiği tarayıcı (bkz. `browser`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserSettings {
    /// Ajan tarayıcıyı `browser` aracıyla kullanabilsin.
    pub enabled: bool,
    /// auto | chrome | edge | brave | chromium | custom
    pub kind: String,
    /// kind = custom: tarayıcı programının yolu.
    pub path: Option<PathBuf>,
    /// auto | embedded | chrome — "auto": FerIDE penceresinin içinde (Windows masaüstü), yoksa ayrı pencerede.
    pub engine: String,
}

/// Ajanın bilgisayarı kullanması (`computer` aracı: ekranı görme, fare ve klavye). Şimdilik Windows'ta.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ComputerSettings {
    pub enabled: bool,
    /// fast | balanced | deliberate — fare imlecinin hedefe gidiş hızı ve işlemler arası bekleme.
    pub speed: String,
}

impl Default for ComputerSettings {
    fn default() -> Self {
        Self { enabled: true, speed: "balanced".into() }
    }
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self { enabled: true, kind: "auto".into(), path: None, engine: "auto".into() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// GitHub'daki yeni sürümleri arka planda denetle, indir ve kur (yeniden başlatınca geçerli olur).
    pub auto: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { auto: true }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "tr".into(),
            theme: "dark".into(),
            workspace: None,
            recent_workspaces: vec![],
            model: ModelSettings::default(),
            provider: ProviderSettings::default(),
            agent: AgentSettings::default(),
            voice: VoiceSettings::default(),
            editor: EditorSettings::default(),
            disabled_skills: vec![],
            updates: UpdateSettings::default(),
            browser: BrowserSettings::default(),
            computer: ComputerSettings::default(),
            telegram: TelegramSettings::default(),
            expert: ExpertSettings::default(),
            window: WindowSettings::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSettings {
    /// Pencere X ile kapatılınca FerIDE sistem tepsisinde çalışmayı sürdürür; kapalıysa tamamen kapanır.
    pub close_to_tray: bool,
    /// Pencere açık değilken Feride'nin durumunu ekranın üst ortasında beliren renkli bulutsuyla göster (Windows).
    pub nebula: bool,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self { close_to_tray: true, nebula: true }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelSettings {
    /// Seçili GGUF dosyasının tam yolu.
    pub selected: Option<PathBuf>,
    pub compute_mode: ComputeMode,
    /// 0 = otomatik.
    pub context: u32,
    /// Modellerin arandığı ek klasörler.
    pub extra_dirs: Vec<PathBuf>,
    /// llama.cpp derlemesi: auto | vulkan | cuda | cpu | hip | metal
    pub backend: String,
    /// Elle seçilmiş llama-server yolu (boşsa FerIDE'nin kurduğu kullanılır).
    pub server_path: Option<PathBuf>,
    /// Açılışta seçili modeli otomatik başlat.
    pub auto_start: bool,
    /// Model Merkezi'nden model indirirken görsel adaptörü (mmproj) de indir (kullanıcının son seçimi).
    pub download_vision: bool,
    /// Hızlandırma (spekülatif çözme): auto = model kendi MTP katmanını taşıyorsa (ör. Qwen 3.5 ve sonrası) onunla
    /// tahmin edip doğrular (ölçülen: 1,5–2 kat hızlı üretim, ek indirme yok, ~2,5 GB ek bellek) | off = kapalı.
    pub speculative: String,
}

impl Default for ModelSettings {
    fn default() -> Self {
        Self {
            selected: None,
            compute_mode: ComputeMode::Auto,
            context: 0,
            extra_dirs: vec![],
            backend: "auto".into(),
            server_path: None,
            auto_start: false,
            download_vision: true,
            speculative: "auto".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSettings {
    /// local = FerIDE'nin yönettiği llama-server; openai = OpenAI uyumlu uzak/yerel uç nokta.
    pub kind: String,
    pub base_url: String,
    pub model: String,
    /// Uzak uç nokta için bağlam sınırı (yerelde sunucudan okunur).
    pub context: u32,
}

impl Default for ProviderSettings {
    fn default() -> Self {
        Self { kind: "local".into(), base_url: String::new(), model: String::new(), context: 32768 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    pub permission_mode: PermissionMode,
    /// Bir görevde en fazla model adımı; 0 = sınırsız.
    pub max_steps: u32,
    pub temperature: f32,
    /// Eski aç/kapa düşünme ayarı (5.4.33 öncesi). `thinking_level` boşsa seviye bundan türetilir.
    pub thinking: bool,
    /// Düşünce seviyesi; boşsa eski `thinking` ayarından türetilir (açık → En yüksek, kapalı → En az).
    pub thinking_level: Option<ThinkingLevel>,
    /// Düşünme bütçesi (token): 0 = seviyeye göre (Otomatik), -1 = sınırsız, N = en fazla N token düşün.
    pub thinking_budget: i32,
    pub max_tool_output_chars: usize,
    /// auto | bash | powershell | cmd | sh
    pub shell: String,
    pub command_timeout_secs: u64,
    /// Ajan bir dosyayı yazınca/düzenleyince dilinin denetleyicisiyle hızlı hata denetimi (bkz. agent::checks).
    pub check_after_edit: bool,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            permission_mode: PermissionMode::AutoEdit,
            max_steps: 100,
            temperature: 0.6,
            thinking: false,
            thinking_level: None,
            thinking_budget: 0,
            max_tool_output_chars: 16_000,
            shell: "auto".into(),
            command_timeout_secs: 300,
            check_after_edit: true,
        }
    }
}

impl AgentSettings {
    /// Geçerli düşünce seviyesi.
    pub fn level(&self) -> ThinkingLevel {
        self.thinking_level.unwrap_or(if self.thinking { ThinkingLevel::Max } else { ThinkingLevel::Minimal })
    }

    /// Seviyeye ve bütçe ayarına göre düşünme bütçesi (token; 0 = düşünmeden, -1 = sınırsız).
    pub fn budget(&self) -> i32 {
        match self.level() {
            ThinkingLevel::Minimal => 0,
            l if self.thinking_budget == 0 => l.budget(),
            _ => self.thinking_budget.max(-1),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    pub enabled: bool,
    /// female (Feride — Ahenk Cep) | male (Piper DFKI)
    pub voice: String,
    pub speed: f32,
    pub auto_speak: bool,
    /// Konuşma tanıma: auto (= en doğru model, large-v3-turbo) | fast (small) | hybrid (small, emin değilse turbo)
    pub stt_quality: String,
    /// "Hey Feride" ile uyandırma: FerIDE açıkken (küçültülmüş olsa da) mikrofon dinlemede kalır; "Hey Feride" duyulunca
    /// Feride yanıt verip canlı sohbete geçer. Ses bilgisayardan çıkmaz.
    pub wake_word: bool,
    /// Her yerden çağırma kısayolu (Ctrl+Alt+Boşluk; doluysa Windows+Alt+Boşluk ya da Ctrl+Shift+Alt+F): hangi
    /// uygulamadaysanız Feride'yi dinlemeye geçirir.
    pub summon_hotkey: bool,
    /// Canlı sohbette yalnızca bu cihazda sesini tanıtan kişi dinlenir (bkz. `speaker`): başkasının sözü mesaj olmaz ama
    /// ekranda kalır. Ses tanıtılmadıysa etkisizdir.
    pub only_me: bool,
    /// `only_me` açıkken sesini tanıtan kişinin odadaki başka birine söylediği söze yanıt verilmez.
    pub addressee: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            voice: "female".into(),
            speed: 1.0,
            auto_speak: false,
            stt_quality: "auto".into(),
            wake_word: false,
            summon_hotkey: true,
            only_me: false,
            addressee: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorSettings {
    pub font_size: u32,
    pub tab_size: u32,
    pub word_wrap: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self { font_size: 14, tab_size: 4, word_wrap: false }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
                tracing::warn!("config.toml tam okunamadı, geçersiz değerlerin yerine varsayılanlar kullanılıyor: {e}");
                let _ = std::fs::copy(path, path.with_extension("toml.bozuk"));
                Self::salvage(&s)
            }),
            Err(_) => Settings::default(),
        }
    }

    /// Geçersiz değerler içeren ayar dosyasının okunabilen kısmı: tek bir bozuk değer (ör. daha yeni bir sürümün yazdığı
    /// bir seçenek) kullanıcının bütün ayarlarını sıfırlamasın.
    fn salvage(text: &str) -> Settings {
        let mut out = Settings::default();
        let table = serde_json::to_value(text.parse::<toml::Table>().unwrap_or_default()).unwrap_or_default();
        for (k, v) in table.as_object().into_iter().flatten() {
            if let Ok(s) = out.merged(&serde_json::json!({ k: v })) {
                out = s;
                continue;
            }
            for (k2, v2) in v.as_object().into_iter().flatten() {
                match out.merged(&serde_json::json!({ k: { k2: v2 } })) {
                    Ok(s) => out = s,
                    Err(e) => tracing::warn!("ayar yok sayıldı: {k}.{k2} ({e})"),
                }
            }
        }
        out
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = toml::to_string_pretty(self)?;
        crate::util::write_durable(path, text.as_bytes())
    }

    /// Arayüzden gelen kısmi JSON'u mevcut ayarların üzerine uygular.
    pub fn merged(&self, patch: &serde_json::Value) -> anyhow::Result<Settings> {
        let mut base = serde_json::to_value(self)?;
        crate::util::json_merge(&mut base, patch);
        Ok(serde_json::from_value(base)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_merge() {
        let s = Settings::default();
        let t = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&t).unwrap();
        assert_eq!(back.agent.permission_mode, PermissionMode::AutoEdit);
        let m = s.merged(&serde_json::json!({"agent": {"permission_mode": "plan"}, "theme": "light"})).unwrap();
        assert_eq!(m.agent.permission_mode, PermissionMode::Plan);
        assert_eq!(m.theme, "light");
        assert_eq!(m.agent.max_steps, 100);
    }

    #[test]
    fn thinking_level_comes_from_the_old_switch_until_chosen() {
        // 5.4.33 öncesi ayar dosyası: yalnızca aç/kapa vardı.
        let old: Settings = toml::from_str("[agent]\nthinking = true\n").unwrap();
        assert_eq!(old.agent.level(), ThinkingLevel::Max);
        assert_eq!(old.agent.budget(), -1);
        let off: Settings = toml::from_str("[agent]\nthinking = false\n").unwrap();
        assert_eq!(off.agent.level(), ThinkingLevel::Minimal);
        assert_eq!(off.agent.budget(), 0);
        // Seviye seçildikten sonra kaydedilip yeniden okunur; bütçe ayarı seviyeninkini geçersiz kılar.
        let m = off.merged(&serde_json::json!({"agent": {"thinking_level": "high"}})).unwrap();
        let back: Settings = toml::from_str(&toml::to_string_pretty(&m).unwrap()).unwrap();
        assert_eq!(back.agent.level(), ThinkingLevel::High);
        assert_eq!(back.agent.budget(), 8192);
        let b = back.merged(&serde_json::json!({"agent": {"thinking_budget": 5000}})).unwrap();
        assert_eq!(b.agent.budget(), 5000);
        // "En az" seviyesinde bütçe ayarı ne olursa olsun düşünülmez.
        let z = b.merged(&serde_json::json!({"agent": {"thinking_level": "minimal"}})).unwrap();
        assert_eq!(z.agent.budget(), 0);
        assert_eq!(ThinkingLevel::parse("Çok yüksek"), Some(ThinkingLevel::Xhigh));
        assert_eq!(ThinkingLevel::parse("en_yuksek"), Some(ThinkingLevel::Max));
        assert_eq!(ThinkingLevel::parse("orta"), Some(ThinkingLevel::Medium));
        assert_eq!(ThinkingLevel::parse("abc"), None);
        assert_eq!(Settings::default().expert.mode, "auto");
        assert_eq!(Settings::default().model.speculative, "auto");
    }

    #[test]
    fn one_bad_value_does_not_reset_everything() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("config.toml");
        std::fs::write(&f, "theme = \"light\"\nlanguage = 5\n[agent]\npermission_mode = \"yepyeni\"\nmax_steps = 7\n[voice]\nwake_word = true\n").unwrap();
        let s = Settings::load(&f);
        assert_eq!((s.theme.as_str(), s.language.as_str(), s.agent.max_steps), ("light", "tr", 7));
        assert_eq!(s.agent.permission_mode, PermissionMode::AutoEdit);
        assert!(s.voice.wake_word);
        assert!(dir.path().join("config.toml.bozuk").exists(), "asıl dosyanın yedeği kalmalı");
        // Hiç çözülemeyen dosya: varsayılanlar.
        std::fs::write(&f, "[[[ bozuk").unwrap();
        assert_eq!(Settings::load(&f).agent.max_steps, 100);
    }

    #[test]
    fn partial_file_uses_defaults() {
        let s: Settings = toml::from_str("theme = \"light\"\n[model]\ncontext = 8192\n").unwrap();
        assert_eq!(s.model.context, 8192);
        assert_eq!(s.model.backend, "auto");
        assert!(s.updates.auto, "eski ayar dosyalarında otomatik güncelleme açık olmalı");
    }
}
