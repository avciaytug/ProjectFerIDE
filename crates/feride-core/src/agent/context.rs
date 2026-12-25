//! Bağlam yönetimi: uzun görevler modelin bağlamına sığmazsa iş durmaz.
//!
//! - Ölçüm (`Meter`): kaba karakter tahmini, sunucunun bildirdiği gerçek istem token sayısıyla her adımda ayarlanır.
//! - Yer açma: Otomatik bağlamda bellek elverirse önce bağlam büyütülür (`Core::grow_context`); yetmezse eski kısım
//!   sıkıştırılır (`compact`): önce eski büyük araç çıktıları, dosya içerikleri ve görseller kısaltılır; bu yetmezse
//!   eski kısım modelin kendi yazdığı bir çalışma özetiyle değiştirilir. Kesme noktası bir "birim" başıdır (kullanıcı
//!   mesajı ya da asistan mesajı + araç yanıtları): araç çağrısı/yanıt çiftleri bölünmez, uzun tek bir görevin ortasında
//!   da kesilebilir.
//! - Değişmezlik: modele bir kez giden mesaj, sıkıştırmaya kadar aynen kalır; istem yalnızca sonuna eklenerek büyür. Yerel
//!   sunucu değişen yerden sonrasını, birçok modelde sohbetin tamamını baştan okur (uzun sohbette dakikalar; bkz. `kv`).
//!   Tek ayrık durum araç sonuçlarındaki görsellerdir: yalnızca ilk görüldükleri istekte giderler ([`drop_seen_images`]).
//! - Kalıcılık: sohbet dosyasındaki geçmiş silinmez. Sıkıştırmadan sonra modelin göreceği mesajlar bir `compaction`
//!   kaydı olarak dosyaya eklenir; `model_view` modele gidecek geçmişi son kayıttan itibaren kurar. Arayüz geçmişin
//!   tamamını gösterir, kaydı bir ayraç olarak çizer.

use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

use crate::llm::{Cache, CompleteOptions, Delta, LlmClient, LlmError};
use crate::sessions::content_text;

/// Kaba token tahmini (~3 karakter/token; görsel ~800 token). Gerçek değere `Meter` yaklaştırır.
pub fn estimate_tokens(messages: &[Value]) -> i64 {
    let mut chars = 0usize;
    let mut images = 0;
    for m in messages {
        match &m["content"] {
            Value::String(s) => chars += s.len(),
            Value::Array(parts) => {
                for p in parts {
                    if p["type"] == "text" {
                        chars += p["text"].as_str().map(|s| s.len()).unwrap_or(0);
                    } else {
                        images += 1;
                    }
                }
            }
            _ => {}
        }
        if let Some(tc) = m["tool_calls"].as_array() {
            for c in tc {
                chars += c["function"]["arguments"].as_str().map(|s| s.len()).unwrap_or(0) + 30;
            }
        }
        chars += 12;
    }
    (chars / 3) as i64 + images * 800
}

/// Araç tanımlarının token tahmini.
pub fn tools_tokens(tools: &[Value]) -> i64 {
    (tools.iter().map(|t| t.to_string().len()).sum::<usize>() / 3) as i64
}

/// Token ölçer: tahmini, sunucunun bildirdiği gerçek istem uzunluğuna göre ölçekler. Kod ve İngilizce metinde
/// karakter/token oranı Türkçeden farklı olduğundan sabit bir oran bağlamı yanlış ölçer (sohbet "%85" sanılırken
/// gerçekte dolabilir).
#[derive(Clone, Debug)]
pub struct Meter {
    ratio: f64,
}

impl Default for Meter {
    fn default() -> Self {
        // İlk gerçek ölçüme kadar ihtiyatlı: tahmin genellikle eksik kalır.
        Self { ratio: 1.2 }
    }
}

impl Meter {
    /// Önceki turda ölçülen oranla başlar.
    pub fn with_ratio(ratio: f64) -> Self {
        Self { ratio: ratio.clamp(0.4, 4.0) }
    }

    pub fn ratio(&self) -> f64 {
        self.ratio
    }

    /// Ham tahmini gerçek token ölçeğine çevirir.
    pub fn scale(&self, est: i64) -> i64 {
        (est as f64 * self.ratio).ceil() as i64
    }

    /// Mesajlar + araç tanımları için beklenen istem uzunluğu (token).
    pub fn tokens(&self, messages: &[Value], tools_est: i64) -> i64 {
        self.scale(estimate_tokens(messages) + tools_est)
    }

    /// Sunucunun bu mesajlar için bildirdiği gerçek istem uzunluğuyla oranı günceller.
    pub fn observe(&mut self, real: i64, messages: &[Value], tools_est: i64) {
        let est = estimate_tokens(messages) + tools_est;
        if real > 0 && est >= 1000 {
            self.ratio = (real as f64 / est as f64).clamp(0.4, 4.0);
        }
    }

    /// Sunucu bağlamın aşıldığını bildirdi: gerçek uzunluk biliniyorsa ona, bilinmiyorsa en az %25 yukarı ayarla.
    pub fn observe_overflow(&mut self, real: Option<i64>, messages: &[Value], tools_est: i64) {
        let before = self.ratio;
        if let Some(r) = real.filter(|r| *r > 0) {
            self.observe(r, messages, tools_est);
        }
        if self.ratio <= before {
            self.ratio = (before * 1.25).min(4.0);
        }
    }
}

/// Bir adımın çıktısı (düşünce + yanıt + araç argümanları) için bağlamda boş bırakılan yer.
pub fn out_reserve(n_ctx: i64) -> i64 {
    (n_ctx / 8).clamp(1024, 16384)
}

/// Bir model adımına izin verilen en uzun çıktı. Yerel sunucuda bağlamda kalan yerin tamamı (en fazla 32K) kullanılabilir;
/// düşünen modeller büyük dosyaları yazarken 8K'yı kolayca aşar. Uzak uç noktalarda sağlayıcı sınırları yüzünden 8K.
pub fn step_max_tokens(local: bool, n_ctx: i64, need: i64) -> u32 {
    if !local {
        return 8192;
    }
    (n_ctx - need - 256).clamp(1024, 32768) as u32
}

