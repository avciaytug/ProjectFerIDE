//! FerIDE'nin MCP sunucusu (`feride mcp`): Claude Code gibi MCP istemcileri için stdio üzerinden ince bir köprü.
//!
//! Amaç, istemcinin (bulut modeli) kullanım hakkını korumak: ağır işi (dosya okuma, kod yazma, çeviri, özet) FerIDE'nin
//! yerel modeli yapar, istemciye yalnızca kısa raporlar döner.
//!
//! Köprü model çalıştırmaz ve FerIDE'nin verilerine dokunmaz: açık FerIDE'nin yerel sunucusuna (`<veri>/run/instance.json`
//! içindeki port ve jetonla) WebSocket RPC ile bağlanır. Her araç çağrısı kendi bağlantısını açar; çağrı iptal edilirse
//! bağlantı kapanır ve FerIDE tarafındaki bekleme ya da soru da biter.
//!
//! Araçlar:
//! * `feride_gorev`        FerIDE ajanında yeni bir tur başlatır (`chat.send`), bir süre bekler, kısa rapor döner.
//! * `feride_gorev_durum`  Görevi bekler / sorgular / durdurur (`chat.report`, `chat.stop`).
//! * `feride_sor`          Araçsız tek soru; yerel modele doğrudan gider (`llm.ask`).
//!
//! FerIDE'nin izin modu ve onay kartları aynen geçerlidir: köprü hiçbir onayı veremez, onayları kullanıcı FerIDE'de verir.
//! İletim: satır başına bir JSON-RPC 2.0 iletisi (MCP stdio). Standart çıktıya MCP iletisinden başka hiçbir şey yazılmaz.

use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

use crate::paths::Paths;

/// Desteklenen protokol sürümleri (istemcinin istediği bunlardan biriyse aynısı kullanılır).
const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL: &str = "2025-06-18";
/// Bu sunucunun başlattığı oturumların kaynağı (FerIDE'nin sohbet listesinde görünür).
pub const ORIGIN: &str = "claude-code";
/// Varsayılan bekleme: çoğu istemcinin 60 sn'lik çağrı sınırının altında.
const DEFAULT_WAIT_SECS: u64 = 50;
const MAX_WAIT_SECS: u64 = 1800;
/// Uzun beklemede istemciye "hâlâ çalışıyor" bildirimi aralığı (ilerleme bildirimi istendiyse).
const HEARTBEAT: Duration = Duration::from_secs(20);

const NOT_RUNNING: &str = "FerIDE açık değil. FerIDE'yi açın (masaüstü uygulaması ya da `feride serve`) ve tekrar deneyin. \
(Bu MCP sunucusu kendi başına model çalıştırmaz; açık FerIDE'ye bağlanır.)";
const LOST: &str = "FerIDE bağlantısı koptu (FerIDE kapandı ya da yeniden başladı).";

const INSTRUCTIONS: &str = "FerIDE, kullanıcının bilgisayarında yerel bir dil modeliyle çalışan yapay zekâ geliştirme \
ortamıdır. Kullanım hakkından tasarruf etmek için ağır işleri FerIDE'ye verin:
- Dosya okuyup özetleme, çeviri, kısa soru: feride_sor. Dosyaları kendiniz okumak yerine yollarını `dosyalar` ile verin.
- Çok adımlı işler (kod yazma ve düzenleme, komut çalıştırma, araştırma): feride_gorev. Size yalnızca kısa bir rapor döner \
(son yanıt ve değişen dosyaların listesi). Uzun işlerde feride_gorev_durum ile `bekle_sn` (ör. 300–900) vererek bekleyin; \
sık sık sormayın.
- Yerel model sizden zayıftır: görevi küçük, açık, kendi başına anlaşılır ve doğrulanabilir parçalar halinde verin (FerIDE \
bu konuşmayı görmez), proje klasörünü `klasor` ile belirtin ve sonucu (ör. testleri) denetleyin.
- FerIDE'nin izin modu geçerlidir: onay gereken işlemleri kullanıcı FerIDE penceresinde onaylar. Raporda \"ONAY BEKLENİYOR\" \
görürseniz kullanıcıya söyleyin.
- FerIDE bir klasörde çalışırken aynı dosyaları kendiniz düzenlemeyin.";

/// Görev metninin sonuna eklenen not: yerel ajan kısa bir rapor yazsın.
const TASK_FOOTER: &str = "[Bu görev Claude Code'dan (MCP) geldi. Bitirince kısa bir rapor yaz: ne yaptın, hangi dosyaları \
değiştirdin, nasıl doğruladın (ör. testler), açık kalan sorunlar. Dosya içeriği ya da uzun kod yapıştırma.]";

/// Köprünün ayarları.
#[derive(Clone, Debug)]
pub struct Config {
    /// `run/instance.json` aranacak veri klasörleri (sırayla).
    pub data_dirs: Vec<PathBuf>,
    /// Göreli yolların çözüleceği klasör (istemcinin başlattığı çalışma klasörü).
    pub cwd: PathBuf,
}

impl Config {
    /// FerIDE'nin veri klasörü; `FERIDE_HOME` verilmemişse kurulu FerIDE'nin ve varsayılan klasörün verisi de denenir
    /// (ör. köprü kurulu kopyadan değil de başka bir yerden başlatıldıysa).
    pub fn detect(paths: &Paths) -> Self {
        let mut dirs = vec![paths.data.clone()];
        if std::env::var_os("FERIDE_HOME").is_none() {
            if let Some(i) = crate::install::find_existing() {
                dirs.push(i.data_dir);
            }
            dirs.push(crate::install::default_data_dir());
        }
        let mut uniq: Vec<PathBuf> = vec![];
        for d in dirs {
            if !uniq.iter().any(|u| crate::install::same_path(u, &d)) {
                uniq.push(d);
            }
        }
        Self { data_dirs: uniq, cwd: std::env::current_dir().unwrap_or_default() }
    }
}

