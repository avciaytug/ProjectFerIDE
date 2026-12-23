//! Telegram kanalı: kullanıcı telefondan Feride'ye görev verir (yazarak, sesli mesajla ya da fotoğrafla), ara durumu
//! ve sonucu alır, onay isteyen işlemleri oradan onaylar ya da reddeder. Zamanlanmış görevlerin sonuçları da buraya
//! gönderilebilir (bkz. `schedule`).
//!
//! Güvenlik:
//! - Bağlantı yalnızca dışarıya doğrudur (uzun yoklama, `getUpdates`); bilgisayarda hiçbir bağlantı noktası açılmaz.
//! - Yalnızca eşleştirilmiş Telegram hesaplarının özel mesajları kabul edilir; gruplar ve başka hesaplar yok sayılır.
//!   Eşleştirme, FerIDE'de gösterilen, 10 dakika geçerli 6 haneli kodla yapılır (en fazla 5 yanlış deneme).
//! - Mesajlar kullanıcının kendi mesajı gibi ajana gider ama hiçbir ayrıcalık taşımaz: FerIDE'nin izin modu aynen
//!   geçerlidir; onay gereken işlemler Telegram'da düğmeyle sorulur ve yalnızca o onayın gönderildiği sohbetten yanıtlanabilir.
//! - Bot anahtarı şifreli sır deposunda durur; adresler hata iletilerinden çıkarılır, anahtar hiçbir yere yazılmaz.
//!   Mesaj içerikleri günlüğe yazılmaz.
//! - FerIDE kapalıyken gönderilmiş (10 dakikadan eski) mesajlar çalıştırılmaz.
//! - Telegram mesajları Telegram'ın sunucularından geçer (uçtan uca şifreli değildir); ekran görüntüsü gönderilmez.

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

use crate::agent::report::{self, Report};
use crate::agent::{self, ApprovalAnswer, StartOptions};
use crate::config::TelegramUser;
use crate::core::Core;
use crate::util::truncate_end;

/// Bot anahtarının sır deposundaki adı.
pub const TOKEN_KEY: &str = "telegram_bot_token";
const DEFAULT_API: &str = "https://api.telegram.org";
const PAIR_TTL: Duration = Duration::from_secs(600);
const PAIR_MAX_ATTEMPTS: u32 = 5;
/// Bundan eski mesajlar çalıştırılmaz (FerIDE kapalıyken gönderilmiş).
const STALE_SECS: i64 = 600;
const POLL_TIMEOUT_SECS: u64 = 50;
/// Bir Telegram mesajına sığan metin (sınır 4096; biraz pay bırakılır).
const CHUNK_CHARS: usize = 3500;
/// İlerleme mesajı en sık bu aralıkla güncellenir.
const PROGRESS_EVERY: Duration = Duration::from_secs(4);
const MAX_VOICE_BYTES: u64 = 20 << 20;
const MAX_VOICE_SECS: u64 = 600;
const MAX_PHOTO_BYTES: u64 = 10 << 20;
/// Sonuç mesajında ajanın yanıtının kelime sınırı.
const REPLY_WORDS: usize = 700;

const HELP: &str = "Ne yapabilirsiniz:\n\
• Görevinizi yazın ya da sesli mesaj gönderin; fotoğraf da gönderebilirsiniz.\n\
• Görev sürerken yazdıklarınız ek talimat olarak iletilir; \"dur\" yazarsanız görev durur.\n\
• Onay isteyen işlemleri size düğmeyle sorarım.\n\
• \"Her sabah 9'da haberleri özetle\" gibi zamanlanmış görevler de verebilirsiniz.\n\n\
Komutlar:\n\
/yeni — yeni sohbet\n\
/dur — çalışan görevi durdur\n\
/durum — görevin durumu\n\
/gorevler — zamanlanmış görevler\n\
/yardim — bu yardım";

/// Görünen durum.
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    /// off | connecting | connected | error
    pub state: String,
    /// Botun kullanıcı adı (@ olmadan).
    pub bot: Option<String>,
    pub error: Option<String>,
}

impl Default for Status {
    fn default() -> Self {
        Self { state: "off".into(), bot: None, error: None }
    }
}

struct Pairing {
    code: String,
    expires: Instant,
    attempts: u32,
}

/// Diske yazılan durum (`<veri>/telegram.json`).
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// Bu durumun ait olduğu bot (anahtar değişirse sıfırlanır).
    #[serde(default)]
    bot_id: i64,
    /// Sıradaki güncelleme kimliği.
    #[serde(default)]
    offset: i64,
    /// Telegram sohbeti → o sohbette sürmekte olan FerIDE sohbeti.
    #[serde(default)]
    chats: HashMap<String, String>,
}

/// Telegram'a bildirilen bir FerIDE sohbeti (o turun onayları ve sonucu oraya gider).
struct Watch {
    /// Yanıtın gideceği sohbet; yoksa eşleştirilmiş bütün hesaplar (zamanlanmış görevler).
    chat: Option<i64>,
    /// Zamanlanmış görevin adı.
    label: Option<String>,
    /// "Çalışıyorum" mesajı (sohbet, mesaj).
    progress: Option<(i64, i64)>,
    started: Instant,
    last_edit: Option<Instant>,
    shown: String,
    pending: String,
}

struct ApprovalMsg {
    session: String,
    msgs: Vec<(i64, i64)>,
    html: String,
}

struct Inner {
    status: Status,
    pairing: Option<Pairing>,
    saved: Saved,
    watches: HashMap<String, Watch>,
    approvals: HashMap<String, ApprovalMsg>,
    hinted: HashMap<i64, Instant>,
    api: Option<Api>,
}

pub struct Telegram {
    file: PathBuf,
    inner: Mutex<Inner>,
    cancel: Mutex<Option<CancellationToken>>,
}

impl Telegram {
    pub fn new(file: PathBuf) -> Self {
        let saved = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self {
            file,
            inner: Mutex::new(Inner {
                status: Status::default(),
                pairing: None,
                saved,
                watches: HashMap::new(),
                approvals: HashMap::new(),
                hinted: HashMap::new(),
                api: None,
            }),
            cancel: Mutex::new(None),
        }
    }

    fn persist(&self, inner: &Inner) {
        if let Ok(b) = serde_json::to_vec_pretty(&inner.saved) {
            if let Err(e) = crate::util::write_atomic(&self.file, &b) {
                tracing::warn!("telegram.json yazılamadı: {e}");
            }
        }
    }

    /// Arayüze giden durum.
    pub fn status_json(&self, core: &Core) -> Value {
        let s = core.settings().telegram;
        let configured = core.secrets.is_set(TOKEN_KEY);
        let inner = self.inner.lock().unwrap();
        let now = Instant::now();
        let pairing = inner
            .pairing
            .as_ref()
            .filter(|p| p.expires > now)
            .map(|p| json!({"code": p.code, "expires_secs": (p.expires - now).as_secs()}));
        json!({
            "state": inner.status.state,
            "bot": inner.status.bot,
            "error": inner.status.error,
            "configured": configured,
            "enabled": s.enabled,
            "users": s.allowed_users,
            "pairing": pairing,
        })
    }

    fn set_status(&self, core: &Core, state: &str, bot: Option<String>, error: Option<String>) {
        {
            let mut i = self.inner.lock().unwrap();
            // Bağlantı sorunları günlüğe de yazılır (aynı hata tekrarlanırsa bir kez). Metin anahtar içermez (bkz. redact).
            if let Some(e) = error.as_deref().filter(|e| i.status.error.as_deref() != Some(*e)) {
                tracing::warn!("Telegram: {}", redact(e, ""));
            } else if state == "connected" && i.status.state == "error" {
                tracing::info!("Telegram: bağlantı yeniden kuruldu");
            }
            i.status.state = state.into();
            if bot.is_some() || state == "off" {
                i.status.bot = bot;
            }
            i.status.error = error;
        }
        core.events.emit("telegram.status", self.status_json(core));
    }