/// Araç sonucunun metni; varsa görselleri (ekran görüntüsü) atılır. Sohbet dosyasına da bu yazılır.
fn tool_text(content: &Value) -> String {
    match content.as_array() {
        Some(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
        None => content_text(content),
    }
}

/// Modelin gördüğü araç görsellerini (ekran görüntüleri) atar: mesaj, sohbet dosyasındaki metinle aynı olur. Görsel yalnızca
/// üretildikten sonraki istekte gider; o istekten önceki durumuna sunucu dönebildiği için az şey yeniden okunur. Daha geç
/// atılsaydı (ya da sonraki turda dosyadaki metin farklı çıksaydı) sohbetin tamamı baştan okunurdu.
pub fn drop_seen_images(messages: &mut [Value]) {
    let seen = messages.iter().rposition(|m| m["role"] == "assistant").unwrap_or(0);
    for m in messages[..seen].iter_mut().filter(|m| m["role"] == "tool" && m["content"].is_array()) {
        m["content"] = json!(tool_text(&m["content"]));
    }
}

/// Sesli söylenen kullanıcı mesajının modele giden başı (bkz. sistem isteminin "SESLİ SOHBET" bölümü).
pub const VOICE_MARK: &str = "[sesli] ";
/// Canlı sohbet açıkken söylenen ama odadaki başka birine söylenmiş olabilecek sözün başı (kayıtta `aside`).
pub const ASIDE_MARK: &str = "[sesli, belki sana değil] ";
/// Söz kendisine söylenmediyse modelin yazacağı tek şey (arayüz: `voicecmd.js`, `notForHer`).
pub const NOT_MINE: &str = "[bana değil]";
/// Görev sürerken gelen kullanıcı mesajının modele giden sonu.
pub const STEER_NOTE: &str = "\n\n(Bunu görev sürerken yazdım; önceliklidir. Yaptığın işi buna göre değiştir, gerekirse durdur.)";
/// Görev sürerken söylenen ama başkasına söylenmiş olabilecek sözün sonu.
pub const STEER_ASIDE: &str = "\n\n(Bu söz görev sürerken duyuldu. Sana söylenmediyse yok say ve yaptığın işe devam et.)";

/// FerIDE'nin bir kullanıcı mesajının başına eklediği bilginin (kayıttaki `info`) sınırları.
const INFO_HEAD: &str = "[FerIDE bilgisi]\n";
const INFO_TAIL: &str = "\n[/FerIDE bilgisi]\n\n";

/// Kullanıcının kendi yazdığı kısım: FerIDE'nin eklediği bilgi olmadan.
fn own_words(text: &str) -> &str {
    text.strip_prefix(INFO_HEAD).and_then(|t| t.split_once(INFO_TAIL)).map_or(text, |(_, t)| t)
}

/// Sohbet dosyasındaki bir kaydın modele giden biçimi. Dosyada yalnızca işaretler tutulur (`voice`: sesli söylendi,
/// `aside`: belki başkasına söylendi, `steer`: görev sürerken geldi, `info`: FerIDE'nin eklediği bilgi); modele hem görev sırasında hem sonraki turlarda bu işlevin kurduğu aynı metin gider.
/// Böylece istem turdan tura yalnızca sonuna eklenerek büyür ve yerel sunucunun önbelleği (KV) geçerli kalır; metin
/// değişseydi model sohbetin o noktadan sonrasını her turda baştan işlerdi. Arayüze özel alanlar atılır.
pub fn model_message(m: &Value) -> Value {
    let mut out = m.clone();
    let (voice, aside, steer, info) = (m["voice"] == true, m["aside"] == true, m["steer"] == true, m["info"].as_str());
    if m["role"] == "user" && (voice || aside || steer || info.is_some()) {
        let info = info.map(|i| format!("{INFO_HEAD}{i}{INFO_TAIL}")).unwrap_or_default();
        let mark = if aside { ASIDE_MARK } else if voice { VOICE_MARK } else { "" };
        let head = format!("{info}{mark}");
        let tail = match (steer, aside) {
            (false, _) => "",
            (true, false) => STEER_NOTE,
            (true, true) => STEER_ASIDE,
        };
        out["content"] = match &m["content"] {
            Value::Array(parts) => {
                let mut parts = parts.clone();
                match parts.iter_mut().find(|p| p["type"] == "text") {
                    Some(t) => t["text"] = json!(format!("{head}{}", t["text"].as_str().unwrap_or(""))),
                    None if !head.is_empty() => parts.insert(0, json!({"type": "text", "text": head.trim_end()})),
                    None => {}
                }
                if steer {
                    parts.push(json!({"type": "text", "text": tail.trim_start()}));
                }
                Value::Array(parts)
            }
            c => json!(format!("{head}{}{tail}", content_text(c))),
        };
    }
    if let Some(o) = out.as_object_mut() {
        for k in ["reasoning", "usage", "voice", "aside", "auto", "steer", "info"] {
            o.remove(k);
        }
    }
    out
}

/// Sohbet dosyasındaki kayıtlardan modele gidecek geçmiş: son `compaction` kaydının sakladığı mesajlar + ondan sonra
/// eklenenler, görev sırasında modele gittikleri biçimde ([`model_message`]; art arda kullanıcı mesajları [`push_user`]
/// gibi birleştirilir). Notlar ve arayüze özel alanlar atılır.
pub fn model_view(history: Vec<Value>) -> Vec<Value> {
    let start = history.iter().rposition(|m| m["role"] == "compaction" && m["messages"].is_array());
    let mut rows: Vec<Value> = match start {
        Some(j) => history[j]["messages"].as_array().cloned().unwrap_or_default(),
        None => vec![],
    };
    let skip = start.map(|j| j + 1).unwrap_or(0);
    rows.extend(history.into_iter().skip(skip).filter(|m| matches!(m["role"].as_str(), Some("user" | "assistant" | "tool"))));
    let mut out = Vec::with_capacity(rows.len());
    for m in &rows {
        let m = model_message(m);
        if m["role"] == "user" {
            push_user(&mut out, m);
        } else {
            out.push(m);
        }
    }
    answer_dangling_calls(out)
}

/// Yanıtsız kalmış araç çağrılarına (görev o adımda durdu ya da FerIDE kapandı) "çalıştırılmadı" yanıtı ekler. Bazı
/// sağlayıcılar ve sohbet şablonları yanıtsız araç çağrısı içeren geçmişi reddeder; sohbet "devam et" ile sürebilmeli.
fn answer_dangling_calls(msgs: Vec<Value>) -> Vec<Value> {
    let mut out = Vec::with_capacity(msgs.len());
    let mut it = msgs.into_iter().peekable();
    while let Some(m) = it.next() {
        let calls: Vec<(String, String)> = m["tool_calls"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|t| Some((t["id"].as_str()?.to_string(), t["function"]["name"].as_str().unwrap_or("").to_string())))
                    .collect()
            })
            .unwrap_or_default();
        out.push(m);
        if calls.is_empty() {
            continue;
        }
        let mut answered = std::collections::HashSet::new();
        while let Some(t) = it.next_if(|t| t["role"] == "tool") {
            if let Some(id) = t["tool_call_id"].as_str() {
                answered.insert(id.to_string());
            }
            out.push(t);
        }
        for (id, name) in calls.into_iter().filter(|(id, _)| !answered.contains(id)) {
            out.push(json!({"role": "tool", "tool_call_id": id, "name": name, "content": "ÇALIŞTIRILMADI: görev bu adımda durdu."}));
        }
    }
    out
}

/// Kullanıcı mesajı ekler; son mesaj da kullanıcı mesajıysa (ör. önceki tur yanıtsız kaldıysa) ona eklenir. Bazı sohbet
/// şablonları (Gemma, Mistral) art arda iki kullanıcı mesajını reddeder.
pub fn push_user(messages: &mut Vec<Value>, msg: Value) {
    let Some(last) = messages.last_mut().filter(|m| m["role"] == "user") else {
        messages.push(msg);
        return;
    };
    let parts = |c: &Value| -> Vec<Value> {
        match c {
            Value::String(s) => vec![json!({"type": "text", "text": s})],
            Value::Array(a) => a.clone(),
            _ => vec![],
        }
    };
    let (a, b) = (parts(&last["content"]), parts(&msg["content"]));
    last["content"] = if a.iter().chain(b.iter()).all(|p| p["type"] == "text") {
        json!(format!("{}\n\n{}", content_text(&last["content"]), content_text(&msg["content"])))
    } else {
        let mut all = a;
        all.extend(b);
        Value::Array(all)
    };
}

/// Sıkıştırmanın sonucu (arayüzde ayraç olarak gösterilir ve sohbet dosyasına yazılır).
#[derive(Clone, Debug)]
pub struct Compaction {
    /// "trim": yalnızca eski büyük çıktılar kısaltıldı; "summary": eski kısım bir özetle değiştirildi; "quick": uzun
    /// sohbet hızlı açılsın diye eski kısım bir dökümle değiştirildi.
    pub kind: &'static str,
    pub summary: Option<String>,
    /// Öncesi ve sonrası (tahmini token).
    pub before: i64,
    pub after: i64,
}

impl Compaction {
    /// Sohbet dosyasına yazılacak kayıt: modelin bundan sonra göreceği mesajlar (`messages[1..]`) dahil.
    pub fn record(&self, messages: &[Value]) -> Value {
        let kept: Vec<Value> = messages
            .iter()
            .skip(1)
            .map(|m| {
                // Araç sonuçlarındaki görseller (ekran görüntüleri) dosyaya yazılmaz.
                if m["role"] == "tool" && m["content"].is_array() {
                    let mut m = m.clone();
                    m["content"] = json!(tool_text(&m["content"]));
                    m
                } else {
                    m.clone()
                }
            })
            .collect();
        json!({
            "role": "compaction", "kind": self.kind, "summary": self.summary, "before": self.before, "after": self.after,
            "at": crate::util::now_iso(), "messages": kept,
        })
    }
}