/// Standart girdi/çıktı üzerinden sunar (istemci girdiyi kapatınca biter).
pub async fn serve_stdio(cfg: Config) -> anyhow::Result<()> {
    serve(tokio::io::BufReader::new(tokio::io::stdin()), tokio::io::stdout(), cfg).await
}

/// Verilen akışlar üzerinden sunar. Girdi bitince döner (süren FerIDE görevleri FerIDE'de sürer).
pub async fn serve<R, W>(mut reader: R, mut writer: W, cfg: Config) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer_task = tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            let mut b = line.into_bytes();
            b.push(b'\n');
            if writer.write_all(&b).await.is_err() || writer.flush().await.is_err() {
                break;
            }
        }
    });
    let srv = Arc::new(Server { cfg, out: tx, inflight: Mutex::new(HashMap::new()) });
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim();
        if !line.is_empty() {
            srv.on_message(line);
        }
    }
    tracing::info!("MCP: istemci girdiyi kapattı");
    drop(srv);
    let _ = tokio::time::timeout(Duration::from_secs(1), writer_task).await;
    Ok(())
}

struct Server {
    cfg: Config,
    out: mpsc::UnboundedSender<String>,
    /// Süren araç çağrıları (JSON-RPC kimliğinin metni → iptal).
    inflight: Mutex<HashMap<String, CancellationToken>>,
}

/// Araç sonucu.
struct ToolOutput {
    text: String,
    is_error: bool,
}

impl ToolOutput {
    fn ok(t: impl Into<String>) -> Self {
        Self { text: t.into(), is_error: false }
    }
    fn err(t: impl Into<String>) -> Self {
        Self { text: t.into(), is_error: true }
    }
    fn to_result(&self) -> Value {
        json!({"content": [{"type": "text", "text": self.text}], "isError": self.is_error})
    }
}

impl Server {
    fn send(&self, v: Value) {
        let _ = self.out.send(v.to_string());
    }

    fn respond(&self, id: Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn error(&self, id: Value, code: i64, message: &str) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
    }

    fn on_message(self: &Arc<Self>, text: &str) {
        match serde_json::from_str::<Value>(text) {
            // Toplu istek (2025-03-26 sürümü) de kabul edilir.
            Ok(Value::Array(items)) => items.into_iter().for_each(|v| self.on_value(v)),
            Ok(v) => self.on_value(v),
            Err(_) => self.error(Value::Null, -32700, "Geçersiz JSON"),
        }
    }

    fn on_value(self: &Arc<Self>, v: Value) {
        let id = v.get("id").cloned().filter(|i| !i.is_null());
        let params = v.get("params").cloned().unwrap_or(json!({}));
        match (v["method"].as_str(), id) {
            (Some(m), Some(id)) => self.on_request(id, m, params),
            (Some(m), None) => self.on_notification(m, &params),
            // İstemciden gelen yanıt: bu sunucu istek göndermez.
            (None, _) => {}
        }
    }

    fn on_notification(&self, method: &str, params: &Value) {
        if method == "notifications/cancelled" {
            let key = params["requestId"].to_string();
            if let Some(t) = self.inflight.lock().unwrap().remove(&key) {
                tracing::info!("MCP: {key} numaralı çağrı istemci tarafından iptal edildi");
                t.cancel();
            }
        }
    }