    /// Eşleştirme kodu üretir (10 dakika geçerli). Kullanıcı bu kodu bota gönderince hesabı eklenir.
    pub fn start_pairing(&self, core: &Core) -> anyhow::Result<(String, u64)> {
        if !core.secrets.is_set(TOKEN_KEY) {
            anyhow::bail!("Önce bot anahtarını kaydedin.");
        }
        let b = *uuid::Uuid::new_v4().as_bytes();
        let code = format!("{:06}", u32::from_le_bytes([b[0], b[1], b[2], b[3]]) % 1_000_000);
        self.inner.lock().unwrap().pairing = Some(Pairing { code: code.clone(), expires: Instant::now() + PAIR_TTL, attempts: 0 });
        core.events.emit("telegram.status", self.status_json(core));
        Ok((code, PAIR_TTL.as_secs()))
    }

    pub fn cancel_pairing(&self, core: &Core) {
        self.inner.lock().unwrap().pairing = None;
        core.events.emit("telegram.status", self.status_json(core));
    }

    /// Eşleştirilmiş bir hesabı kaldırır.
    pub fn remove_user(&self, core: &Core, id: i64) -> anyhow::Result<()> {
        let mut users = core.settings().telegram.allowed_users;
        users.retain(|u| u.id != id);
        core.update_settings(&json!({"telegram": {"allowed_users": users}}))?;
        {
            let mut i = self.inner.lock().unwrap();
            i.saved.chats.remove(&id.to_string());
            self.persist(&i);
        }
        core.events.emit("telegram.status", self.status_json(core));
        Ok(())
    }

    /// Zamanlanmış görevin onayları ve sonucu eşleştirilmiş bütün hesaplara gönderilsin.
    pub fn watch_broadcast(&self, session: &str, label: &str) {
        self.inner.lock().unwrap().watches.insert(
            session.to_string(),
            Watch {
                chat: None,
                label: Some(label.to_string()),
                progress: None,
                started: Instant::now(),
                last_edit: None,
                shown: String::new(),
                pending: String::new(),
            },
        );
    }

    fn watch_chat(&self, session: &str, chat: i64, progress: Option<i64>) {
        self.inner.lock().unwrap().watches.insert(
            session.to_string(),
            Watch {
                chat: Some(chat),
                label: None,
                progress: progress.map(|m| (chat, m)),
                started: Instant::now(),
                last_edit: None,
                shown: String::new(),
                pending: String::new(),
            },
        );
    }

    pub fn unwatch(&self, session: &str) {
        self.inner.lock().unwrap().watches.remove(session);
    }

    fn watching(&self, session: &str) -> bool {
        self.inner.lock().unwrap().watches.contains_key(session)
    }

    fn current_session(&self, core: &Core, chat: i64) -> Option<String> {
        let sid = self.inner.lock().unwrap().saved.chats.get(&chat.to_string()).cloned()?;
        (crate::sessions::valid_id(&sid) && core.sessions.meta(&sid).is_ok()).then_some(sid)
    }

    fn set_current_session(&self, chat: i64, session: Option<&str>) {
        let mut i = self.inner.lock().unwrap();
        match session {
            Some(s) => i.saved.chats.insert(chat.to_string(), s.to_string()),
            None => i.saved.chats.remove(&chat.to_string()),
        };
        self.persist(&i);
    }

    fn api(&self) -> Option<Api> {
        self.inner.lock().unwrap().api.clone()
    }
}

/// Ayarlara ve bot anahtarına göre bağlantıyı (yeniden) başlatır ya da kapatır.
pub fn restart(core: &Arc<Core>) {
    let tg = &core.telegram;
    if let Some(c) = tg.cancel.lock().unwrap().take() {
        c.cancel();
    }
    tg.inner.lock().unwrap().api = None;
    let enabled = core.settings().telegram.enabled;
    let Some(token) = core.secrets.get(TOKEN_KEY).filter(|_| enabled) else {
        tg.set_status(core, "off", None, None);
        return;
    };
    let cancel = CancellationToken::new();
    *tg.cancel.lock().unwrap() = Some(cancel.clone());
    let core2 = Arc::clone(core);
    tokio::spawn(async move { run(core2, Api::new(token), cancel).await });
}

/// Eşleştirilmiş hesaplara deneme mesajı gönderir. Dönüş: gönderilen hesap sayısı.
pub async fn send_test(core: &Arc<Core>) -> anyhow::Result<usize> {
    let api = core.telegram.api().ok_or_else(|| anyhow::anyhow!("Telegram bağlı değil."))?;
    let users = core.settings().telegram.allowed_users;
    if users.is_empty() {
        anyhow::bail!("Henüz eşleştirilmiş bir Telegram hesabı yok.");
    }
    let mut n = 0;
    for u in users {
        if api.send_md(u.id, "👋 FerIDE'den deneme mesajı: bağlantı çalışıyor.").await.is_some() {
            n += 1;
        }
    }
    Ok(n)
}

// ------------------------------------------------------------------------------------------------ Telegram API

#[derive(Debug)]
enum TgError {
    Net(String),
    Api { code: i64, desc: String, retry_after: Option<u64> },
}

impl TgError {
    fn is_auth(&self) -> bool {
        matches!(self, TgError::Api { code: 401 | 404, .. })
    }
}

impl std::fmt::Display for TgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TgError::Net(s) => write!(f, "{s}"),
            TgError::Api { code, desc, .. } => write!(f, "Telegram {code}: {desc}"),
        }
    }
}

#[derive(Clone)]
struct Api {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl Api {
    fn new(token: String) -> Self {
        // Testlerde sahte bir Telegram sunucusu kullanılabilir (yalnızca ortam değişkeniyle; ayarlardan değiştirilemez).
        let base = std::env::var("FERIDE_TELEGRAM_API").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| DEFAULT_API.into());
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .user_agent(concat!("FerIDE/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default();
        Self { http, base: base.trim_end_matches('/').to_string(), token: token.trim().to_string() }
    }

    /// Hata iletilerinden anahtarı çıkarır.
    fn redact(&self, s: &str) -> String {
        redact(s, &self.token)
    }

    async fn call(&self, method: &str, body: &Value, timeout: Duration) -> Result<Value, TgError> {
        let url = format!("{}/bot{}/{}", self.base, self.token, method);
        let r = self
            .http
            .post(&url)
            .json(body)
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| TgError::Net(self.redact(&e.without_url().to_string())))?;
        let status = r.status().as_u16() as i64;
        let v: Value = r.json().await.map_err(|e| TgError::Net(self.redact(&e.without_url().to_string())))?;
        if v["ok"].as_bool() == Some(true) {
            return Ok(v["result"].clone());
        }
        Err(TgError::Api {
            code: v["error_code"].as_i64().unwrap_or(status),
            desc: self.redact(v["description"].as_str().unwrap_or("")),
            retry_after: v["parameters"]["retry_after"].as_u64(),
        })
    }

    /// Mesaj gönderme/düzenleme: hız sınırına takılınca (429) bekleyip bir kez daha dener.
    async fn post(&self, method: &str, body: &Value) -> Result<Value, TgError> {
        match self.call(method, body, Duration::from_secs(30)).await {
            Err(TgError::Api { code: 429, retry_after, .. }) => {
                tokio::time::sleep(Duration::from_secs(retry_after.unwrap_or(3).min(30))).await;
                self.call(method, body, Duration::from_secs(30)).await
            }
            r => r,
        }
    }