/// Sıkıştırma girdileri.
pub struct CompactInput<'a> {
    pub n_ctx: i64,
    /// Ana döngünün kullandığı araç tanımları (özet isteği aynı öneki gönderip sunucu önbelleğini kullanabilsin diye).
    pub tools: &'a [Value],
    /// Ana döngünün düşünme ayarı: özet isteği aynı şablon seviyesini göndermeli (istem öneki aynı kalsın).
    pub thinking: crate::llm::Thinking,
    /// Ajanın güncel yapılacaklar listesi (özete eklenir).
    pub todos: String,
    /// Sunucu bağlamın aşıldığını bildirdi: özet, sığmayan istemle değil ayrı bir istekle yazılır.
    pub overflow: bool,
    /// Ana döngünün önbellek bilgisi (bkz. `kv`): özet isteği sohbetin okunmuş halinin üstünde çalışır.
    pub cache: Cache<'a>,
    /// Sıkıştırmadan sonra kalan sohbeti yerel model baştan okur: beklemesi uzun sürmesin diye en çok yaklaşık bu kadar
    /// token birebir kalır. `None`: sınır yok (uzak sağlayıcı).
    pub reread: Option<i64>,
    /// Sohbetin tamamı (dosya): özete yazılır, model unuttuğu bir ayrıntıyı orada arayabilir.
    pub file: Option<std::path::PathBuf>,
}

/// Özetin sonuna eklenen, sohbetin tamamının yeri.
fn whole_chat(file: &std::path::Path) -> String {
    format!("\n\nSohbetin tamamı bu dosyada; bir ayrıntı gerekirse grep ile ara: {}", file.display())
}

/// Birebir kalan son kısım, model ne kadar yavaş olursa olsun bundan kısa tutulmaz (token): iş kaldığı yerden sürebilsin.
const KEEP_MIN: i64 = 8000;

/// Özet mesajının başlığı (yeniden özetlemede tanınır).
const SUMMARY_HEAD: &str = "[Bağlam özeti]";
const TASK_HEAD: &str = "[Kullanıcının son isteği]";

/// Mesajların "birim" başları: kullanıcı ya da asistan mesajı (araç yanıtları kendinden önceki asistan mesajına aittir).
fn unit_starts(messages: &[Value]) -> Vec<usize> {
    messages
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, m)| matches!(m["role"].as_str(), Some("user" | "assistant")))
        .map(|(i, _)| i)
        .collect()
}

fn truncate_note(s: &str, keep: usize, what: &str) -> String {
    let n = s.chars().count();
    if n <= keep {
        return s.to_string();
    }
    let head = keep * 2 / 3;
    let tail = keep - head;
    let h: String = s.chars().take(head).collect();
    let t: String = s.chars().skip(n - tail).collect();
    format!("{h}\n… [{what}: {} karakter kısaltıldı] …\n{t}", n - keep)
}

/// JSON değerindeki uzun metinleri (ör. write_file içeriği) kısaltır; JSON geçerli kalır.
fn shrink_strings(v: &mut Value, max: usize) -> bool {
    match v {
        Value::String(s) if s.chars().count() > max => {
            *s = truncate_note(s, max, "eski içerik, dosyanın güncel hali diskte");
            true
        }
        // Her öğe kısaltılmalı: ilk değişiklikte durulmaz.
        Value::Array(a) => {
            let mut changed = false;
            for x in a.iter_mut() {
                changed |= shrink_strings(x, max);
            }
            changed
        }
        Value::Object(o) => {
            let mut changed = false;
            for x in o.values_mut() {
                changed |= shrink_strings(x, max);
            }
            changed
        }
        _ => false,
    }
}

/// Eski mesajlardaki büyük içerikleri kısaltır: araç çıktıları, araç argümanlarındaki dosya içerikleri, uzun asistan
/// metinleri, yapıştırılmış dev metinler ve görseller. `scale`: 1 = olağan sınırlar, daha küçüğü daha sert.
fn trim_bulk(messages: &mut [Value], scale: f64) -> bool {
    let lim = |n: usize| ((n as f64 * scale) as usize).max(200);
    let mut changed = false;
    for m in messages.iter_mut() {
        match m["role"].as_str() {
            Some("tool") => {
                let text = tool_text(&m["content"]);
                let short = truncate_note(&text, lim(1500), "eski araç çıktısı");
                if short != text || !m["content"].is_string() {
                    m["content"] = json!(short);
                    changed = true;
                }
            }
            Some("assistant") => {
                if let Some(s) = m["content"].as_str() {
                    let short = truncate_note(s, lim(3000), "eski yanıt");
                    if short != s {
                        m["content"] = json!(short);
                        changed = true;
                    }
                }
                if let Some(calls) = m["tool_calls"].as_array_mut() {
                    for c in calls {
                        let raw = c["function"]["arguments"].as_str().unwrap_or("").to_string();
                        if raw.chars().count() <= lim(800) {
                            continue;
                        }
                        let new = match serde_json::from_str::<Value>(&raw) {
                            Ok(mut v) => {
                                if !shrink_strings(&mut v, lim(600)) {
                                    continue;
                                }
                                v.to_string()
                            }
                            Err(_) => "{}".to_string(),
                        };
                        c["function"]["arguments"] = json!(new);
                        changed = true;
                    }
                }
            }
            Some("user") => match &m["content"] {
                Value::String(s) => {
                    let short = truncate_note(s, lim(8000), "eski mesaj");
                    if &short != s {
                        m["content"] = json!(short);
                        changed = true;
                    }
                }
                Value::Array(_) => {
                    // Eski görseller atılır, metin kalır.
                    let text = truncate_note(&content_text(&m["content"]), lim(8000), "eski mesaj");
                    m["content"] = json!(text.replace("[görsel]", "[görsel kaldırıldı]"));
                    changed = true;
                }
                _ => {}
            },
            _ => {}
        }
    }
    changed
}

/// Kullanıcının en son (otomatik olmayan) isteği. Önceki bir özetin içindeyse oradan çıkarılır.
fn last_user_request(messages: &[Value]) -> Option<(usize, String)> {
    let (i, m) = messages
        .iter()
        .enumerate()
        .skip(1)
        .rev()
        .find(|(_, m)| m["role"] == "user" && m["auto"] != true && !content_text(&m["content"]).starts_with("[FerIDE]"))?;
    let text = own_words(&content_text(&m["content"])).to_string();
    if text.starts_with(SUMMARY_HEAD) {
        if let Some(p) = text.find("[Güncel mesaj]\n") {
            return Some((i, own_words(&text[p + "[Güncel mesaj]\n".len()..]).to_string()));
        }
        if let Some(p) = text.find(&format!("{TASK_HEAD}\n")) {
            let rest = &text[p + TASK_HEAD.len() + 1..];
            let end = rest.find("\n\n[Talimat]").unwrap_or(rest.len());
            return Some((i, rest[..end].to_string()));
        }
        return None;
    }
    Some((i, text))
}

/// Özet + (gerekirse) kullanıcının son isteği + yapılacaklar listesinden kurulan kullanıcı mesajı metni.
fn summary_block(summary: &str, todos: &str, task: Option<&str>) -> String {
    let mut s = format!(
        "{SUMMARY_HEAD} Konuşmanın eski kısmı modelin bağlamına sığmadığı için FerIDE onu aşağıdaki özetle değiştirdi. \
         Bu senin kendi çalışmanın özeti; kullanıcıya özetten bahsetmen gerekmez.\n\n{}",
        summary.trim()
    );
    if !todos.trim().is_empty() {
        s.push_str(&format!("\n\n[Yapılacaklar listen]\n{}", todos.trim()));
    }
    if let Some(t) = task.filter(|t| !t.trim().is_empty()) {
        s.push_str(&format!("\n\n{TASK_HEAD}\n{}", crate::util::truncate_middle(t.trim(), 6000)));
    }
    s.push_str(
        "\n\n[Talimat] Kaldığın yerden devam et. Bir dosyanın güncel halinden emin değilsen düzenlemeden önce yeniden oku.",
    );
    s
}