    fn on_request(self: &Arc<Self>, id: Value, method: &str, params: Value) {
        match method {
            "initialize" => {
                let asked = params["protocolVersion"].as_str().unwrap_or("");
                let version = if PROTOCOL_VERSIONS.contains(&asked) { asked } else { DEFAULT_PROTOCOL };
                tracing::info!(
                    "MCP: istemci {} {} (protokol {version})",
                    params["clientInfo"]["name"].as_str().unwrap_or("?"),
                    params["clientInfo"]["version"].as_str().unwrap_or("")
                );
                self.respond(
                    id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": {"tools": {"listChanged": false}},
                        "serverInfo": {"name": "feride", "title": "FerIDE", "version": crate::VERSION},
                        "instructions": INSTRUCTIONS,
                    }),
                );
            }
            "ping" => self.respond(id, json!({})),
            "tools/list" => self.respond(id, json!({"tools": tool_list()})),
            "tools/call" => {
                let key = id.to_string();
                let cancel = CancellationToken::new();
                self.inflight.lock().unwrap().insert(key.clone(), cancel.clone());
                let me = Arc::clone(self);
                tokio::spawn(async move {
                    let res = me.call_tool(&params, &cancel).await;
                    me.inflight.lock().unwrap().remove(&key);
                    if cancel.is_cancelled() {
                        return; // iptal edilen isteğe yanıt verilmez
                    }
                    match res {
                        Ok(out) => me.respond(id, out.to_result()),
                        Err(msg) => me.error(id, -32602, &msg),
                    }
                });
            }
            other => self.error(id, -32601, &format!("Desteklenmeyen yöntem: {other}")),
        }
    }

    async fn call_tool(&self, params: &Value, cancel: &CancellationToken) -> Result<ToolOutput, String> {
        let name = params["name"].as_str().unwrap_or("");
        let args = params.get("arguments").filter(|a| a.is_object()).cloned().unwrap_or(json!({}));
        let token = params["_meta"]["progressToken"].clone();
        let progress = Progress::new(if token.is_null() { None } else { Some(token) }, self.out.clone());
        let started = Instant::now();
        let out = match name {
            "feride_gorev" => self.gorev(&args, progress, cancel).await,
            "feride_gorev_durum" => self.durum(&args, progress, cancel).await,
            "feride_sor" => self.sor(&args, progress, cancel).await,
            other => return Err(format!("Bilinmeyen araç: {other}")),
        };
        tracing::info!("MCP: {name} {:.1} sn{}", started.elapsed().as_secs_f64(), if out.is_error { " (hata)" } else { "" });
        Ok(out)
    }

    /// `feride_gorev`: yeni tur başlatır, `bekle_sn` kadar bekler, kısa rapor döner.
    async fn gorev(&self, args: &Value, mut progress: Progress, cancel: &CancellationToken) -> ToolOutput {
        let task = args["gorev"].as_str().unwrap_or("").trim();
        if task.is_empty() {
            return ToolOutput::err("`gorev` boş olamaz: FerIDE'nin yapacağı işi yazın.");
        }
        let session = opt_str(args, "oturum");
        let workspace = match opt_str(args, "klasor") {
            Some(k) => match resolve_dir(&self.cfg.cwd, k) {
                Ok(p) => Some(p),
                Err(e) => return ToolOutput::err(e),
            },
            None => None,
        };
        let wait = wait_secs(args);
        let mut link = match Link::connect(&self.cfg).await {
            Ok(l) => l,
            Err(e) => return ToolOutput::err(e),
        };
        let mut params = json!({"text": format!("{task}\n\n{TASK_FOOTER}"), "origin": ORIGIN});
        if let Some(s) = session {
            params["session"] = json!(s);
        }
        if let Some(w) = &workspace {
            params["workspace"] = json!(w);
        }
        let started = match tokio::time::timeout(Duration::from_secs(60), link.call("chat.send", params, &mut |_| {})).await {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => return ToolOutput::err(format!("FerIDE görevi başlatamadı: {e}")),
            Err(_) => return ToolOutput::err("FerIDE görevi başlatamadı: yanıt gelmedi."),
        };
        let Some(sid) = started["session"].as_str().map(String::from) else {
            return ToolOutput::err("FerIDE görevi başlatamadı: oturum kimliği dönmedi.");
        };
        progress.session = Some(sid.clone());
        progress.send(format!("FerIDE oturumu {sid} başladı"), true);
        let mut on_event = |ev: &Value| progress.on_event(ev);
        let res = tokio::select! {
            r = link.call("chat.report", json!({"session": sid, "wait_secs": wait}), &mut on_event) => r,
            _ = cancel.cancelled() => {
                // Çağrı iptal edildi (ör. kullanıcı Claude Code'da durdurdu): kimsenin izlemediği bir ajan dosyaları
                // değiştirmeye devam etmesin diye FerIDE'deki görev de durdurulur.
                drop(link);
                stop_quietly(&self.cfg, &sid).await;
                return ToolOutput::ok("");
            }
        };
        let mut out = report_output(res);
        if session.is_some() && workspace.is_some() && !out.is_error {
            out.text.push_str("\n(Not: `klasor` yalnızca yeni oturumda kullanılır; görev oturumun kendi klasöründe sürdü.)\n");
        }
        out
    }

    /// `feride_gorev_durum`: bekler, sorgular ya da durdurur; oturum verilmezse son görevleri listeler.
    async fn durum(&self, args: &Value, mut progress: Progress, cancel: &CancellationToken) -> ToolOutput {
        let mut link = match Link::connect(&self.cfg).await {
            Ok(l) => l,
            Err(e) => return ToolOutput::err(e),
        };
        let Some(sid) = opt_str(args, "oturum").map(String::from) else {
            return match link.call("chat.sessions", json!({}), &mut |_| {}).await {
                Ok(v) => ToolOutput::ok(recent_list(&v)),
                Err(e) => ToolOutput::err(format!("FerIDE oturumları listeleyemedi: {e}")),
            };
        };
        if args["durdur"].as_bool() == Some(true) {
            if let Err(e) = link.call("chat.stop", json!({"session": sid}), &mut |_| {}).await {
                return ToolOutput::err(format!("FerIDE görevi durduramadı: {e}"));
            }
            // Ajanın durması (süren araç bitene kadar) birkaç saniye sürebilir.
            return report_output(link.call("chat.report", json!({"session": sid, "wait_secs": 15}), &mut |_| {}).await);
        }
        progress.session = Some(sid.clone());
        let wait = wait_secs(args);
        let mut on_event = |ev: &Value| progress.on_event(ev);
        tokio::select! {
            r = link.call("chat.report", json!({"session": sid, "wait_secs": wait}), &mut on_event) => report_output(r),
            _ = cancel.cancelled() => ToolOutput::ok(""),
        }
    }

    /// `feride_sor`: araçsız tek soru.
    async fn sor(&self, args: &Value, mut progress: Progress, cancel: &CancellationToken) -> ToolOutput {
        let question = args["soru"].as_str().unwrap_or("").trim();
        if question.is_empty() {
            return ToolOutput::err("`soru` boş olamaz.");
        }
        let mut files = vec![];
        for f in args["dosyalar"].as_array().cloned().unwrap_or_default() {
            match f.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                Some(s) => files.push(absolute(&self.cfg.cwd, s)),
                None => return ToolOutput::err("`dosyalar` yalnızca dosya yollarından oluşmalı."),
            }
        }
        if files.len() > crate::ask::MAX_FILES {
            return ToolOutput::err(format!("En çok {} dosya verilebilir; daha fazlası için feride_gorev kullanın.", crate::ask::MAX_FILES));
        }
        let mut link = match Link::connect(&self.cfg).await {
            Ok(l) => l,
            Err(e) => return ToolOutput::err(e),
        };
        let mut params = json!({
            "prompt": question,
            "files": files,
            "max_tokens": args["en_fazla_token"].as_u64().unwrap_or(crate::ask::DEFAULT_MAX_TOKENS as u64)
                .clamp(16, crate::ask::MAX_TOKENS_LIMIT as u64),
            "thinking": args["dusunme"].as_bool().unwrap_or(false),
        });
        if let Some(s) = opt_str(args, "sistem") {
            params["system"] = json!(s);
        }
        let mut on_event = |ev: &Value| progress.on_event(ev);
        tokio::select! {
            r = link.call("llm.ask", params, &mut on_event) => match r {
                Ok(v) => {
                    let mut text = v["text"].as_str().unwrap_or("").trim().to_string();
                    if v["truncated"].as_bool() == Some(true) {
                        text.push_str("\n\n(Yanıt en_fazla_token sınırında kesildi.)");
                    }
                    ToolOutput::ok(text)
                }
                Err(e) => ToolOutput::err(format!("FerIDE yanıt veremedi: {e}")),
            },
            // Bağlantı kapanınca FerIDE modele giden isteği de keser.
            _ = cancel.cancelled() => ToolOutput::ok(""),
        }
    }
}

