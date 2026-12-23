//! Tur başına düşünme derinliği. Ayarlardaki düşünce seviyesi ve bütçesi, kullanıcının mesajındaki "hızlı cevap ver",
//! "derin düşün", "maksimum doğruluk" gibi isteklerle o tur için ayarlanır. Sohbet şablonuna giden seviye değişmez
//! (yerel sunucunun önbelleği korunur); yalnızca bu turun düşünme bütçesi değişir.

use crate::config::{Settings, ThinkingLevel};
use crate::llm::Thinking;
use regex::Regex;
use std::sync::LazyLock;

/// Kullanıcının mesajındaki düşünme isteği.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    /// "hızlı cevap ver": en fazla Düşük seviye kadar düşün.
    Fast,
    /// "derin düşün": en az Çok yüksek seviye kadar düşün.
    Deep,
    /// "maksimum doğruluk": sınırsız düşün.
    Max,
}

static MAX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(maksimum|azami|en yuksek|en iyi|tam) dogruluk|\b(maksimum|en derin\w*( sekilde)?|en iyi sekilde|en dikkatli sekilde) dusun").unwrap()
});
static DEEP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(derin|derinden|derinlemesine|iyice|iyi|dikkatlice|dikkatli|detayli|detayli bir sekilde|ayrintili|uzun uzun|enine boyuna|adim adim) dusun(\w*)",
    )
    .unwrap()
});
static FAST_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(hizli|hizlica|cabuk|cabucak|hemen) (bir )?(cevap|yanit)|\bdusunmeden (cevap|yanit|soyle|söyle)").unwrap());
/// "derin düşünmene gerek yok", "uzun uzun düşünme" gibi olumsuzlar.
static NEG_AFTER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\w+\s+){0,2}(gerek yok|gerekmez|lazim degil|istemiyorum)").unwrap());

/// Mesajdaki düşünme isteği (Türkçe harfler ve büyük/küçük fark yok sayılır).
pub fn hint(text: &str) -> Option<Hint> {
    let t = crate::browser::safety::fold(text);
    let negated = |end: usize| NEG_AFTER_RE.is_match(&t[end..]);
    if let Some(m) = MAX_RE.find(&t) {
        if !negated(m.end()) {
            return Some(Hint::Max);
        }
    }
    for c in DEEP_RE.captures_iter(&t) {
        let suffix = c.get(2).map(|m| m.as_str()).unwrap_or("");
        // "düşünme" (yapma), "düşünmeden" (yapmadan) olumsuzdur; "düşünmeni", "düşünmelisin" olumlu.
        let negative_verb = suffix == "me" || suffix.starts_with("meden") || suffix.starts_with("meyin");
        if !negative_verb && !negated(c.get(0).unwrap().end()) {
            return Some(Hint::Deep);
        }
    }
    if FAST_RE.is_match(&t) {
        return Some(Hint::Fast);
    }
    None
}

/// Bütçeleri karşılaştırmak için: -1 (sınırsız) en büyük.
fn rank(b: i32) -> i64 {
    if b < 0 {
        i64::MAX
    } else {
        b as i64
    }
}

fn smaller(a: i32, b: i32) -> i32 {
    if rank(a) <= rank(b) {
        a
    } else {
        b
    }
}

fn larger(a: i32, b: i32) -> i32 {
    if rank(a) >= rank(b) {
        a
    } else {
        b
    }
}

/// Bu turun düşünme ayarı. Sesli turda (canlı sohbet) ayrı bir istek yoksa en fazla Düşük seviye kadar düşünülür:
/// konuşurken uzun sessizlik olmasın.
pub fn for_turn(settings: &Settings, text: &str, voice: bool) -> Thinking {
    let level = settings.agent.level();
    let base = settings.agent.budget();
    let budget = match hint(text) {
        Some(Hint::Fast) => smaller(base, ThinkingLevel::Low.budget()),
        Some(Hint::Deep) => larger(base, ThinkingLevel::Xhigh.budget()),
        Some(Hint::Max) => -1,
        None if voice => smaller(base, ThinkingLevel::Low.budget()),
        None => base,
    };
    Thinking { level, budget }
}

/// Sesli turun ilk adımında düşünme sınırı (token): kullanıcı yanıtın ilk sözcüğünü sessizlikte bekler. Araç kullanılan
/// sonraki adımlarda turun kendi bütçesi geçerlidir; "derin düşün" denmişse ilk adımda da.
const FIRST_VOICE_STEP: i32 = 256;