const SUMMARY_INSTRUCTION: &str = "Bağlam penceresi dolmak üzere: konuşmanın buraya kadarki kısmı birazdan senin yazacağın \
bir çalışma özetiyle değiştirilecek. Görevi kaldığın yerden kesintisiz sürdürebilmen için gereken her şeyi içeren özeti \
şimdi yaz. Araç çağırma; uzun düşünme, doğrudan özeti yaz.\n\nŞu başlıkları kullan (kısa maddeler, en fazla ~500 kelime):\n\
1. Amaç ve istekler — kullanıcının istekleri ve tercihleri (önemli olanları aynen).\n\
2. Yapılanlar — tamamlanan adımlar, alınan kararlar ve nedenleri.\n\
3. Dosyalar — oluşturulan/değiştirilen dosyalar (tam yol) ve her birinde ne olduğu.\n\
4. Komutlar ve sonuçlar — testler, derlemeler, önemli çıktılar ve hatalar.\n\
5. Açık sorunlar — çözülmemiş hatalar, doğrulanamayanlar.\n\
6. Şu anki iş — tam olarak nerede kaldığın ve sıradaki ilk somut adım.";

const SUMMARIZER_SYSTEM: &str = "Bir yazılım ajanının uzun çalışma oturumunun eski kısmını özetliyorsun. Özet, ajanın işe \
kaldığı yerden kesintisiz devam edebilmesi için gereken her şeyi içermeli. Önceki bir özet varsa onu da kapsa.";

/// Eski kısmı özet isteği için metne döker (yeni, önbelleksiz istek: yalnızca bağlam aşıldığında kullanılır).
fn transcript(old: &[Value], max_chars: usize) -> String {
    let mut out = String::new();
    for m in old {
        let text = content_text(&m["content"]);
        let text = own_words(&text);
        match m["role"].as_str().unwrap_or("") {
            "user" if text.starts_with(SUMMARY_HEAD) => out.push_str(&format!("ÖNCEKİ ÖZET:\n{}\n\n", crate::util::truncate_middle(text, 12000))),
            "user" => out.push_str(&format!("KULLANICI: {}\n", crate::util::truncate_middle(text, 4000))),
            "assistant" => {
                if !text.trim().is_empty() {
                    out.push_str(&format!("ASİSTAN: {}\n", crate::util::truncate_middle(text, 2000)));
                }
                for c in m["tool_calls"].as_array().cloned().unwrap_or_default() {
                    out.push_str(&format!(
                        "ARAÇ ÇAĞRISI: {} {}\n",
                        c["function"]["name"].as_str().unwrap_or(""),
                        crate::util::truncate_end(c["function"]["arguments"].as_str().unwrap_or(""), 300)
                    ));
                }
            }
            "tool" => out.push_str(&format!("ARAÇ SONUCU: {}\n", crate::util::truncate_middle(text, 500))),
            _ => {}
        }
    }
    crate::util::truncate_middle(&out, max_chars.max(4000))
}

/// Modelle özet yazdırır; ilerleme durum satırında gösterilir.
async fn generate(
    llm: &LlmClient,
    req: &[Value],
    opts: &CompleteOptions<'_>,
    cancel: &CancellationToken,
    on_status: &(dyn Fn(String) + Send + Sync),
) -> Result<Option<String>, LlmError> {
    let started = Instant::now();
    let mut last = Instant::now();
    let mut chars = 0usize;
    let mut thinking = false;
    let mut sink = |d: Delta| {
        match d {
            Delta::Content(c) => {
                chars += c.len();
                thinking = false;
            }
            Delta::Reasoning(r) => {
                chars += r.len();
                thinking = true;
            }
            Delta::Status(s) | Delta::Progress { text: s, .. } => {
                on_status(s);
                return;
            }
        }
        if last.elapsed() >= Duration::from_secs(3) {
            last = Instant::now();
            on_status(format!(
                "Bağlam özetleniyor… {} (~{} token, {} sn)",
                if thinking { "model düşünüyor" } else { "özet yazılıyor" },
                chars / 3,
                started.elapsed().as_secs()
            ));
        }
    };
    let t = llm.complete(req, opts, cancel, &mut sink).await?;
    let content = t.content.trim().to_string();
    if !content.is_empty() {
        let cut = t.finish_reason.as_deref() == Some("length");
        return Ok(Some(if cut { format!("{content}\n(Özet uzunluk sınırında kesildi.)") } else { content }));
    }
    // Yanıt yalnızca düşünceden ibaretse ve yarıda kesilmediyse özeti düşünceye yazmış olabilir.
    if t.tool_calls.is_empty() && t.finish_reason.as_deref() != Some("length") && t.reasoning.trim().len() > 200 {
        return Ok(Some(t.reasoning.trim().to_string()));
    }
    Ok(None)
}