/// `chat.report` yanıtından istemciye giden metin.
fn report_output(res: Result<Value, String>) -> ToolOutput {
    match res {
        Ok(v) => {
            let text = v["text"].as_str().unwrap_or("").to_string();
            if text.is_empty() {
                return ToolOutput::err("FerIDE boş rapor döndürdü.");
            }
            let mut out = ToolOutput::ok(text);
            if v["ended"] == "approval" {
                out.text.insert_str(0, "Görev kullanıcının onayını bekliyor; kullanıcıya FerIDE'de onaylamasını söyleyin.\n\n");
            }
            out
        }
        Err(e) => ToolOutput::err(format!("FerIDE raporu alınamadı: {e}")),
    }
}

/// Bu sunucunun başlattığı son oturumlar.
fn recent_list(v: &Value) -> String {
    let running: Vec<&str> = v["running"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
    let mut lines = vec![];
    for s in v["sessions"].as_array().cloned().unwrap_or_default() {
        if s["origin"] != ORIGIN {
            continue;
        }
        let id = s["id"].as_str().unwrap_or("");
        lines.push(format!(
            "- {id} — {} — {} — {}",
            crate::util::truncate_end(s["title"].as_str().unwrap_or(""), 70),
            if running.contains(&id) { "sürüyor" } else { "bitti" },
            s["updated_at"].as_str().unwrap_or("")
        ));
        if lines.len() >= 10 {
            break;
        }
    }
    if lines.is_empty() {
        "Claude Code'un başlattığı FerIDE görevi yok.".into()
    } else {
        format!("Claude Code'un başlattığı son FerIDE görevleri (en yeni önce):\n{}", lines.join("\n"))
    }
}

/// Görevi durdurur (yeni bağlantıyla; hata yok sayılır).
async fn stop_quietly(cfg: &Config, sid: &str) {
    let fut = async {
        if let Ok(mut l) = Link::connect(cfg).await {
            let _ = l.call("chat.stop", json!({"session": sid}), &mut |_| {}).await;
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(10), fut).await;
}

fn opt_str<'a>(args: &'a Value, k: &str) -> Option<&'a str> {
    args.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty())
}

fn wait_secs(args: &Value) -> u64 {
    args["bekle_sn"].as_u64().unwrap_or(DEFAULT_WAIT_SECS).min(MAX_WAIT_SECS)
}

fn absolute(cwd: &Path, raw: &str) -> PathBuf {
    let p = crate::paths::expand_tilde(raw, &crate::paths::home_dir());
    if p.is_absolute() {
        p
    } else {
        cwd.join(p)
    }
}

fn resolve_dir(cwd: &Path, raw: &str) -> Result<PathBuf, String> {
    let p = absolute(cwd, raw);
    match dunce::canonicalize(&p) {
        Ok(c) if c.is_dir() => Ok(c),
        _ => Err(format!("Klasör bulunamadı: {}", p.display())),
    }
}

// ------------------------------------------------------------------ FerIDE bağlantısı

/// Açık FerIDE'nin yerel sunucusuna tek bir WebSocket bağlantısı.
struct Link {
    ws: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    next: u64,
}

impl Link {
    async fn connect(cfg: &Config) -> Result<Link, String> {
        let mut found = false;
        for dir in &cfg.data_dirs {
            let Ok(b) = std::fs::read(dir.join("run").join("instance.json")) else { continue };
            let Ok(v) = serde_json::from_slice::<Value>(&b) else { continue };
            let (Some(port), Some(token)) = (v["port"].as_u64(), v["token"].as_str()) else { continue };
            found = true;
            // Yalnızca ajan olayları istenir (tarayıcı görüntüleri gibi büyük olaylar gelmesin).
            let url = format!("ws://127.0.0.1:{port}/ws?token={token}&events=agent");
            match tokio::time::timeout(Duration::from_secs(5), tokio_tungstenite::connect_async(url)).await {
                Ok(Ok((ws, _))) => return Ok(Link { ws, next: 1 }),
                Ok(Err(e)) => tracing::info!("MCP: {} içindeki FerIDE'ye bağlanılamadı: {e}", dir.display()),
                Err(_) => tracing::info!("MCP: {} içindeki FerIDE'ye bağlanılamadı (zaman aşımı)", dir.display()),
            }
        }
        Err(if found {
            "FerIDE'ye bağlanılamadı: FerIDE kapanmış ya da çökmüş olabilir. FerIDE'yi açıp tekrar deneyin.".into()
        } else {
            NOT_RUNNING.into()
        })
    }