    /// HTML biçimli mesaj; biçim hatasında düz metin olarak yeniden dener. Dönüş: mesaj kimliği.
    async fn send_html(&self, chat: i64, html: &str, plain: &str, markup: Option<&Value>) -> Option<i64> {
        let mut body = json!({"chat_id": chat, "text": html, "parse_mode": "HTML", "link_preview_options": {"is_disabled": true}});
        if let Some(m) = markup {
            body["reply_markup"] = m.clone();
        }
        let r = match self.post("sendMessage", &body).await {
            Err(TgError::Api { code: 400, .. }) => {
                body["text"] = json!(plain);
                body.as_object_mut().map(|o| o.remove("parse_mode"));
                self.post("sendMessage", &body).await
            }
            r => r,
        };
        match r {
            Ok(m) => m["message_id"].as_i64(),
            Err(e) => {
                tracing::warn!("Telegram mesajı gönderilemedi: {e}");
                None
            }
        }
    }

    /// Markdown metni (ajanın yanıtı) parçalara bölüp gönderir. Dönüş: son mesajın kimliği.
    async fn send_md(&self, chat: i64, md: &str) -> Option<i64> {
        let mut last = None;
        for part in split_md(md, CHUNK_CHARS) {
            last = self.send_html(chat, &md_to_html(&part), &part, None).await;
        }
        last
    }

    async fn edit_html(&self, chat: i64, message: i64, html: &str, markup: Option<&Value>) {
        let mut body = json!({"chat_id": chat, "message_id": message, "text": html, "parse_mode": "HTML",
                              "link_preview_options": {"is_disabled": true}});
        if let Some(m) = markup {
            body["reply_markup"] = m.clone();
        }
        if let Err(e) = self.post("editMessageText", &body).await {
            if !e.to_string().contains("not modified") {
                tracing::debug!("Telegram mesajı düzenlenemedi: {e}");
            }
        }
    }

    /// Kullanıcının gönderdiği bir dosyayı indirir.
    async fn download(&self, file_id: &str, max: u64) -> Result<Vec<u8>, String> {
        let f = self.call("getFile", &json!({"file_id": file_id}), Duration::from_secs(30)).await.map_err(|e| e.to_string())?;
        if f["file_size"].as_u64().unwrap_or(0) > max {
            return Err("dosya çok büyük".into());
        }
        let path = f["file_path"].as_str().filter(|p| !p.contains("..") && !p.starts_with('/')).ok_or("dosya yolu alınamadı")?;
        let url = format!("{}/file/bot{}/{}", self.base, self.token, path);
        let r = self
            .http
            .get(&url)
            .timeout(Duration::from_secs(120))
            .send()
            .await
            .map_err(|e| self.redact(&e.without_url().to_string()))?;
        if !r.status().is_success() {
            return Err(format!("indirilemedi ({})", r.status().as_u16()));
        }
        let b = r.bytes().await.map_err(|e| self.redact(&e.without_url().to_string()))?;
        if b.len() as u64 > max {
            return Err("dosya çok büyük".into());
        }
        Ok(b.to_vec())
    }
}

fn redact(s: &str, token: &str) -> String {
    let mut out = if token.len() >= 8 { s.replace(token, "***") } else { s.to_string() };
    // Anahtar başka bir biçimde geçerse diye: "123456:AAAA…" kalıbı.
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{6,12}:[A-Za-z0-9_-]{30,}").unwrap());
    out = RE.replace_all(&out, "***").into_owned();
    out
}

// ------------------------------------------------------------------------------------------------ biçimlendirme

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Satır içi Markdown → Telegram HTML: `kod`, **kalın**, __kalın__, [bağlantı](https://…).
fn inline(s: &str) -> String {
    static BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*([^*\n]+?)\*\*|__([^_\n]+?)__").unwrap());
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]\n]+)\]\((https?://[^\s)]+)\)").unwrap());
    let parts: Vec<&str> = s.split('`').collect();
    let closed = parts.len() % 2 == 1; // ters tırnaklar çift mi
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        let odd = i % 2 == 1;
        // Eşi olmayan son ters tırnak düz metin olarak kalır.
        let is_code = odd && (closed || i + 1 < parts.len());
        if is_code {
            out.push_str(&format!("<code>{}</code>", esc(p)));
        } else {
            if odd {
                out.push('`');
            }
            let e = esc(p);
            let e = LINK.replace_all(&e, "<a href=\"$2\">$1</a>");
            let e = BOLD.replace_all(&e, |c: &regex::Captures| format!("<b>{}</b>", c.get(1).or(c.get(2)).map(|m| m.as_str()).unwrap_or("")));
            out.push_str(&e);
        }
    }
    out
}

/// Ajanın Markdown yanıtını Telegram'ın anladığı HTML'e çevirir (başlık → kalın, madde → •, kod blokları → <pre>).
pub fn md_to_html(md: &str) -> String {
    let mut out = String::new();
    let mut code: Option<String> = None;
    for line in md.lines() {
        let t = line.trim_start();
        if t.starts_with("```") {
            match code.take() {
                Some(c) => out.push_str(&format!("<pre>{}</pre>\n", esc(c.trim_end_matches('\n')))),
                None => code = Some(String::new()),
            }
            continue;
        }
        if let Some(c) = code.as_mut() {
            c.push_str(line);
            c.push('\n');
            continue;
        }
        let indent = &line[..line.len() - t.len()];
        let html = if let Some(h) = t.strip_prefix("#").map(|h| h.trim_start_matches('#')).filter(|h| h.starts_with(' ')) {
            format!("<b>{}</b>", inline(h.trim()))
        } else if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ ")) {
            format!("{}• {}", esc(indent), inline(rest))
        } else if let Some(rest) = t.strip_prefix("> ") {
            format!("<i>{}</i>", inline(rest))
        } else if t.chars().all(|c| c == '-' || c == '*' || c == '_') && t.len() >= 3 {
            "──────".to_string()
        } else {
            inline(line)
        };
        out.push_str(&html);
        out.push('\n');
    }
    if let Some(c) = code {
        out.push_str(&format!("<pre>{}</pre>\n", esc(c.trim_end_matches('\n'))));
    }
    out.trim_end().to_string()
}

/// Uzun Markdown metnini Telegram mesajlarına sığacak parçalara böler; kod bloğunun ortasından bölünürse blok
/// parçanın sonunda kapatılıp sonrakinde yeniden açılır.
pub fn split_md(md: &str, max: usize) -> Vec<String> {
    let mut parts = vec![];
    let mut cur = String::new();
    let mut in_code = false;
    let mut cur_len = 0usize;
    let push = |parts: &mut Vec<String>, cur: &mut String, cur_len: &mut usize, in_code: bool| {
        if in_code {
            cur.push_str("```\n");
        }
        if !cur.trim().is_empty() {
            parts.push(cur.trim_end().to_string());
        }
        cur.clear();
        *cur_len = 0;
        if in_code {
            cur.push_str("```\n");
            *cur_len = 4;
        }
    };
    for line in md.lines() {
        let n = line.chars().count() + 1;
        let fence = line.trim_start().starts_with("```");
        // Kod bloğunu kapatan satır taşsa da aynı parçada kalır (boş blok açılmasın).
        if cur_len + n > max && cur_len > 0 && !(fence && in_code) {
            push(&mut parts, &mut cur, &mut cur_len, in_code);
        }
        if n > max {
            // Tek satır sığmıyor: karakter sınırından böl.
            let chars: Vec<char> = line.chars().collect();
            for c in chars.chunks(max.saturating_sub(8).max(1)) {
                cur.push_str(&c.iter().collect::<String>());
                cur.push('\n');
                cur_len += c.len() + 1;
                push(&mut parts, &mut cur, &mut cur_len, in_code);
            }
            continue;
        }
        if fence {
            in_code = !in_code;
        }
        cur.push_str(line);
        cur.push('\n');
        cur_len += n;
    }
    if !cur.trim().is_empty() && cur.trim() != "```" {
        parts.push(cur.trim_end().to_string());
    }
    parts
}