pub fn first_step(t: Thinking, settings: &Settings, voice: bool) -> Thinking {
    let usual = for_turn(settings, "", true).budget;
    Thinking { budget: if voice && t.budget == usual { smaller(usual, FIRST_VOICE_STEP) } else { t.budget }, ..t }
}

/// Uzman işinin düşünme ayarı: orkestratörün verdiği seviye (yoksa ayardaki uzman seviyesi). Uzmanın sunucusu ayrı
/// olduğundan şablon seviyesi de bu seviyedir.
pub fn for_expert(settings: &Settings, level: Option<ThinkingLevel>) -> Thinking {
    let level = level.unwrap_or(settings.expert.level);
    Thinking { level, budget: level.budget() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_the_user_asks_for() {
        assert_eq!(hint("Hızlı cevap ver: başkent neresi?"), Some(Hint::Fast));
        assert_eq!(hint("hemen yanıt ver lütfen"), Some(Hint::Fast));
        assert_eq!(hint("Düşünmeden söyle, kaç eder?"), Some(Hint::Fast));
        assert_eq!(hint("Bu hatayı DERİN DÜŞÜN ve bul"), Some(Hint::Deep));
        assert_eq!(hint("iyice düşünerek bir mimari öner"), Some(Hint::Deep));
        assert_eq!(hint("Derin düşünmeni istiyorum"), Some(Hint::Deep));
        assert_eq!(hint("Maksimum doğrulukla hesapla"), Some(Hint::Max));
        assert_eq!(hint("en derin şekilde düşün"), Some(Hint::Max));
        // Olumsuzlar ve ilgisiz cümleler.
        assert_eq!(hint("derin düşünmene gerek yok, kısaca söyle"), None);
        assert_eq!(hint("uzun uzun düşünme"), None);
        assert_eq!(hint("Bu konuyu düşünüyorum"), None);
        assert_eq!(hint("hızlı bir tren ne kadar gider?"), None);
    }

    #[test]
    fn turn_budget_follows_the_setting_and_the_request() {
        let mut s = Settings::default();
        s.agent.thinking_level = Some(ThinkingLevel::Medium);
        assert_eq!(for_turn(&s, "merhaba", false), Thinking { level: ThinkingLevel::Medium, budget: 4096 });
        assert_eq!(for_turn(&s, "hızlı cevap ver", false).budget, 1024);
        assert_eq!(for_turn(&s, "derin düşün", false).budget, 16384);
        assert_eq!(for_turn(&s, "maksimum doğruluk istiyorum", false).budget, -1);
        // Sesli turda varsayılan kısa; açıkça istenirse derin.
        assert_eq!(for_turn(&s, "nasılsın", true).budget, 1024);
        assert_eq!(for_turn(&s, "derin düşün", true).budget, 16384);
        // Sesli turun ilk adımında sessizlik kısa tutulur; yazılı turda ve istenince sınır yoktur.
        assert_eq!(first_step(for_turn(&s, "nasılsın", true), &s, true).budget, 256);
        assert_eq!(first_step(for_turn(&s, "derin düşün", true), &s, true).budget, 16384);
        assert_eq!(first_step(for_turn(&s, "nasılsın", false), &s, false).budget, 4096);
        // "En az" seviyesinde bile istenince düşünülür; şablon seviyesi aynı kalır (önbellek korunur).
        s.agent.thinking_level = Some(ThinkingLevel::Minimal);
        let t = for_turn(&s, "derin düşün", false);
        assert_eq!((t.level, t.budget), (ThinkingLevel::Minimal, 16384));
        assert_eq!(for_turn(&s, "hızlı cevap ver", false).budget, 0);
        // Sınırsız seviyede "hızlı" Düşük'e iner.
        s.agent.thinking_level = Some(ThinkingLevel::Max);
        assert_eq!(for_turn(&s, "hızlı cevap ver", false).budget, 1024);
        assert_eq!(for_turn(&s, "derin düşün", false).budget, -1);
        assert_eq!(for_expert(&s, None), Thinking { level: ThinkingLevel::High, budget: 8192 });
        assert_eq!(for_expert(&s, Some(ThinkingLevel::Max)).budget, -1);
    }
}