/// Bağlamı sıkıştırır. `messages[0]` sistem mesajıdır. Dönüş: bir şey değiştiyse sonucu.
pub async fn compact(
    messages: &mut Vec<Value>,
    inp: &CompactInput<'_>,
    meter: &Meter,
    llm: &LlmClient,
    cancel: &CancellationToken,
    on_status: &(dyn Fn(String) + Send + Sync),
) -> Result<Option<Compaction>, LlmError> {
    let n_ctx = inp.n_ctx;
    let tools_est = tools_tokens(inp.tools);
    let before = meter.tokens(messages, tools_est);
    let limit = n_ctx - out_reserve(n_ctx);
    // Sıkıştırmadan sonra korunacak son kısım (birebir) ve yalnızca kısaltmanın yeterli sayıldığı doluluk. İkisi de okuma
    // hızına bağlıdır: kalan her şey baştan okunur (sistem istemi ve araçlar sayılmaz, okunmuş halleri saklıdır).
    let reread = inp.reread.map(|r| r.max(KEEP_MIN));
    let head = meter.tokens(&messages[..1], tools_est);
    let most = |share: i64, times: i64| (n_ctx * share / 100).min(reread.map_or(i64::MAX, |r| head + r * times / 2));
    let keep_budget = (n_ctx / 4).min(reread.unwrap_or(i64::MAX)).max(1024);
    let trim_target = most(55, 3);

    let Some(tail_start) = tail_start(messages, meter, keep_budget) else {
        // Yalnızca sistem + tek kullanıcı mesajı: dev bir yapıştırma. Ortasından kısaltılır.
        let mut work = messages.clone();
        let mut scale = 1.0;
        while meter.tokens(&work, tools_est) > limit && scale > 0.05 {
            work = messages.clone();
            trim_bulk(&mut work[1..], scale);
            scale /= 2.0;
        }
        let after = meter.tokens(&work, tools_est);
        if after >= before {
            return Ok(None);
        }
        *messages = work;
        return Ok(Some(Compaction { kind: "trim", summary: None, before, after }));
    };

    // 1) Ucuz yol: eski kısımdaki büyük içerikleri kısalt. Yeterince yer açılıyorsa özet yazdırmaya gerek yok.
    let mut work = messages.clone();
    trim_bulk(&mut work[1..tail_start], 1.0);
    let after_trim = meter.tokens(&work, tools_est);
    if after_trim <= trim_target {
        *messages = work;
        return Ok(Some(Compaction { kind: "trim", summary: None, before, after: after_trim }));
    }

    // 2) Eski kısmı özetlet.
    on_status(format!(
        "Bağlam doldu (~{}K / {}K token). Eski kısım özetleniyor; görev kaldığı yerden devam edecek…",
        before / 1024,
        n_ctx / 1024
    ));
    let room = n_ctx - before - 512;
    let mut summary = None;
    if !inp.overflow && room >= 3072 {
        // Önbellek dostu yol: aynı istem + sonuna özet talimatı. Sunucu önceki işlemeyi (KV) kullanır, yalnızca
        // talimat işlenir. Araçlar ve düşünme ayarı ana döngüyle aynı olmalı ki istem öneki değişmesin.
        let mut req = messages.clone();
        req.push(json!({"role": "user", "content": SUMMARY_INSTRUCTION}));
        // Özet için uzun düşünmeye gerek yok: bütçe en fazla 1024 (düşünme kapalıysa kapalı kalır).
        let thinking = crate::llm::Thinking { budget: if inp.thinking.thinks() { 1024 } else { 0 }, ..inp.thinking };
        let opts = CompleteOptions {
            tools: inp.tools,
            temperature: 0.3,
            max_tokens: room.min(8192) as u32,
            thinking,
            anti_repeat: 0,
            cache: inp.cache,
        };
        match generate(llm, &req, &opts, cancel, on_status).await {
            Ok(s) => summary = s,
            Err(LlmError::Cancelled) => return Err(LlmError::Cancelled),
            Err(e) => tracing::warn!("özet (önbellekli) yazılamadı: {e}"),
        }
    }
    if summary.is_none() {
        // Yedek yol: eski kısmın kısaltılmış dökümünü ayrı bir istekle özetlet.
        let budget_tokens = (n_ctx - 6144).max(2048);
        let max_chars = (budget_tokens as f64 * 3.0 / meter.ratio().max(0.5) * 0.8) as usize;
        let req = vec![
            json!({"role": "system", "content": SUMMARIZER_SYSTEM}),
            json!({"role": "user", "content": format!("{}\n\nÖzetlenecek oturum:\n\n{}", SUMMARY_INSTRUCTION, transcript(&messages[1..tail_start], max_chars.min(400_000)))}),
        ];
        // Özetlenen sohbetin okunmuş hali artık gerekmez: aynı sahip, saklanmadan yerini bırakır.
        let cache = Cache { fixed: 0, ..inp.cache };
        let opts = CompleteOptions { tools: &[], temperature: 0.3, max_tokens: 4096, thinking: inp.thinking.quiet(), anti_repeat: 0, cache };
        match generate(llm, &req, &opts, cancel, on_status).await {
            Ok(s) => summary = s,
            Err(LlmError::Cancelled) => return Err(LlmError::Cancelled),
            Err(e) => tracing::warn!("özet yazılamadı: {e}"),
        }
    }
    let mut summary = summary.unwrap_or_else(|| {
        format!("(Model özet yazamadı; FerIDE eski kısımdan şunları çıkardı.){}", work_digest(&messages[1..tail_start]))
    });

    summary.push_str(&inp.file.as_deref().map(whole_chat).unwrap_or_default());
    let mut new = replace_old(messages, tail_start, &summary, &inp.todos);
    // Korunan kısım tek başına çok büyükse (ör. dev bir araç çıktısı) onu da kısalt.
    let mut scale = 1.0;
    while meter.tokens(&new, tools_est) > most(60, 5) && scale > 0.05 {
        let from = 2.min(new.len());
        if !trim_bulk(&mut new[from..], scale) && scale < 1.0 {
            break;
        }
        scale /= 2.0;
    }
    let after = meter.tokens(&new, tools_est);
    *messages = new;
    Ok(Some(Compaction { kind: "summary", summary: Some(summary), before, after }))
}

/// Korunacak son kısmın başı: `budget` tokena sığan en uzun birim dizisi (en az son birim). En az bir şey özetlenebilsin
/// diye 2. mesajdan sonra; yoksa `None`.
fn tail_start(messages: &[Value], meter: &Meter, budget: i64) -> Option<usize> {
    let starts: Vec<usize> = unit_starts(messages).into_iter().filter(|s| *s >= 2).collect();
    let fits = |s: &&usize| meter.scale(estimate_tokens(&messages[**s..])) <= budget;
    starts.iter().rev().take_while(fits).last().or(starts.last()).copied()
}

/// Yeni bağlam: sistem + özet (+ kullanıcının son isteği) + korunan son kısım.
fn replace_old(messages: &[Value], tail_start: usize, summary: &str, todos: &str) -> Vec<Value> {
    let mut tail: Vec<Value> = messages[tail_start..].to_vec();
    let task = last_user_request(messages).filter(|(i, _)| *i < tail_start).map(|(_, t)| t);
    let mut new = vec![messages[0].clone()];
    match tail.first_mut() {
        Some(first) if first["role"] == "user" => {
            // Art arda iki kullanıcı mesajı olmasın: özet ilk kalan kullanıcı mesajının başına eklenir.
            let prefix = format!("{}\n\n[Güncel mesaj]\n", summary_block(summary, todos, None));
            first["content"] = match first["content"].take() {
                Value::String(s) => json!(format!("{prefix}{s}")),
                Value::Array(mut parts) => {
                    parts.insert(0, json!({"type": "text", "text": prefix}));
                    Value::Array(parts)
                }
                other => other,
            };
        }
        _ => new.push(json!({"role": "user", "content": summary_block(summary, todos, task.as_deref())})),
    }
    new.append(&mut tail);
    new
}

/// Araç çağrılarından çıkarılan iş dökümü: değiştirilen dosyalar ve son komutlar.
fn work_digest(old: &[Value]) -> String {
    let mut files: Vec<String> = vec![];
    let mut cmds: Vec<String> = vec![];
    for c in old.iter().flat_map(|m| m["tool_calls"].as_array().into_iter().flatten()) {
        let args: Value = serde_json::from_str(c["function"]["arguments"].as_str().unwrap_or("{}")).unwrap_or(json!({}));
        match c["function"]["name"].as_str().unwrap_or("") {
            "write_file" | "edit_file" | "edit_document" => {
                let p = args["path"].as_str().or(args["output_path"].as_str()).unwrap_or("").to_string();
                if !p.is_empty() && !files.contains(&p) {
                    files.push(p);
                }
            }
            "run_command" => cmds.push(crate::util::truncate_end(args["command"].as_str().unwrap_or(""), 160)),
            _ => {}
        }
    }
    let mut s = String::new();
    if !files.is_empty() {
        let more = files.len().saturating_sub(80);
        s.push_str(&format!("\nDeğiştirilen dosyalar: {}", files[more..].join(", ")));
        if more > 0 {
            s.push_str(&format!(" (ve daha önce {more} dosya)"));
        }
    }
    if !cmds.is_empty() {
        s.push_str(&format!("\nSon komutlar:\n- {}", cmds[cmds.len().saturating_sub(15)..].join("\n- ")));
    }
    s
}