fn fmt_elapsed(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s < 60 {
        format!("{s} sn")
    } else if s < 3600 {
        format!("{} dk {} sn", s / 60, s % 60)
    } else {
        format!("{} sa {} dk", s / 3600, (s % 3600) / 60)
    }
}

fn state_line(state: &str) -> &'static str {
    match state {
        "completed" => "✅ Bitti",
        "error" => "⚠️ Hata ile bitti",
        "cancelled" => "⏹ Durduruldu",
        "loop" | "repetition" => "⚠️ Ajan aynı adımları tekrarladığı için durduruldu",
        "max_steps" => "⚠️ Adım sınırına ulaşıldı",
        "length" => "⚠️ Yanıt uzunluk sınırına takıldı",
        "running" => "⏳ Çalışıyor",
        _ => "Bitti",
    }
}

/// Görev bitince gönderilen mesaj (Markdown).
fn final_text(r: &Report, label: Option<&str>, unsent: &[String]) -> String {
    let mut head = state_line(&r.state).to_string();
    if let Some(s) = r.seconds {
        head.push_str(&format!(" · {}", fmt_elapsed(s)));
    }
    let mut out = match label {
        Some(l) => format!("⏰ **{l}** — {head}"),
        None => head,
    };
    if let Some(reply) = r.reply.as_deref().filter(|t| !t.trim().is_empty()) {
        out.push_str("\n\n");
        out.push_str(reply.trim());
        if r.reply_truncated {
            out.push_str("\n\n(Yanıtın devamı FerIDE'deki sohbette.)");
        }
    }
    if let Some(e) = &r.error {
        out.push_str(&format!("\n\nHata: {}", truncate_end(e, 600)));
    }
    if !r.changed.is_empty() {
        out.push_str("\n\n**Değişen dosyalar:**");
        for c in r.changed.iter().take(12) {
            out.push_str(&format!("\n- {} ({})", c.path, c.kind));
        }
        let more = r.changed.len().saturating_sub(12) + r.changed_more;
        if more > 0 {
            out.push_str(&format!("\n- … ve {more} dosya daha"));
        }
    }
    if !unsent.is_empty() {
        out.push_str("\n\nŞu ek talimatlarınız göreve ulaşmadan görev bitti; isterseniz yeniden gönderin:");
        for u in unsent {
            out.push_str(&format!("\n- {}", truncate_end(u, 200)));
        }
    }
    out
}

/// Komutlar ("/yeni", "/dur"…). Telegram komut adları yalnızca Latin harfi alır; Türkçe yazımlar da kabul edilir.
#[derive(Debug, PartialEq)]
enum Cmd {
    Help,
    New,
    Stop,
    Status,
    Schedules,
}

fn parse_command(text: &str) -> Option<Cmd> {
    let t = text.trim().strip_prefix('/')?;
    let word = t.split_whitespace().next().unwrap_or("");
    let word = word.split('@').next().unwrap_or("").replace('İ', "i").to_lowercase();
    Some(match word.as_str() {
        "yeni" | "new" | "yenisohbet" => Cmd::New,
        "dur" | "durdur" | "stop" | "iptal" => Cmd::Stop,
        "durum" | "status" => Cmd::Status,
        "gorevler" | "görevler" | "zamanlanmis" | "zamanlanmış" | "schedules" => Cmd::Schedules,
        _ => Cmd::Help, // /start, /yardim, /help ve bilinmeyenler
    })
}

/// Görev sürerken yazılan "dur", "iptal" gibi tek kelimeler görevi durdurur.
fn is_stop_word(t: &str) -> bool {
    let n = t.trim().trim_matches(|c: char| !c.is_alphanumeric()).replace('İ', "i").to_lowercase();
    matches!(n.as_str(), "dur" | "durdur" | "iptal" | "vazgeç" | "vazgec" | "stop" | "kes")
}

/// Onay düğmesinin verisi: "a|<sohbet>|<onay>|y|n".
fn parse_callback(data: &str) -> Option<(&str, &str, bool)> {
    let mut it = data.split('|');
    if it.next()? != "a" {
        return None;
    }
    let (sid, aid, ans) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || !crate::sessions::valid_id(sid) || aid.is_empty() || aid.len() > 32 {
        return None;
    }
    Some((sid, aid, ans == "y"))
}

fn display_name(from: &Value) -> String {
    let first = from["first_name"].as_str().unwrap_or("");
    let last = from["last_name"].as_str().unwrap_or("");
    let mut name = format!("{first} {last}").trim().to_string();
    if let Some(u) = from["username"].as_str() {
        name = if name.is_empty() { format!("@{u}") } else { format!("{name} (@{u})") };
    }
    if name.is_empty() {
        name = from["id"].as_i64().map(|i| i.to_string()).unwrap_or_default();
    }
    truncate_end(&name, 80)
}

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

// ------------------------------------------------------------------------------------------------ çalışma döngüsü

async fn sleep_or_cancel(cancel: &CancellationToken, secs: u64) -> bool {
    tokio::select! {
        _ = cancel.cancelled() => true,
        _ = tokio::time::sleep(Duration::from_secs(secs)) => false,
    }
}

async fn run(core: Arc<Core>, api: Api, cancel: CancellationToken) {
    let tg = &core.telegram;
    tg.set_status(&core, "connecting", None, None);
    let mut backoff = 5;
    let me = loop {
        match api.call("getMe", &json!({}), Duration::from_secs(20)).await {
            Ok(me) => break me,
            Err(e) if e.is_auth() => {
                tg.set_status(&core, "error", None, Some("Bot anahtarı geçersiz. BotFather'ın verdiği anahtarı yeniden yapıştırın.".into()));
                return;
            }
            Err(e) => {
                tg.set_status(&core, "error", None, Some(format!("Telegram'a bağlanılamadı ({e}); yeniden deneniyor.")));
                if sleep_or_cancel(&cancel, backoff).await {
                    return;
                }
                backoff = (backoff * 2).min(60);
            }
        }
    };
    if cancel.is_cancelled() {
        return;
    }
    let bot = me["username"].as_str().map(String::from);
    let bot_id = me["id"].as_i64().unwrap_or(0);
    {
        let mut i = tg.inner.lock().unwrap();
        // Başka bir bot: eski botun güncelleme sırası ve sohbetleri geçersiz.
        if i.saved.bot_id != bot_id {
            i.saved = Saved { bot_id, ..Default::default() };
            tg.persist(&i);
        }
        i.api = Some(api.clone());
    }
    tg.set_status(&core, "connected", bot.clone(), None);
    tracing::info!("Telegram bağlandı: @{}", bot.as_deref().unwrap_or("?"));
    let commands = json!({"commands": [
        {"command": "yeni", "description": "Yeni sohbet"},
        {"command": "dur", "description": "Çalışan görevi durdur"},
        {"command": "durum", "description": "Görevin durumu"},
        {"command": "gorevler", "description": "Zamanlanmış görevler"},
        {"command": "yardim", "description": "Yardım"}
    ]});
    if let Err(e) = api.call("setMyCommands", &commands, Duration::from_secs(20)).await {
        tracing::debug!("Telegram komut listesi ayarlanamadı: {e}");
    }

    // Ajan olayları: onaylar, ilerleme ve sonuç Telegram'a iletilir.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(listen(Arc::clone(&core), cancel.clone(), tx));
    tokio::spawn(worker(Arc::clone(&core), api.clone(), cancel.clone(), rx));

    let mut offset = tg.inner.lock().unwrap().saved.offset;
    let mut backoff = 2;
    let mut webhook_cleared = false;
    let mut failing = false;
    loop {
        let body = json!({"offset": offset, "timeout": POLL_TIMEOUT_SECS, "allowed_updates": ["message", "callback_query"]});
        let r = tokio::select! {
            _ = cancel.cancelled() => break,
            r = api.call("getUpdates", &body, Duration::from_secs(POLL_TIMEOUT_SECS + 15)) => r,
        };
        match r {
            Ok(updates) => {
                if failing {
                    failing = false;
                    backoff = 2;
                    tg.set_status(&core, "connected", bot.clone(), None);
                }
                let list = updates.as_array().cloned().unwrap_or_default();
                if list.is_empty() {
                    continue;
                }
                for u in &list {
                    if let Some(id) = u["update_id"].as_i64() {
                        offset = offset.max(id + 1);
                    }
                }
                {
                    let mut i = tg.inner.lock().unwrap();
                    i.saved.offset = offset;
                    tg.persist(&i);
                }
                for u in list {
                    if cancel.is_cancelled() {
                        break;
                    }
                    handle_update(&core, &api, &u).await;
                }
            }
            Err(TgError::Api { code: 409, desc, .. }) if desc.to_lowercase().contains("webhook") && !webhook_cleared => {
                webhook_cleared = true;
                let _ = api.call("deleteWebhook", &json!({}), Duration::from_secs(20)).await;
            }
            Err(TgError::Api { code: 409, .. }) => {
                failing = true;
                tg.set_status(
                    &core,
                    "error",
                    bot.clone(),
                    Some("Bu bot başka bir yerde de kullanılıyor (ör. başka bir bilgisayardaki FerIDE). Bir bot anahtarı aynı anda tek yerde kullanılabilir.".into()),
                );
                if sleep_or_cancel(&cancel, 30).await {
                    break;
                }
            }
            Err(e) if e.is_auth() => {
                tg.set_status(&core, "error", None, Some("Bot anahtarı geçersiz ya da iptal edilmiş. BotFather'dan yeni anahtar alıp yapıştırın.".into()));
                break;
            }
            Err(e) => {
                failing = true;
                tg.set_status(&core, "error", bot.clone(), Some(format!("Telegram bağlantısı kesildi ({e}); yeniden deneniyor.")));
                if sleep_or_cancel(&cancel, backoff).await {
                    break;
                }
                backoff = (backoff * 2).min(60);
            }
        }
    }
    cancel.cancel(); // dinleyici ve gönderici de dursun
}