    /// RPC çağrısı; yanıt gelene kadar gelen olaylar `on_event`'e verilir (ve `HEARTBEAT`'te bir `{"event":"_tick"}`).
    async fn call(&mut self, method: &str, params: Value, on_event: &mut (dyn FnMut(&Value) + Send)) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        let msg = json!({"id": id, "method": method, "params": params}).to_string();
        self.ws.send(Message::Text(msg.into())).await.map_err(|_| LOST.to_string())?;
        let mut tick = tokio::time::interval(HEARTBEAT);
        tick.tick().await;
        loop {
            tokio::select! {
                _ = tick.tick() => on_event(&json!({"event": "_tick"})),
                m = self.ws.next() => {
                    let text = match m {
                        Some(Ok(Message::Text(t))) => t.as_str().to_string(),
                        Some(Ok(Message::Binary(b))) => String::from_utf8_lossy(&b).into_owned(),
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return Err(LOST.into()),
                        Some(Ok(_)) => continue,
                    };
                    let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                    if v.get("event").is_some() {
                        on_event(&v);
                        continue;
                    }
                    if v["id"].as_u64() == Some(id) {
                        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
                            return Err(e.as_str().map(String::from).unwrap_or_else(|| e.to_string()));
                        }
                        return Ok(v.get("result").cloned().unwrap_or(Value::Null));
                    }
                }
            }
        }
    }
}

/// Veri klasörünü kullanan açık FerIDE'ye tek bir istek gönderir (ikinci kez açılan FerIDE'nin `app.show` isteği).
pub async fn call_running(data_dir: &Path, method: &str) -> Result<Value, String> {
    let cfg = Config { data_dirs: vec![data_dir.to_path_buf()], cwd: PathBuf::new() };
    let mut link = Link::connect(&cfg).await?;
    tokio::time::timeout(Duration::from_secs(5), link.call(method, json!({}), &mut |_| {})).await.map_err(|_| LOST.to_string())?
}

// ------------------------------------------------------------------ ilerleme bildirimleri

/// İstemci ilerleme bildirimi istediyse (`_meta.progressToken`) FerIDE'deki adımları kısa iletilerle bildirir.
struct Progress {
    token: Option<Value>,
    out: mpsc::UnboundedSender<String>,
    n: u64,
    last: Option<Instant>,
    started: Instant,
    session: Option<String>,
}

impl Progress {
    fn new(token: Option<Value>, out: mpsc::UnboundedSender<String>) -> Self {
        Self { token, out, n: 0, last: None, started: Instant::now(), session: None }
    }

    fn send(&mut self, message: String, force: bool) {
        let Some(tok) = &self.token else { return };
        if !force && self.last.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.n += 1;
        self.last = Some(Instant::now());
        let msg = json!({"jsonrpc": "2.0", "method": "notifications/progress",
            "params": {"progressToken": tok, "progress": self.n, "message": crate::util::truncate_end(&message, 200)}});
        let _ = self.out.send(msg.to_string());
    }