/// Uzun bir sohbeti modele danışmadan kısaltır (hızlı açılış): son `keep` token olduğu gibi kalır, öncesinin yerine
/// dökümü geçer (önceki özet, kullanıcının istekleri, son yanıtlar, dosyalar, komutlar). `file`: sohbetin tamamı; model
/// gerekirse orada arar.
pub fn shorten(messages: &mut Vec<Value>, keep: i64, meter: &Meter, tools: &[Value], todos: &str, file: &std::path::Path) -> Option<Compaction> {
    let tools_est = tools_tokens(tools);
    let before = meter.tokens(messages, tools_est);
    let start = tail_start(messages, meter, keep)?;
    let (mut summary, mut asked, mut said) = (String::new(), vec![], vec![]);
    for m in &messages[1..start] {
        let text = content_text(&m["content"]);
        let mut text = own_words(&text).trim();
        if m["role"] == "user" && text.starts_with(SUMMARY_HEAD) {
            // Önceki özetten yalnızca özetin kendisi kalır; ondan sonrası (güncel mesaj) sıradan bir istektir.
            let body = text.split_once("\n\n").map_or("", |(_, t)| t);
            let end = ["\n\n[Yapılacaklar listen]", "\n\n[Kullanıcının son isteği]", "\n\n[Talimat]"].iter().filter_map(|k| body.find(k)).min();
            summary = crate::util::truncate_middle(&body[..end.unwrap_or(body.len())], 6000);
            text = text.split_once("[Güncel mesaj]\n").map_or("", |(_, t)| own_words(t).trim());
        }
        match m["role"].as_str() {
            Some("user") if !text.is_empty() && !text.starts_with("[FerIDE]") => asked.push(crate::util::truncate_middle(text, 400)),
            Some("assistant") if !text.is_empty() && m["tool_calls"].is_null() => said.push(crate::util::truncate_middle(text, 300)),
            _ => {}
        }
    }
    let last = |v: &[String], n: usize| v[v.len().saturating_sub(n)..].join("\n- ");
    if !asked.is_empty() {
        summary.push_str(&format!("\n\nKullanıcının istekleri (eskiden yeniye):\n- {}", last(&asked, 30)));
    }
    if !said.is_empty() {
        summary.push_str(&format!("\n\nSon yanıtların:\n- {}", last(&said, 8)));
    }
    summary.push_str(&work_digest(&messages[1..start]));
    summary.push_str(&whole_chat(file));
    let mut new = replace_old(messages, start, summary.trim(), todos);
    // Son birim tek başına büyükse (dev bir araç çıktısı) o da kısaltılır.
    let mut scale = 1.0;
    while meter.scale(estimate_tokens(&new[1..])) > keep * 2 && scale > 0.05 {
        let from = 2.min(new.len());
        trim_bulk(&mut new[from..], scale);
        scale /= 2.0;
    }
    let after = meter.tokens(&new, tools_est);
    if after >= before {
        return None;
    }
    *messages = new;
    Some(Compaction { kind: "quick", summary: Some(summary.trim().to_string()), before, after })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_image_is_sent_only_once() {
        let shot = |id: &str| {
            json!({"role": "tool", "tool_call_id": id, "name": "browser", "content": [
                {"type": "text", "text": "Ekran görüntüsü ektedir."}, {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,AAAA"}}]})
        };
        let call = |id: &str| json!({"role": "assistant", "content": "", "tool_calls": [{"id": id, "type": "function", "function": {"name": "browser", "arguments": "{}"}}]});
        let photo = json!({"role": "user", "content": [{"type": "text", "text": "bu ne?"}, {"type": "image_url", "image_url": {"url": "data:,"}}]});
        let mut m = vec![json!({"role": "system", "content": "s"}), photo.clone(), call("1"), shot("1")];
        drop_seen_images(&mut m);
        assert!(m[3]["content"].is_array(), "model görseli henüz görmedi");
        m.extend([json!({"role": "user", "content": "acele et"}), call("2"), shot("2")]);
        drop_seen_images(&mut m);
        // Görülen görsel atılır; kalan, dosyaya yazılan metnin aynısıdır. Kullanıcının kendi görseli kalır.
        assert_eq!(m[3]["content"], "Ekran görüntüsü ektedir.");
        assert!(m[6]["content"].is_array());
        assert_eq!(m[1], photo);
        let c = Compaction { kind: "trim", summary: None, before: 2, after: 1 };
        assert_eq!(c.record(&m)["messages"][5]["content"], "Ekran görüntüsü ektedir.");
    }

    /// Modele giden istemler sıkıştırmaya kadar yalnızca sonuna eklenerek büyür: hem görevin adımlarında hem sonraki turda
    /// (geçmiş dosyadan kurulunca). Eskiden her üç sayfada bir eski sayfalar kısaltılıyor, sohbet baştan okunuyordu.
    #[test]
    fn the_prompt_only_grows_at_its_end() {
        let page = |n: usize| format!("Sayfa: Sayfa {n} — https://ornek.com/{n}\n{}", "x".repeat(4000));
        let mut file = vec![json!({"role": "user", "content": "Şu on siteyi karşılaştır", "voice": true})];
        let mut live = model_view(file.clone());
        let mut before: Vec<Value> = vec![];
        for i in 0..12 {
            // Modele giden istek: öncekinin başı değişmemiş olmalı (yalnızca görülen görsel düşebilir).
            drop_seen_images(&mut live);
            for (a, b) in before.iter().zip(&live) {
                assert!(a == b || (a["content"].is_array() && b["content"] == tool_text(&a["content"])), "{i}. adımda geçmiş değişti:\n{b}");
            }
            assert!(before.iter().zip(&live).filter(|(a, b)| a != b).count() <= 1);
            before = live.clone();
            let call = json!({"role": "assistant", "content": "", "tool_calls": [{"id": format!("c{i}"), "type": "function", "function": {"name": "browser", "arguments": "{}"}}]});
            let row = json!({"role": "tool", "tool_call_id": format!("c{i}"), "name": "browser", "content": page(i)});
            file.extend([call.clone(), row.clone()]);
            live.push(call);
            let mut seen = row;
            if i % 2 == 0 {
                seen["content"] = json!([{"type": "text", "text": page(i)}, {"type": "image_url", "image_url": {"url": "data:,"}}]);
            }
            live.push(seen);
        }
        let last = json!({"role": "assistant", "content": "Bitti."});
        file.push(last.clone());
        live.push(last);
        drop_seen_images(&mut live);
        assert_eq!(model_view(file), live, "sonraki turun geçmişi görev sırasında gidenle aynı olmalı");
    }

    #[test]
    fn estimate() {
        let m = vec![json!({"role": "user", "content": "a".repeat(3000)})];
        let t = estimate_tokens(&m);
        assert!((1000..1100).contains(&t));
    }

    #[test]
    fn meter_calibrates_to_server_counts() {
        let m = vec![json!({"role": "user", "content": "a".repeat(30000)})];
        let mut meter = Meter::default();
        let est = estimate_tokens(&m);
        meter.observe(est * 13 / 10, &m, 0);
        assert!((meter.ratio() - 1.3).abs() < 0.01);
        assert_eq!(meter.tokens(&m, 0), (est as f64 * meter.ratio()).ceil() as i64);
        // Bağlam aşıldı ama sunucu uzunluğu bildirmedi: oran en az %25 artar.
        meter.observe_overflow(None, &m, 0);
        assert!(meter.ratio() > 1.6);
    }

    #[test]
    fn step_tokens_use_remaining_context_locally() {
        assert_eq!(step_max_tokens(false, 131072, 1000), 8192);
        assert_eq!(step_max_tokens(true, 131072, 10_000), 32768);
        assert_eq!(step_max_tokens(true, 131072, 120_000), 131072 - 120_000 - 256);
        assert_eq!(step_max_tokens(true, 8192, 8000), 1024);
        assert_eq!(out_reserve(131072), 16384);
        assert_eq!(out_reserve(8192), 1024);
    }

    /// Uzun tek bir görev: kullanıcı mesajı + çok sayıda araç adımı.
    fn long_task(steps: usize, out_len: usize) -> Vec<Value> {
        let mut m = vec![json!({"role": "system", "content": "sistem"}), json!({"role": "user", "content": "ESO eklentisini yaz"})];
        for i in 0..steps {
            m.push(json!({"role": "assistant", "content": format!("Adım {i}"), "tool_calls": [{"id": format!("c{i}"), "type": "function",
                "function": {"name": "write_file", "arguments": json!({"path": format!("dosya{i}.lua"), "content": "x".repeat(out_len)}).to_string()}}]}));
            m.push(json!({"role": "tool", "tool_call_id": format!("c{i}"), "name": "write_file", "content": format!("Yazıldı {i} {}", "y".repeat(out_len))}));
        }
        m
    }

    #[test]
    fn trim_shortens_bulky_old_content_inside_one_turn() {
        let mut m = long_task(40, 6000);
        let n_ctx = 131072;
        let meter = Meter::default();
        let before = meter.tokens(&m, 0);
        assert!(before > n_ctx - out_reserve(n_ctx), "test sohbeti bağlamı aşmalı: {before}");
        let llm = LlmClient::new("http://127.0.0.1:9/v1", "yok", None);
        let inp = CompactInput { n_ctx, tools: &[], thinking: crate::llm::Thinking::none(), todos: String::new(), overflow: false, cache: Default::default(), reread: None, file: None };
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let r = rt.block_on(compact(&mut m, &inp, &meter, &llm, &CancellationToken::new(), &|_| {})).unwrap().unwrap();
        assert_eq!(r.kind, "trim", "{r:?}");
        assert!(r.after <= n_ctx * 55 / 100, "{r:?}");
        // Görevin başı ve son adımlar birebir duruyor; eski dosya içerikleri kısaldı ama JSON geçerli.
        assert_eq!(m[1]["content"], "ESO eklentisini yaz");
        let last = &m[m.len() - 1];
        assert!(content_text(&last["content"]).len() > 6000, "son adım korunmalı");
        let old_args: Value = serde_json::from_str(m[2]["tool_calls"][0]["function"]["arguments"].as_str().unwrap()).unwrap();
        assert!(old_args["content"].as_str().unwrap().contains("kısaltıldı"));
        assert_eq!(old_args["path"], "dosya0.lua");
        // Araç çağrısı/yanıt çiftleri bozulmadı.
        for (i, x) in m.iter().enumerate() {
            if x["role"] == "tool" {
                assert!(m[i - 1]["tool_calls"].is_array() || m[i - 1]["role"] == "tool");
            }
        }
    }

    #[test]
    fn long_history_is_shortened_without_the_model() {
        let mut m = vec![json!({"role": "system", "content": "sistem"})];
        for i in 0..200 {
            m.push(json!({"role": "user", "content": format!("{INFO_HEAD}saat {i}{INFO_TAIL}İstek {i}: {}", "a".repeat(300))}));
            m.push(json!({"role": "assistant", "content": "", "tool_calls": [{"id": format!("c{i}"), "type": "function",
                "function": {"name": "write_file", "arguments": json!({"path": format!("dosya{i}.txt"), "content": "x".repeat(900)}).to_string()}}]}));
            m.push(json!({"role": "tool", "tool_call_id": format!("c{i}"), "name": "write_file", "content": "y".repeat(900)}));
            m.push(json!({"role": "assistant", "content": format!("Yanıt {i}")}));
        }
        let (meter, file) = (Meter::default(), std::path::Path::new("sohbet.jsonl"));
        let last = m[m.len() - 1].clone();
        let c = shorten(&mut m, 6000, &meter, &[], "- [ ] Aşama 3", file).unwrap();
        assert_eq!(c.kind, "quick");
        assert!(c.before > 100_000 && c.after < 14_000, "{} → {}", c.before, c.after);
        // Son konuşma olduğu gibi; öncesinin yerinde istekler, yanıtlar, dosyalar, yapılacaklar ve sohbetin dosyası.
        assert_eq!(m[m.len() - 1], last);
        let first = content_text(&m[1]["content"]);
        for t in [SUMMARY_HEAD, "Aşama 3", "İstek 180", "Yanıt 190", "dosya190.txt", "sohbet.jsonl"] {
            assert!(first.contains(t), "{t} yok:\n{first}");
        }
        assert!(!first.contains("saat 180"), "FerIDE'nin eklediği bilgi kullanıcının isteği sanılmamalı");
        assert!(m.windows(2).all(|w| w[1]["role"] != "tool" || w[0]["tool_calls"].is_array()), "araç yanıtı çağrısız kaldı");
        // İkinci kez: önceki özetin içeriği kaybolmaz, iç içe özet oluşmaz.
        for i in 200..400 {
            m.push(json!({"role": "user", "content": format!("İstek {i}: {}", "b".repeat(600))}));
            m.push(json!({"role": "assistant", "content": format!("Yanıt {i}")}));
        }
        shorten(&mut m, 6000, &meter, &[], "", file).unwrap();
        let first = content_text(&m[1]["content"]);
        assert_eq!(first.matches(SUMMARY_HEAD).count(), 1, "{first}");
        assert!(first.contains("dosya190.txt") && first.contains("İstek 360"), "{first}");
        // Kısa sohbete dokunulmaz.
        let mut small = vec![json!({"role": "system", "content": "s"}), json!({"role": "user", "content": "selam"}), json!({"role": "assistant", "content": "merhaba"})];
        assert!(shorten(&mut small, 6000, &meter, &[], "", file).is_none());
    }

    #[test]
    fn summary_cuts_inside_a_single_long_turn() {
        // Kısaltma yetmeyecek kadar çok adım: model özet yazamıyor (sunucu yok) → yedek özet; görev isteği korunur.
        let mut m = long_task(400, 1200);
        let n_ctx = 131072;
        let meter = Meter::default();
        let llm = LlmClient::new("http://127.0.0.1:9/v1", "yok", None);
        let inp = CompactInput { n_ctx, tools: &[], thinking: crate::llm::Thinking::none(), todos: "- [ ] Aşama 3".into(), overflow: false, cache: Default::default(), reread: None, file: None };
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let r = rt.block_on(compact(&mut m, &inp, &meter, &llm, &CancellationToken::new(), &|_| {})).unwrap().unwrap();
        assert_eq!(r.kind, "summary");
        assert!(r.after < n_ctx / 2, "{r:?}");
        let first = content_text(&m[1]["content"]);
        assert_eq!(m[1]["role"], "user");
        assert!(first.starts_with(SUMMARY_HEAD), "{first}");
        assert!(first.contains("ESO eklentisini yaz"), "kullanıcının isteği özette olmalı");
        assert!(first.contains("Aşama 3"), "yapılacaklar özette olmalı");
        assert!(first.contains("Değiştirilen dosyalar: dosya") && first.contains("(ve daha önce "), "yedek özet dosyaları saymalı");
        assert_eq!(m[2]["role"], "assistant", "özetten sonra bir birim başı gelmeli");
        // Yeniden özetlemede kullanıcının isteği özetin içinden bulunur.
        assert_eq!(last_user_request(&m).unwrap().1.trim(), "ESO eklentisini yaz");
    }

    #[test]
    fn a_slow_model_keeps_only_what_it_can_read_soon() {
        // Yavaş okuyan modelde (saniyede ~280 token) sıkıştırmadan sonra dakikalarca beklenmemeli.
        let n_ctx = 196_608;
        let meter = Meter::default();
        let llm = LlmClient::new("http://127.0.0.1:9/v1", "yok", None);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let run = |m: &mut Vec<Value>, reread| {
            let inp = CompactInput { n_ctx, tools: &[], thinking: crate::llm::Thinking::none(), todos: String::new(), overflow: false, cache: Default::default(), reread, file: None };
            rt.block_on(compact(m, &inp, &meter, &llm, &CancellationToken::new(), &|_| {})).unwrap().unwrap()
        };
        let task = long_task(60, 6000);
        let free = run(&mut task.clone(), None);
        assert!(free.kind == "trim" && free.after > 60_000, "{free:?}");
        let mut m = task.clone();
        let slow = run(&mut m, Some(16_800));
        assert!(slow.kind == "summary" && slow.after < 25_000, "{slow:?}");
        assert_eq!(m.last(), task.last(), "son adım birebir kalmalı");
        // Son adım tek başına devse o da kısaltılır.
        let mut huge = long_task(60, 6000);
        huge.last_mut().unwrap()["content"] = json!("z".repeat(400_000));
        let r = run(&mut huge, Some(16_800));
        assert!(r.after < 50_000, "{r:?}");
    }

    #[test]
    fn consecutive_user_messages_are_merged() {
        let mut m = vec![json!({"role": "system", "content": "s"}), json!({"role": "user", "content": "ilk"})];
        push_user(&mut m, json!({"role": "user", "content": "ikinci"}));
        assert_eq!(m.len(), 2);
        assert_eq!(m[1]["content"], "ilk\n\nikinci");
        // Görsel içeren mesaj: parçalar korunur.
        push_user(&mut m, json!({"role": "user", "content": [{"type": "text", "text": "bak"}, {"type": "image_url", "image_url": {"url": "data:,"}}]}));
        let parts = m[1]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[2]["type"], "image_url");
        // Önceki mesaj asistandan ise yeni mesaj eklenir.
        m.push(json!({"role": "assistant", "content": "yanıt"}));
        push_user(&mut m, json!({"role": "user", "content": "sonraki"}));
        assert_eq!(m.len(), 4);
    }

    #[test]
    fn marks_survive_into_later_turns() {
        // Sesli mesaj işaretlenir, görev sürerken gelen mesaja not eklenir; dosyadaki metin değişmez.
        let voice = json!({"role": "user", "content": "nasılsın", "voice": true});
        assert_eq!(model_message(&voice), json!({"role": "user", "content": "[sesli] nasılsın"}));
        let steer = json!({"role": "user", "content": "sadece büyükler", "steer": true});
        assert_eq!(model_message(&steer)["content"], format!("sadece büyükler{STEER_NOTE}"));
        let both = model_message(&json!({"role": "user", "content": "dur", "voice": true, "steer": true}));
        assert_eq!(both["content"], format!("[sesli] dur{STEER_NOTE}"));
        let img = model_message(&json!({"role": "user", "voice": true, "content": [{"type": "image_url", "image_url": {"url": "data:,"}}]}));
        assert_eq!(img["content"][0], json!({"type": "text", "text": "[sesli]"}));
        // Odadaki başka birine söylenmiş olabilecek söz.
        let aside = model_message(&json!({"role": "user", "content": "geliyorum", "voice": true, "aside": true}));
        assert_eq!(aside, json!({"role": "user", "content": "[sesli, belki sana değil] geliyorum"}));
        let aside = model_message(&json!({"role": "user", "content": "geliyorum", "steer": true, "aside": true}));
        assert_eq!(aside, json!({"role": "user", "content": format!("[sesli, belki sana değil] geliyorum{STEER_ASIDE}")}));
        // Asistan ve araç mesajlarına işaret eklenmez; arayüz alanları atılır.
        let a = model_message(&json!({"role": "assistant", "content": "x", "voice": true, "reasoning": "d"}));
        assert_eq!(a, json!({"role": "assistant", "content": "x"}));
    }

    #[test]
    fn later_turns_see_the_same_prompt_prefix() {
        // Görev sırasında modele giden mesajlar, sonraki turda sohbet dosyasından kurulan geçmişin önekidir: aksi halde
        // yerel sunucu sohbetin o noktadan sonrasını her turda baştan işler (yavaş modelde dakikalar).
        let call = json!({"id": "c1", "type": "function", "function": {"name": "read_file", "arguments": "{}"}});
        let mut file: Vec<Value> = vec![json!({"role": "user", "content": "selam"}), json!({"role": "assistant", "content": "merhaba"})];
        // 1. tur sesli: kayıt dosyaya yazılır, modele model_message biçimi gider.
        let mut live = model_view(file.clone());
        let u = json!({"role": "user", "content": "dosyaya bak", "voice": true});
        file.push(u.clone());
        push_user(&mut live, model_message(&u));
        let a = json!({"role": "assistant", "content": "", "tool_calls": [call]});
        let t = json!({"role": "tool", "tool_call_id": "c1", "name": "read_file", "content": "içerik"});
        for m in [&a, &t] {
            file.push(m.clone());
            live.push(m.clone());
        }
        // Görev sürerken iki ek talimat (biri sesli) gelir.
        for s in [json!({"role": "user", "content": "kısa tut", "steer": true}), json!({"role": "user", "content": "acele et", "steer": true, "voice": true})] {
            file.push(s.clone());
            push_user(&mut live, model_message(&s));
        }
        let fin = json!({"role": "assistant", "content": "tamam", "reasoning": "düşündüm", "usage": {"tps": 7}});
        file.push(fin.clone());
        live.push(model_message(&fin));
        // 2. tur: geçmiş dosyadan kurulur ve görev sırasında gidenle aynıdır.
        let next = model_view(file.clone());
        assert_eq!(next, live, "sonraki turun geçmişi görev sırasındakiyle aynı olmalı");
        assert_eq!(next[2]["content"], "[sesli] dosyaya bak");
        assert_eq!(next[5]["content"], format!("kısa tut{STEER_NOTE}\n\n[sesli] acele et{STEER_NOTE}"));
        // Yanıtsız kalan tur (ör. durduruldu): sonraki mesaj görevde sondakine eklenir, dosyada ayrı kayıtlardır.
        file.push(json!({"role": "user", "content": "yazılı soru"}));
        let mut live = model_view(file.clone());
        let u = json!({"role": "user", "content": "ikinci", "voice": true});
        file.push(u.clone());
        push_user(&mut live, model_message(&u));
        let next = model_view(file);
        assert_eq!(next, live);
        assert_eq!(next.last().unwrap()["content"], "yazılı soru\n\n[sesli] ikinci");
    }

    #[test]
    fn unanswered_tool_calls_get_an_answer() {
        let call = |id: &str| json!({"id": id, "type": "function", "function": {"name": "run_command", "arguments": "{}"}});
        let h = vec![
            json!({"role": "user", "content": "a"}),
            json!({"role": "assistant", "content": "", "tool_calls": [call("1"), call("2")]}),
            json!({"role": "tool", "tool_call_id": "1", "name": "run_command", "content": "tamam"}),
            json!({"role": "assistant", "content": "", "tool_calls": [call("3")]}),
            json!({"role": "user", "content": "devam et"}),
        ];
        let v = model_view(h);
        let roles: Vec<&str> = v.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["user", "assistant", "tool", "tool", "assistant", "tool", "user"]);
        assert_eq!(v[3]["tool_call_id"], "2");
        assert_eq!(v[3]["name"], "run_command");
        assert!(v[3]["content"].as_str().unwrap().starts_with("ÇALIŞTIRILMADI"));
        assert_eq!(v[5]["tool_call_id"], "3");
        // Eksiksiz geçmiş değişmez.
        let full = vec![
            json!({"role": "user", "content": "a"}),
            json!({"role": "assistant", "content": "", "tool_calls": [call("1")]}),
            json!({"role": "tool", "tool_call_id": "1", "name": "run_command", "content": "tamam"}),
            json!({"role": "assistant", "content": "bitti"}),
        ];
        assert_eq!(model_view(full.clone()), full);
    }

    #[test]
    fn model_view_starts_at_last_compaction_and_keeps_history() {
        let c = Compaction { kind: "summary", summary: Some("özet".into()), before: 100, after: 10 };
        let view = vec![
            json!({"role": "system", "content": "s"}),
            json!({"role": "user", "content": "[Bağlam özeti] özet"}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "1", "type": "function", "function": {"name": "x", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "1", "content": [{"type": "text", "text": "ekran"}, {"type": "image_url", "image_url": {"url": "data:,"}}]}),
        ];
        let rec = c.record(&view);
        assert_eq!(rec["messages"].as_array().unwrap().len(), 3);
        assert!(rec["messages"][2]["content"].is_string(), "görsel dosyaya yazılmaz");
        let history = vec![
            json!({"role": "user", "content": "eski istek"}),
            json!({"role": "assistant", "content": "eski yanıt", "reasoning": "düşünce"}),
            rec,
            json!({"role": "note", "text": "Bağlam büyütüldü"}),
            json!({"role": "user", "content": "devam et", "auto": true}),
        ];
        let v = model_view(history);
        assert_eq!(v.len(), 4);
        assert_eq!(v[0]["content"], "[Bağlam özeti] özet");
        assert_eq!(v[3]["content"], "devam et");
        assert!(v[3].get("auto").is_none());
        // Kayıt yoksa geçmişin tamamı (notlar ve arayüz alanları hariç).
        let v = model_view(vec![json!({"role": "user", "content": "a"}), json!({"role": "assistant", "content": "b", "usage": {}})]);
        assert_eq!(v.len(), 2);
        assert!(v[1].get("usage").is_none());
    }
}