async fn handle_update(core: &Arc<Core>, api: &Api, u: &Value) {
    if let Some(cb) = u.get("callback_query") {
        on_callback(core, api, cb).await;
    } else if let Some(msg) = u.get("message") {
        on_message(core, api, msg).await;
    }
}

fn is_allowed(core: &Core, user: i64) -> bool {
    core.settings().telegram.allowed_users.iter().any(|u| u.id == user)
}

async fn reply(api: &Api, chat: i64, text: &str) {
    api.send_html(chat, &esc(text), text, None).await;
}

async fn on_message(core: &Arc<Core>, api: &Api, msg: &Value) {
    if msg["chat"]["type"].as_str() != Some("private") || msg["from"]["is_bot"].as_bool() == Some(true) {
        return;
    }
    let (Some(chat), Some(from)) = (msg["chat"]["id"].as_i64(), msg["from"]["id"].as_i64()) else { return };
    let text = msg["text"].as_str().or(msg["caption"].as_str()).unwrap_or("").trim().to_string();
    if !is_allowed(core, from) {
        if try_pair(core, api, chat, &msg["from"], &text).await {
            return;
        }
        // Henüz hiç hesap eşleştirilmediyse nasıl eşleştirileceğini söyle (sohbet başına 10 dakikada bir).
        if core.settings().telegram.allowed_users.is_empty() {
            let hint = {
                let mut i = core.telegram.inner.lock().unwrap();
                let fresh = i.hinted.get(&chat).is_none_or(|t| t.elapsed() > Duration::from_secs(600));
                if fresh {
                    i.hinted.insert(chat, Instant::now());
                }
                fresh
            };
            if hint {
                reply(api, chat, "Bu FerIDE botu henüz eşleştirilmedi. Bilgisayarınızdaki FerIDE'de Ayarlar → Telegram → \"Eşleştir\"e basın ve gösterilen 6 haneli kodu buraya gönderin.").await;
            }
        }
        tracing::info!("Telegram: eşleştirilmemiş bir hesabın mesajı yok sayıldı");
        return;
    }
    let age = now_unix() - msg["date"].as_i64().unwrap_or(0);
    if age > STALE_SECS {
        let mins = age / 60;
        reply(api, chat, &format!(
            "Bu mesaj {mins} dakika önce gönderilmiş; FerIDE o sırada kapalıydı ya da bağlantı yoktu. Güvenlik için eski mesajları çalıştırmıyorum. Hâlâ istiyorsanız yeniden gönderin."
        )).await;
        return;
    }
    if let Some(cmd) = parse_command(&text) {
        command(core, api, chat, cmd).await;
        return;
    }
    // Sesli mesaj: yazıya çevrilip görev olarak verilir.
    let voice = msg.get("voice").or(msg.get("audio")).filter(|v| v["file_id"].is_string());
    if let Some(v) = voice {
        if v["duration"].as_u64().unwrap_or(0) > MAX_VOICE_SECS {
            reply(api, chat, "Sesli mesaj çok uzun (en fazla 10 dakika).").await;
            return;
        }
        let (core, api) = (Arc::clone(core), api.clone());
        let file_id = v["file_id"].as_str().unwrap_or("").to_string();
        let mime = v["mime_type"].as_str().unwrap_or("audio/ogg").to_string();
        tokio::spawn(async move { on_voice(&core, &api, chat, &file_id, &mime, &text).await });
        return;
    }
    if let Some(photos) = msg["photo"].as_array().filter(|p| !p.is_empty()) {
        // En büyük (ama sınırı aşmayan) boyut.
        let pick = photos.iter().rev().find(|p| p["file_size"].as_u64().unwrap_or(0) <= MAX_PHOTO_BYTES).or(photos.first());
        let file_id = pick.and_then(|p| p["file_id"].as_str()).unwrap_or("").to_string();
        let (core, api) = (Arc::clone(core), api.clone());
        tokio::spawn(async move {
            match api.download(&file_id, MAX_PHOTO_BYTES).await {
                Ok(b) => {
                    use base64::Engine;
                    let url = format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&b));
                    let text = if text.is_empty() { "Bu görsele bak ve ne gördüğünü anlat.".to_string() } else { text };
                    on_text(&core, &api, chat, text, vec![url]).await;
                }
                Err(e) => reply(&api, chat, &format!("Fotoğrafı alamadım: {e}")).await,
            }
        });
        return;
    }
    if text.is_empty() {
        reply(api, chat, "Şimdilik yazı, sesli mesaj ve fotoğraf anlıyorum. Dosyaları bilgisayardaki FerIDE'den verebilirsiniz.").await;
        return;
    }
    on_text(core, api, chat, text, vec![]).await;
}

async fn on_voice(core: &Arc<Core>, api: &Api, chat: i64, file_id: &str, mime: &str, caption: &str) {
    if !core.voice.installed() {
        reply(api, chat, "Sesli mesajları anlamam için FerIDE'de ses paketinin kurulu olması gerekiyor (Ayarlar → Ses → Kur). Şimdilik yazarak gönderin.").await;
        return;
    }
    let _ = api.call("sendChatAction", &json!({"chat_id": chat, "action": "typing"}), Duration::from_secs(10)).await;
    let bytes = match api.download(file_id, MAX_VOICE_BYTES).await {
        Ok(b) => b,
        Err(e) => {
            reply(api, chat, &format!("Sesli mesajı alamadım: {e}")).await;
            return;
        }
    };
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let quality = core.settings().voice.stt_quality;
    match core.voice.transcribe(&b64, mime, true, &quality).await {
        Ok(t) => {
            let t = crate::voice::clean_transcript(&t);
            if t.trim().is_empty() {
                reply(api, chat, "Sesli mesajda anlaşılır bir konuşma bulamadım.").await;
                return;
            }
            reply(api, chat, &format!("🎙 «{}»", truncate_end(&t, 1500))).await;
            let text = if caption.is_empty() { t } else { format!("{caption}\n{t}") };
            on_text(core, api, chat, text, vec![]).await;
        }
        Err(e) => reply(api, chat, &format!("Sesli mesajı yazıya çeviremedim: {e}")).await,
    }
}