    fn on_event(&mut self, ev: &Value) {
        if ev["event"] == "_tick" {
            let s = self.started.elapsed().as_secs();
            self.send(format!("FerIDE çalışıyor… ({})", crate::llm::fmt_secs(s)), true);
            return;
        }
        if ev["event"] != "agent" {
            return;
        }
        let d = &ev["data"];
        if self.session.is_none() || d["session"].as_str() != self.session.as_deref() {
            return;
        }
        match d["kind"].as_str() {
            // Araç adımları tek tek bildirilir; durum metinleri (sık gelir) seyreltilir.
            Some("tool_start") => self.send(format!("FerIDE: {}", d["summary"].as_str().unwrap_or("")), true),
            Some("status") => self.send(format!("FerIDE: {}", d["text"].as_str().unwrap_or("")), false),
            Some("approval") => self.send(format!("FerIDE onay bekliyor: {}", d["summary"].as_str().unwrap_or("")), true),
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ araç tanımları

fn tool_list() -> Value {
    json!([
        {
            "name": "feride_gorev",
            "title": "FerIDE'ye görev ver",
            "description": "Bir işi FerIDE'nin yerel modeline (FerIDE ajanına) yaptırır: dosya okuma, kod yazma ve düzenleme, \
komut çalıştırma, araştırma, çeviri, özet gibi ağır işler. FerIDE'de yeni bir sohbet açar (`oturum` verilirse o sohbette yeni \
bir tur başlatır). `bekle_sn` kadar bekler: görev bu sürede biterse kısa rapor döner (son yanıt en fazla ~300 kelime ve \
değişen dosyaların listesi; dosya içeriği dönmez). Bitmezse oturum kimliği döner; sonra feride_gorev_durum ile bekleyin. \
FerIDE'nin izin modu geçerlidir: onay gereken işlemleri kullanıcı FerIDE penceresinden onaylar. Görevi kendi başına \
anlaşılır yazın (FerIDE bu konuşmayı görmez): hedef, ilgili dosyalar, kabul ölçütü.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "gorev": {"type": "string", "description": "Yapılacak iş: hedef, ilgili dosyalar ve kabul ölçütüyle, kendi başına anlaşılır biçimde."},
                    "klasor": {"type": "string", "description": "Çalışma klasörü (mutlak yol önerilir; göreli yol bu MCP sunucusunun çalışma klasörüne göre çözülür). Verilmezse FerIDE'de seçili çalışma alanı kullanılır. Yalnızca yeni oturumda geçerlidir."},
                    "oturum": {"type": "string", "description": "Var olan bir FerIDE oturumunda sürdürmek için oturum kimliği (ör. önceki göreve düzeltme isteği). Verilmezse yeni oturum açılır."},
                    "bekle_sn": {"type": "integer", "minimum": 0, "maximum": MAX_WAIT_SECS, "description": "En çok kaç saniye beklensin (varsayılan 50). Görev bu sürede bitmezse oturum kimliği döner."}
                },
                "required": ["gorev"]
            },
            "annotations": {"title": "FerIDE'ye görev ver", "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": true}
        },
        {
            "name": "feride_gorev_durum",
            "title": "FerIDE görevinin durumu",
            "description": "feride_gorev ile başlatılan görevin durumunu bildirir; görev sürüyorsa `bekle_sn` kadar bitmesini \
bekler. Bitince kısa rapor döner: son yanıt (en fazla ~300 kelime) ve değişen dosyaların listesi; tam dosya içeriği asla \
dönmez. Sürüyorsa geçen süre, son adımlar, yapılacaklar ve onay bekleyen işlemler bildirilir. `durdur: true` görevi \
durdurur. `oturum` verilmezse Claude Code'un başlattığı son görevler listelenir.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "oturum": {"type": "string", "description": "feride_gorev'in döndürdüğü oturum kimliği."},
                    "bekle_sn": {"type": "integer", "minimum": 0, "maximum": MAX_WAIT_SECS, "description": "Görev sürüyorsa en çok kaç saniye beklensin (varsayılan 50; 0: hemen durum ver). Claude Code uzun çağrıları arka plana alabildiğinden uzun görevlerde 300–900 vermek, sık sormaktan daha az kullanım harcar."},
                    "durdur": {"type": "boolean", "description": "true: görevi durdurur ve son durumu bildirir."}
                }
            },
            "annotations": {"title": "FerIDE görevinin durumu", "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        },
        {
            "name": "feride_sor",
            "title": "FerIDE'ye sor",
            "description": "Araçsız, hızlı tek soru: çeviri, özet, kısa açıklama, metin dönüştürme. Doğrudan FerIDE'nin yerel \
modeline gider (ajan yok, araç yok, dosya değişmez). Dosyaları kendiniz okumanız gerekmez: yollarını `dosyalar` ile verin, \
FerIDE okuyup modele kendisi verir (anahtar, parola ve .env gibi dosyalar okunmaz). FerIDE'de bir görev çalışırken soru \
sıraya girer ve görevi biraz yavaşlatabilir.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "soru": {"type": "string", "description": "Soru ya da talimat (ör. \"Şu metni İngilizceye çevir: …\", \"Bu dosyaları 5 maddede özetle\")."},
                    "dosyalar": {"type": "array", "items": {"type": "string"}, "maxItems": crate::ask::MAX_FILES, "description": "FerIDE'nin okuyup soruya ekleyeceği metin dosyaları (mutlak yol önerilir)."},
                    "sistem": {"type": "string", "description": "İsteğe bağlı sistem talimatı (üslup, biçim, dil)."},
                    "en_fazla_token": {"type": "integer", "minimum": 16, "maximum": crate::ask::MAX_TOKENS_LIMIT, "description": "Yanıtın en fazla token sayısı (varsayılan 1024)."},
                    "dusunme": {"type": "boolean", "description": "Modelin düşünme modunu açar (daha yavaş; zor sorular için). Varsayılan kapalı."}
                },
                "required": ["soru"]
            },
            "annotations": {"title": "FerIDE'ye sor", "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// Sunucuyu bellek içi akışlarla başlatır; (istemcinin yazdığı uç, istemcinin okuduğu satırlar).
    fn start(cfg: Config) -> (tokio::io::DuplexStream, tokio::io::Lines<BufReader<tokio::io::DuplexStream>>) {
        let (client_w, server_r) = tokio::io::duplex(1 << 16);
        let (server_w, client_r) = tokio::io::duplex(1 << 20);
        tokio::spawn(serve(BufReader::new(server_r), server_w, cfg));
        (client_w, BufReader::new(client_r).lines())
    }

    async fn send(w: &mut tokio::io::DuplexStream, v: Value) {
        w.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    }

    /// `id`'li yanıta kadar okur; arada gelen bildirimleri de döndürür.
    async fn response(r: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>, id: i64) -> (Value, Vec<Value>) {
        let mut notes = vec![];
        loop {
            let line = tokio::time::timeout(Duration::from_secs(20), r.next_line()).await.expect("yanıt gelmedi").unwrap().unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == json!(id) {
                return (v, notes);
            }
            notes.push(v);
        }
    }

    fn cfg_in(dir: &Path) -> Config {
        Config { data_dirs: vec![dir.to_path_buf()], cwd: dir.to_path_buf() }
    }

    #[tokio::test]
    async fn protocol_basics() {
        let dir = tempfile::tempdir().unwrap();
        let (mut w, mut r) = start(cfg_in(dir.path()));
        send(&mut w, json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "deneme", "version": "1"}}})).await;
        let (v, _) = response(&mut r, 1).await;
        assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(v["result"]["serverInfo"]["name"], "feride");
        assert!(v["result"]["capabilities"]["tools"].is_object());
        assert!(v["result"]["instructions"].as_str().unwrap().contains("feride_gorev"));
        send(&mut w, json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;

        // Bilinmeyen protokol sürümü: sunucu kendi sürümünü önerir.
        send(&mut w, json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": "1999-01-01"}})).await;
        assert_eq!(response(&mut r, 2).await.0["result"]["protocolVersion"], DEFAULT_PROTOCOL);

        send(&mut w, json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"})).await;
        let (v, _) = response(&mut r, 3).await;
        let names: Vec<&str> = v["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["feride_gorev", "feride_gorev_durum", "feride_sor"]);
        for t in v["result"]["tools"].as_array().unwrap() {
            assert_eq!(t["inputSchema"]["type"], "object");
            assert!(t["description"].as_str().unwrap().len() > 80);
        }

        send(&mut w, json!({"jsonrpc": "2.0", "id": 4, "method": "ping"})).await;
        assert_eq!(response(&mut r, 4).await.0["result"], json!({}));
        send(&mut w, json!({"jsonrpc": "2.0", "id": 5, "method": "resources/list"})).await;
        assert_eq!(response(&mut r, 5).await.0["error"]["code"], -32601);
        send(&mut w, json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "yok", "arguments": {}}})).await;
        assert_eq!(response(&mut r, 6).await.0["error"]["code"], -32602);
        w.write_all(b"{bozuk json\n").await.unwrap();
        let line = r.next_line().await.unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["error"]["code"], -32700);
        // Toplu istek.
        send(&mut w, json!([{"jsonrpc": "2.0", "id": 7, "method": "ping"}])).await;
        assert_eq!(response(&mut r, 7).await.0["result"], json!({}));
    }

    #[tokio::test]
    async fn clear_error_when_feride_is_closed() {
        let dir = tempfile::tempdir().unwrap();
        let (mut w, mut r) = start(cfg_in(dir.path()));
        for (id, name, args) in [
            (1, "feride_sor", json!({"soru": "merhaba"})),
            (2, "feride_gorev", json!({"gorev": "bir şey yap"})),
            (3, "feride_gorev_durum", json!({"oturum": "x"})),
        ] {
            send(&mut w, json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})).await;
            let (v, _) = response(&mut r, id).await;
            assert_eq!(v["result"]["isError"], true, "{v}");
            assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("FerIDE açık değil"), "{v}");
        }
        // Eski (çökmüş FerIDE'den kalan) instance.json: bağlanılamıyor.
        std::fs::create_dir_all(dir.path().join("run")).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        std::fs::write(dir.path().join("run").join("instance.json"), json!({"port": port, "token": "t"}).to_string()).unwrap();
        send(&mut w, json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "feride_sor", "arguments": {"soru": "x"}}})).await;
        let (v, _) = response(&mut r, 4).await;
        assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("bağlanılamadı"), "{v}");
        // Geçersiz bağımsız değişken: araç hatası (model düzeltebilsin).
        send(&mut w, json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "feride_gorev", "arguments": {"gorev": " "}}})).await;
        assert!(response(&mut r, 5).await.0["result"]["content"][0]["text"].as_str().unwrap().contains("boş olamaz"));
    }

    /// Sahte FerIDE: jetonu denetler, istekleri kaydeder, `chat.report` istenirse hiç yanıtlamaz (iptal denemesi).
    struct Fake {
        port: u16,
        seen: Arc<Mutex<Vec<Value>>>,
    }

    async fn fake_feride(token: &'static str, hang_report: bool) -> Fake {
        use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
        let seen2 = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else { break };
                let seen = seen2.clone();
                tokio::spawn(async move {
                    let check = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
                        let query = req.uri().query().unwrap_or("");
                        if query.split('&').any(|kv| kv == format!("token={token}")) && query.contains("events=agent") {
                            Ok(resp)
                        } else {
                            let mut e = ErrorResponse::new(Some("jeton".into()));
                            *e.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::UNAUTHORIZED;
                            Err(e)
                        }
                    };
                    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, check).await else { return };
                    while let Some(Ok(Message::Text(t))) = ws.next().await {
                        let req: Value = serde_json::from_str(t.as_str()).unwrap();
                        seen.lock().unwrap().push(req.clone());
                        let id = req["id"].clone();
                        let p = &req["params"];
                        let result = match req["method"].as_str().unwrap() {
                            "chat.send" => json!({"session": "20261205-120000-abcdef", "turn": 1}),
                            "chat.report" => {
                                if hang_report {
                                    continue;
                                }
                                let ev = json!({"event": "agent", "data": {"session": "20261205-120000-abcdef", "kind": "tool_start", "summary": "$ cargo test"}});
                                let _ = ws.send(Message::Text(ev.to_string().into())).await;
                                json!({"text": format!("RAPOR {}", p["wait_secs"]), "ended": "done"})
                            }
                            "chat.stop" => json!(true),
                            "chat.sessions" => json!({"running": ["s2"], "sessions": [
                                {"id": "s1", "title": "Elle açılan", "updated_at": "dün"},
                                {"id": "s2", "title": "Testleri düzelt", "origin": "claude-code", "updated_at": "şimdi"}]}),
                            "llm.ask" => json!({"text": format!("CEVAP {}", p["files"].as_array().map(|a| a.len()).unwrap_or(0)), "truncated": true}),
                            _ => json!(null),
                        };
                        let _ = ws.send(Message::Text(json!({"id": id, "result": result}).to_string().into())).await;
                    }
                });
            }
        });
        Fake { port, seen }
    }

    fn write_instance(dir: &Path, port: u16, token: &str) {
        std::fs::create_dir_all(dir.join("run")).unwrap();
        std::fs::write(dir.join("run").join("instance.json"), json!({"port": port, "token": token, "pid": 1}).to_string()).unwrap();
    }

    fn text_of(v: &Value) -> String {
        v["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
    }

    #[tokio::test]
    async fn bridge_talks_to_feride() {
        let dir = tempfile::tempdir().unwrap();
        let fake = fake_feride("gizli-jeton", false).await;
        write_instance(dir.path(), fake.port, "gizli-jeton");
        std::fs::create_dir_all(dir.path().join("proje")).unwrap();
        let (mut w, mut r) = start(cfg_in(dir.path()));

        // Görev: göreli klasör istemcinin klasörüne göre çözülür, görev metnine rapor notu eklenir.
        send(&mut w, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "feride_gorev", "arguments": {"gorev": "Testleri düzelt", "klasor": "proje", "bekle_sn": 5000},
            "_meta": {"progressToken": "p1"}}})).await;
        let (v, notes) = response(&mut r, 1).await;
        assert_eq!(v["result"]["isError"], false, "{v}");
        assert_eq!(text_of(&v), format!("RAPOR {MAX_WAIT_SECS}"));
        assert!(notes.iter().any(|n| n["method"] == "notifications/progress" && n["params"]["message"] == "FerIDE: $ cargo test"), "{notes:?}");
        {
            let seen = fake.seen.lock().unwrap();
            let send_req = seen.iter().find(|q| q["method"] == "chat.send").unwrap();
            assert!(send_req["params"]["text"].as_str().unwrap().starts_with("Testleri düzelt\n\n[Bu görev Claude Code'dan"));
            assert_eq!(send_req["params"]["origin"], ORIGIN);
            let ws = PathBuf::from(send_req["params"]["workspace"].as_str().unwrap());
            assert!(ws.is_absolute() && ws.ends_with("proje"), "{ws:?}");
            assert!(send_req["params"].get("session").is_none());
        }

        // Var olmayan klasör: FerIDE'ye gitmeden hata.
        send(&mut w, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "feride_gorev", "arguments": {"gorev": "x", "klasor": "yok-boyle-klasor"}}})).await;
        assert!(text_of(&response(&mut r, 2).await.0).contains("Klasör bulunamadı"));

        // Durum: varsayılan bekleme; oturum yoksa Claude Code'un başlattıkları listelenir.
        send(&mut w, json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "feride_gorev_durum", "arguments": {"oturum": "20261205-120000-abcdef"}}})).await;
        assert_eq!(text_of(&response(&mut r, 3).await.0), format!("RAPOR {DEFAULT_WAIT_SECS}"));
        send(&mut w, json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "feride_gorev_durum", "arguments": {}}})).await;
        let list = text_of(&response(&mut r, 4).await.0);
        assert!(list.contains("- s2 — Testleri düzelt — sürüyor"), "{list}");
        assert!(!list.contains("s1"), "{list}");
        send(&mut w, json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {
            "name": "feride_gorev_durum", "arguments": {"oturum": "s2", "durdur": true}}})).await;
        assert_eq!(text_of(&response(&mut r, 5).await.0), "RAPOR 15");
        assert!(fake.seen.lock().unwrap().iter().any(|q| q["method"] == "chat.stop" && q["params"]["session"] == "s2"));

        // Soru: göreli dosya yolları mutlak gönderilir.
        send(&mut w, json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {
            "name": "feride_sor", "arguments": {"soru": "özetle", "dosyalar": ["a.txt", "proje/b.txt"], "en_fazla_token": 999999}}})).await;
        let answer = text_of(&response(&mut r, 6).await.0);
        assert!(answer.starts_with("CEVAP 2") && answer.contains("sınırında kesildi"), "{answer}");
        let seen = fake.seen.lock().unwrap();
        let ask = seen.iter().find(|q| q["method"] == "llm.ask").unwrap();
        assert_eq!(ask["params"]["max_tokens"], crate::ask::MAX_TOKENS_LIMIT);
        assert!(ask["params"]["files"].as_array().unwrap().iter().all(|f| Path::new(f.as_str().unwrap()).is_absolute()));
    }

    #[tokio::test]
    async fn wrong_token_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let fake = fake_feride("dogru", false).await;
        write_instance(dir.path(), fake.port, "yanlis");
        let (mut w, mut r) = start(cfg_in(dir.path()));
        send(&mut w, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "feride_sor", "arguments": {"soru": "x"}}})).await;
        let (v, _) = response(&mut r, 1).await;
        assert_eq!(v["result"]["isError"], true);
        assert!(fake.seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn cancelled_task_is_stopped_in_feride() {
        let dir = tempfile::tempdir().unwrap();
        let fake = fake_feride("j", true).await;
        write_instance(dir.path(), fake.port, "j");
        let (mut w, mut r) = start(cfg_in(dir.path()));
        send(&mut w, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "feride_gorev", "arguments": {"gorev": "uzun iş"}}})).await;
        // Görev başlayıp rapor beklenmeye başlayınca iptal et.
        for _ in 0..100 {
            if fake.seen.lock().unwrap().iter().any(|q| q["method"] == "chat.report") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        send(&mut w, json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 1, "reason": "kullanıcı"}})).await;
        for _ in 0..100 {
            if fake.seen.lock().unwrap().iter().any(|q| q["method"] == "chat.stop") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let stop = fake.seen.lock().unwrap().iter().find(|q| q["method"] == "chat.stop").cloned();
        assert_eq!(stop.expect("görev durdurulmadı")["params"]["session"], "20261205-120000-abcdef");
        // İptal edilen isteğe yanıt verilmez: sıradaki yanıt sonraki isteğin.
        send(&mut w, json!({"jsonrpc": "2.0", "id": 2, "method": "ping"})).await;
        let line = tokio::time::timeout(Duration::from_secs(5), r.next_line()).await.unwrap().unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["id"], 2);
    }
}