/// Eşleştirme kodu denetimi. Dönüş: mesaj eşleştirmeyle ilgiliydi (başka işlem yapılmaz).
async fn try_pair(core: &Arc<Core>, api: &Api, chat: i64, from: &Value, text: &str) -> bool {
    let candidate: String = text.trim().trim_start_matches("/start").chars().filter(|c| !c.is_whitespace()).collect();
    enum Outcome {
        Ignore,
        Wrong(bool),
        Paired,
    }
    let outcome = {
        let mut i = core.telegram.inner.lock().unwrap();
        match i.pairing.as_mut() {
            None => Outcome::Ignore,
            Some(p) if p.expires <= Instant::now() => {
                i.pairing = None;
                Outcome::Ignore
            }
            Some(_) if candidate.is_empty() => Outcome::Ignore,
            Some(p) if crate::util::ct_eq(&candidate, &p.code) => {
                i.pairing = None;
                Outcome::Paired
            }
            Some(p) => {
                p.attempts += 1;
                let give_up = p.attempts >= PAIR_MAX_ATTEMPTS;
                if give_up {
                    i.pairing = None;
                }
                Outcome::Wrong(give_up)
            }
        }
    };
    match outcome {
        Outcome::Ignore => false,
        Outcome::Wrong(give_up) => {
            core.events.emit("telegram.status", core.telegram.status_json(core));
            reply(api, chat, if give_up {
                "Çok fazla yanlış deneme; eşleştirme iptal edildi. FerIDE'de yeniden \"Eşleştir\"e basın."
            } else {
                "Kod yanlış. FerIDE'de gösterilen 6 haneli kodu gönderin."
            })
            .await;
            true
        }
        Outcome::Paired => {
            let Some(id) = from["id"].as_i64() else { return true };
            let mut users = core.settings().telegram.allowed_users;
            if !users.iter().any(|u| u.id == id) {
                users.push(TelegramUser { id, name: display_name(from) });
            }
            if let Err(e) = core.update_settings(&json!({"telegram": {"allowed_users": users}})) {
                reply(api, chat, &format!("Eşleştirme kaydedilemedi: {e}")).await;
                return true;
            }
            tracing::info!("Telegram: yeni hesap eşleştirildi");
            core.events.emit("telegram.status", core.telegram.status_json(core));
            reply(api, chat, &format!("✅ Eşleşme tamam! Artık bu sohbetten Feride'ye görev verebilirsiniz.\n\n{HELP}")).await;
            true
        }
    }
}

async fn command(core: &Arc<Core>, api: &Api, chat: i64, cmd: Cmd) {
    let tg = &core.telegram;
    match cmd {
        Cmd::Help => reply(api, chat, HELP).await,
        Cmd::New => {
            tg.set_current_session(chat, None);
            reply(api, chat, "🆕 Yeni sohbet: bir sonraki mesajınız yeni bir sohbette başlar.").await;
        }
        Cmd::Stop => {
            let stopped = tg.current_session(core, chat).is_some_and(|sid| agent::stop(core, &sid));
            reply(api, chat, if stopped { "⏹ Durduruyorum." } else { "Şu an çalışan bir görev yok." }).await;
        }
        Cmd::Status => {
            let text = status_text(core, chat);
            api.send_md(chat, &text).await;
        }
        Cmd::Schedules => {
            let text = schedules_text(core);
            api.send_md(chat, &text).await;
        }
    }
}

fn status_text(core: &Arc<Core>, chat: i64) -> String {
    let Some(sid) = core.telegram.current_session(core, chat) else {
        return "Henüz buradan verilmiş bir görev yok. Görevinizi yazın ya da sesli mesaj gönderin.".into();
    };
    let Ok(r) = report::build(core, &sid, 120) else {
        return "Görevin durumu okunamadı.".into();
    };
    if r.state == "running" {
        let mut out = format!("⏳ Çalışıyor · {} · {} adım", fmt_elapsed(r.seconds.unwrap_or(0.0)), r.steps.unwrap_or(0));
        if let Some(t) = &r.todos {
            out.push_str(&format!("\nYapılacaklar: {}/{}", t.done, t.total));
            if let Some(c) = &t.current {
                out.push_str(&format!(" — şimdi: {c}"));
            }
        }
        if !r.recent_steps.is_empty() {
            out.push_str("\n\nSon adımlar:");
            for s in &r.recent_steps {
                out.push_str(&format!("\n- {}", truncate_end(s, 160)));
            }
        }
        if !r.approvals.is_empty() {
            out.push_str(&format!("\n\n🛡 {} işlem onayınızı bekliyor.", r.approvals.len()));
        }
        out
    } else {
        let mut out = format!("Son görev: {}\n{}", r.title, state_line(&r.state));
        if let Some(reply) = r.reply.as_deref().filter(|t| !t.trim().is_empty()) {
            out.push_str(&format!("\n\n{}", reply.trim()));
        }
        out
    }
}

fn schedules_text(core: &Core) -> String {
    let list = core.schedules.list();
    if list.is_empty() {
        return "Zamanlanmış görev yok. Eklemek için örneğin \"her sabah 9'da haberleri özetle\" yazın.".into();
    }
    let mut out = "⏰ **Zamanlanmış görevler**".to_string();
    for s in &list {
        let next = s.next_run.as_deref().and_then(crate::schedule::parse_ts).map(crate::schedule::fmt_human);
        let state = match (s.enabled, next) {
            (true, Some(n)) => format!("sonraki: {n}"),
            _ => "kapalı".into(),
        };
        out.push_str(&format!("\n- {} — {} ({state})", s.title, s.when.describe()));
    }
    out
}

/// Kullanıcının görev metni: sürmekte olan görev varsa ek talimat olur, yoksa yeni tur başlar.
async fn on_text(core: &Arc<Core>, api: &Api, chat: i64, text: String, images: Vec<String>) {
    let tg = &core.telegram;
    let current = tg.current_session(core, chat);
    if let Some(sid) = &current {
        let run = core.runs.lock().unwrap().get(sid).cloned();
        if let Some(run) = run {
            if images.is_empty() && is_stop_word(&text) {
                agent::stop(core, sid);
                reply(api, chat, "⏹ Durduruyorum.").await;
                return;
            }
            if images.is_empty() {
                run.steer.lock().unwrap().push(text.into());
                reply(api, chat, "📝 Ek talimat olarak ilettim; ajan bir sonraki adımda görecek.").await;
                return;
            }
            reply(api, chat, "Görev sürüyor; fotoğrafı görev bitince yeniden gönderin ya da /dur ile durdurun.").await;
            return;
        }
    }
    let sid = match current {
        Some(s) => s,
        None => match new_session(core) {
            Ok(s) => s,
            Err(e) => {
                reply(api, chat, &format!("Sohbet açılamadı: {e}")).await;
                return;
            }
        },
    };
    tg.set_current_session(chat, Some(&sid));
    let progress = api.send_html(chat, "⏳ Başladım…", "⏳ Başladım…", None).await;
    tg.watch_chat(&sid, chat, progress);
    if let Err(e) = agent::start_with(core, StartOptions { session: Some(sid.clone()), text, images, ..Default::default() }) {
        tg.unwatch(&sid);
        let msg = format!("⚠️ Başlatılamadı: {e}");
        match progress {
            Some(m) => api.edit_html(chat, m, &esc(&msg), None).await,
            None => reply(api, chat, &msg).await,
        }
    }
}

fn new_session(core: &Arc<Core>) -> anyhow::Result<String> {
    let model = core.settings().model.selected.as_ref().map(|p| crate::gguf::base_name(p));
    let meta = core.sessions.create(Some(core.workspace()), model)?;
    core.sessions.touch(&meta.id, |m| m.origin = Some("telegram".into()))?;
    Ok(meta.id)
}

async fn on_callback(core: &Arc<Core>, api: &Api, cb: &Value) {
    let id = cb["id"].as_str().unwrap_or("").to_string();
    let from = cb["from"]["id"].as_i64().unwrap_or(0);
    let chat = cb["message"]["chat"]["id"].as_i64();
    let mut answer = "Bu onay artık geçerli değil.";
    if is_allowed(core, from) {
        if let Some((sid, aid, yes)) = parse_callback(cb["data"].as_str().unwrap_or("")) {
            // Düğme yalnızca onayın gönderildiği sohbette geçerlidir.
            let known = core
                .telegram
                .inner
                .lock()
                .unwrap()
                .approvals
                .get(aid)
                .is_some_and(|a| a.session == sid && a.msgs.iter().any(|(c, _)| Some(*c) == chat));
            if known {
                let a = if yes { ApprovalAnswer::Allow } else { ApprovalAnswer::Deny(Some("Kullanıcı Telegram'dan reddetti.".into())) };
                if agent::answer_approval(core, sid, aid, a, "Telegram") {
                    answer = if yes { "İzin verildi" } else { "Reddedildi" };
                }
            }
        }
    } else {
        answer = "";
    }
    let _ = api.post("answerCallbackQuery", &json!({"callback_query_id": id, "text": answer})).await;
}

// ------------------------------------------------------------------------------------------------ ajan olayları

/// Olay yayınını dinler; Telegram'a bildirilen sohbetlerin işe yarayan olaylarını göndericiye aktarır. Ağ işlemi
/// burada yapılmaz, böylece yayının (her token bir olay) gerisinde kalınmaz.
async fn listen(core: Arc<Core>, cancel: CancellationToken, tx: tokio::sync::mpsc::UnboundedSender<Value>) {
    let mut rx = core.events.subscribe();
    loop {
        let ev = tokio::select! {
            _ = cancel.cancelled() => return,
            r = rx.recv() => r,
        };
        match ev {
            Ok(ev) if ev.topic == "agent" => {
                let kind = ev.data["kind"].as_str().unwrap_or("");
                if !matches!(kind, "approval" | "approval_resolved" | "done" | "status" | "tool_start") {
                    continue;
                }
                let sid = ev.data["session"].as_str().unwrap_or("");
                if kind == "approval_resolved" || core.telegram.watching(sid) {
                    let _ = tx.send(ev.data);
                }
            }
            Ok(_) => {}
            Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => tracing::warn!("Telegram olay dinleyicisi {n} olay kaçırdı"),
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        }
    }
}

async fn worker(core: Arc<Core>, api: Api, cancel: CancellationToken, mut rx: tokio::sync::mpsc::UnboundedReceiver<Value>) {
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            ev = rx.recv() => match ev {
                Some(ev) => on_agent_event(&core, &api, &ev).await,
                None => return,
            },
            _ = tick.tick() => sweep(&core, &api).await,
        }
    }
}

fn targets(core: &Core, chat: Option<i64>) -> Vec<i64> {
    match chat {
        Some(c) => vec![c],
        None => core.settings().telegram.allowed_users.iter().map(|u| u.id).collect(),
    }
}

async fn on_agent_event(core: &Arc<Core>, api: &Api, ev: &Value) {
    let sid = ev["session"].as_str().unwrap_or("").to_string();
    match ev["kind"].as_str().unwrap_or("") {
        "status" | "tool_start" => {
            let line = if ev["kind"] == "tool_start" {
                if ev["sub"].as_bool() == Some(true) {
                    return;
                }
                format!("🔧 {}", truncate_end(ev["summary"].as_str().unwrap_or(""), 200))
            } else {
                truncate_end(ev["text"].as_str().unwrap_or(""), 200)
            };
            if line.trim().is_empty() {
                return;
            }
            if let Some(w) = core.telegram.inner.lock().unwrap().watches.get_mut(&sid) {
                w.pending = line;
            }
            flush_progress(core, api, &sid, false).await;
        }
        "approval" => {
            let (chat, label) = match core.telegram.inner.lock().unwrap().watches.get(&sid) {
                Some(w) => (w.chat, w.label.clone()),
                None => return,
            };
            let aid = ev["id"].as_str().unwrap_or("").to_string();
            let wait = ev["wait"].as_bool().unwrap_or(false);
            let mut html = String::new();
            if let Some(l) = &label {
                html.push_str(&format!("⏰ <b>{}</b>\n", esc(l)));
            }
            if wait {
                html.push_str("✋ <b>Ajan sizi bekliyor</b>\n");
            } else {
                html.push_str(&format!("🛡 <b>Onay gerekiyor</b> — {}\n", esc(ev["reason"].as_str().unwrap_or(""))));
            }
            let summary = ev["summary"].as_str().unwrap_or("");
            html.push_str(&esc(&truncate_end(summary, 900)));
            if let Some(cmd) = ev["command"].as_str().filter(|c| !summary.contains(*c)) {
                html.push_str(&format!("\n<pre>{}</pre>", esc(&truncate_end(cmd, 900))));
            }
            let (yes, no) = if wait { ("▶️ Devam et", "⏹ Vazgeç") } else { ("✅ İzin ver", "❌ Reddet") };
            let markup = json!({"inline_keyboard": [[
                {"text": yes, "callback_data": format!("a|{sid}|{aid}|y")},
                {"text": no, "callback_data": format!("a|{sid}|{aid}|n")}
            ]]});
            let plain = html.replace("<b>", "").replace("</b>", "").replace("<pre>", "").replace("</pre>", "");
            let mut msgs = vec![];
            for c in targets(core, chat) {
                if let Some(m) = api.send_html(c, &html, &plain, Some(&markup)).await {
                    msgs.push((c, m));
                }
            }
            if !msgs.is_empty() {
                core.telegram.inner.lock().unwrap().approvals.insert(aid, ApprovalMsg { session: sid, msgs, html });
            }
        }
        "approval_resolved" => {
            let aid = ev["id"].as_str().unwrap_or("");
            let Some(a) = core.telegram.inner.lock().unwrap().approvals.remove(aid) else { return };
            let ans = ev["answer"].as_str().unwrap_or("");
            let result = if ans.starts_with("Allow") {
                "✅ İzin verildi"
            } else if ans.contains("yanıt verilmedi") {
                "⌛ Süre doldu, yapılmadı"
            } else if ans.contains("durdur") {
                "⏹ Görev durduruldu"
            } else {
                "❌ Reddedildi"
            };
            for (c, m) in a.msgs {
                api.edit_html(c, m, &format!("{}\n\n<b>{result}</b>", a.html), None).await;
            }
        }
        "done" => {
            let unsent: Vec<String> = ev["unsent"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            finish(core, api, &sid, &unsent).await;
        }
        _ => {}
    }
}

/// İlerleme mesajını günceller (en sık `PROGRESS_EVERY` aralıkla; `force` ile hemen).
async fn flush_progress(core: &Arc<Core>, api: &Api, sid: &str, force: bool) {
    let edit = {
        let mut i = core.telegram.inner.lock().unwrap();
        let Some(w) = i.watches.get_mut(sid) else { return };
        let Some((c, m)) = w.progress else { return };
        if w.pending.is_empty() || w.pending == w.shown {
            return;
        }
        if !force && w.last_edit.is_some_and(|t| t.elapsed() < PROGRESS_EVERY) {
            return;
        }
        w.last_edit = Some(Instant::now());
        w.shown = w.pending.clone();
        let html = format!("⏳ <b>Çalışıyorum</b> · {}\n{}", fmt_elapsed(w.started.elapsed().as_secs_f64()), esc(&w.pending));
        (c, m, html)
    };
    api.edit_html(edit.0, edit.1, &edit.2, None).await;
}

/// Görevi bitmiş ama bitiş olayı kaçmış sohbetleri bitirir; bekleyen ilerleme satırlarını gösterir.
async fn sweep(core: &Arc<Core>, api: &Api) {
    let sids: Vec<(String, bool)> = {
        let i = core.telegram.inner.lock().unwrap();
        let runs = core.runs.lock().unwrap();
        i.watches
            .iter()
            .map(|(s, w)| (s.clone(), !runs.contains_key(s) && w.started.elapsed() > Duration::from_secs(10)))
            .collect()
    };
    for (sid, ended) in sids {
        if ended {
            finish(core, api, &sid, &[]).await;
        } else {
            flush_progress(core, api, &sid, false).await;
        }
    }
}

async fn finish(core: &Arc<Core>, api: &Api, sid: &str, unsent: &[String]) {
    let Some(w) = core.telegram.inner.lock().unwrap().watches.remove(sid) else { return };
    // Bu sohbetin yanıtlanmamış onay mesajları artık geçersiz.
    let stale: Vec<ApprovalMsg> = {
        let mut i = core.telegram.inner.lock().unwrap();
        let ids: Vec<String> = i.approvals.iter().filter(|(_, a)| a.session == sid).map(|(k, _)| k.clone()).collect();
        ids.into_iter().filter_map(|k| i.approvals.remove(&k)).collect()
    };
    for a in stale {
        for (c, m) in a.msgs {
            api.edit_html(c, m, &format!("{}\n\n<b>Görev bitti; bu onay artık geçerli değil.</b>", a.html), None).await;
        }
    }
    let r = match report::build(core, sid, REPLY_WORDS) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("Telegram raporu hazırlanamadı: {e}");
            return;
        }
    };
    if let Some((c, m)) = w.progress {
        let mut line = state_line(&r.state).to_string();
        if let Some(s) = r.seconds {
            line.push_str(&format!(" · {}", fmt_elapsed(s)));
        }
        api.edit_html(c, m, &esc(&line), None).await;
    }
    let text = final_text(&r, w.label.as_deref(), unsent);
    for c in targets(core, w.chat) {
        api.send_md(c, &text).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_becomes_telegram_html() {
        let md = "# Özet\nBu **önemli** bir `kod` ve [bağlantı](https://ornek.com/a?b=1&c=2).\n- madde <1>\n```rust\nfn main() { let a = 1 < 2; }\n```\nSon";
        let h = md_to_html(md);
        assert!(h.starts_with("<b>Özet</b>\n"), "{h}");
        assert!(h.contains("Bu <b>önemli</b> bir <code>kod</code>"), "{h}");
        assert!(h.contains("<a href=\"https://ornek.com/a?b=1&amp;c=2\">bağlantı</a>"), "{h}");
        assert!(h.contains("• madde &lt;1&gt;"), "{h}");
        assert!(h.contains("<pre>fn main() { let a = 1 &lt; 2; }</pre>"), "{h}");
        assert!(h.ends_with("Son"));
        // Kapanmamış kod bloğu ve tek ters tırnak HTML'i bozmaz.
        let h = md_to_html("```\nyarım");
        assert_eq!(h, "<pre>yarım</pre>");
        let h = md_to_html("tek ` tırnak <b>");
        assert_eq!(h, "tek ` tırnak &lt;b&gt;");
    }

    #[test]
    fn long_text_is_split_and_code_fences_stay_balanced() {
        let mut md = String::from("Giriş\n```\n");
        for i in 0..400 {
            md.push_str(&format!("satır {i} — biraz uzun bir kod satırı\n"));
        }
        md.push_str("```\nSon söz");
        let parts = split_md(&md, 1000);
        assert!(parts.len() > 5);
        for p in &parts {
            assert!(p.chars().count() <= 1010, "{}", p.chars().count());
            assert_eq!(p.matches("```").count() % 2, 0, "dengesiz kod bloğu: {p}");
        }
        assert!(parts.last().unwrap().ends_with("Son söz"));
        // Tek çok uzun satır da bölünür.
        let parts = split_md(&"a".repeat(2500), 1000);
        assert_eq!(parts.len(), 3);
    }

    #[test]
    fn commands_and_stop_words() {
        assert_eq!(parse_command("/yeni"), Some(Cmd::New));
        assert_eq!(parse_command("/dur@FerideBot"), Some(Cmd::Stop));
        assert_eq!(parse_command("/DURUM"), Some(Cmd::Status));
        assert_eq!(parse_command("/görevler"), Some(Cmd::Schedules));
        assert_eq!(parse_command("/start 123456"), Some(Cmd::Help));
        assert_eq!(parse_command("merhaba"), None);
        assert!(is_stop_word("Dur!"));
        assert!(is_stop_word(" İPTAL "));
        assert!(is_stop_word("vazgeç."));
        assert!(!is_stop_word("dur ve testleri çalıştır"));
    }

    #[test]
    fn callback_data_is_validated() {
        assert_eq!(parse_callback("a|20261218-101010-abcdef|1a2b3c4d5e|y"), Some(("20261218-101010-abcdef", "1a2b3c4d5e", true)));
        assert_eq!(parse_callback("a|20261218-101010-abcdef|1a2b3c4d5e|n"), Some(("20261218-101010-abcdef", "1a2b3c4d5e", false)));
        assert_eq!(parse_callback("a|../x|1|y"), None);
        assert_eq!(parse_callback("b|s|1|y"), None);
        assert_eq!(parse_callback("a|s|1|y|fazla"), None);
    }

    #[test]
    fn token_never_leaks_into_messages() {
        let token = "123456789:AAEhBP0av28_qHoUuU1A2b3C4d5E6f7G8h9";
        let msg = format!("error sending request for url (https://api.telegram.org/bot{token}/getUpdates)");
        let r = redact(&msg, token);
        assert!(!r.contains(token));
        assert!(!r.contains("AAEhBP0av28"));
        // Anahtar bilinmese bile kalıbından tanınır.
        let r = redact(&msg, "");
        assert!(!r.contains("AAEhBP0av28"), "{r}");
    }

    #[test]
    fn final_message_lists_result_and_files() {
        let r = Report {
            session: "s".into(),
            title: "t".into(),
            workspace: None,
            turn: 1,
            state: "completed".into(),
            error: None,
            seconds: Some(75.0),
            steps: Some(3),
            reply: Some("Tamamlandı.".into()),
            reply_truncated: false,
            changed: vec![report::FileChange { path: "src/main.rs".into(), kind: "değişti" }],
            changed_more: 0,
            recent_steps: vec![],
            todos: None,
            approvals: vec![],
            permission_mode: "x".into(),
        };
        let t = final_text(&r, Some("Haber özeti"), &["ek not".into()]);
        assert!(t.starts_with("⏰ **Haber özeti** — ✅ Bitti · 1 dk 15 sn"), "{t}");
        assert!(t.contains("Tamamlandı."));
        assert!(t.contains("- src/main.rs (değişti)"));
        assert!(t.contains("- ek not"));
        assert_eq!(fmt_elapsed(5.0), "5 sn");
        assert_eq!(fmt_elapsed(3725.0), "1 sa 2 dk");
    }

    #[test]
    fn display_names() {
        assert_eq!(display_name(&json!({"id": 5, "first_name": "Aytuğ", "username": "aytug"})), "Aytuğ (@aytug)");
        assert_eq!(display_name(&json!({"id": 5, "username": "aytug"})), "@aytug");
        assert_eq!(display_name(&json!({"id": 5})), "5");
    }
}
