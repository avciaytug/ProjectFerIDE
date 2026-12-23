//! MCP (Model Context Protocol) stdio istemcisi.
//!
//! Yapılandırma v5.3.8 ile aynı biçimdedir (`~/.feride/mcp_config.json`, `mcpServers`).
//! Windows'ta `npx`/`uvx` gibi `.cmd` komutları doğru çalıştırılır (bkz. `proc::command`).
//! Sunucu süreçleri İş Nesnesi'ne bağlıdır; FerIDE kapanınca kapanır.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use crate::events::EventBus;
use crate::paths::Paths;
use crate::proc::KillHandle;

pub const PROTOCOL_VERSION: &str = "2025-06-18";

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ServerConfig {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub description: String,
    pub disabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct McpConfig {
    #[serde(rename = "mcpServers", default)]
    pub servers: BTreeMap<String, ServerConfig>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct McpTool {
    pub server: String,
    pub name: String,
    /// Ajana gösterilen ad: mcp__sunucu__araç
    pub full_name: String,
    pub description: String,
    pub input_schema: Value,
    pub read_only: bool,
}

impl McpTool {
    fn required(&self) -> Vec<&str> {
        self.input_schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
    }

    /// Kısa imza: `search_repositories(query*, page, perPage)`.
    fn signature(&self) -> String {
        let req = self.required();
        let rest = self.input_schema["properties"].as_object().into_iter().flat_map(|p| p.keys()).filter(|k| !req.contains(&k.as_str()));
        let params: Vec<String> = req.iter().map(|r| format!("{r}*")).chain(rest.cloned()).collect();
        format!("{}({})", self.name, params.join(", "))
    }

    fn describe(&self) -> String {
        let schema = crate::util::truncate_end(&self.input_schema.to_string(), 6000);
        format!("{}/{}: {}\nParametreleri (JSON şeması): {schema}", self.server, self.name, self.description)
    }
}

/// Araçların tanımları toplamda bundan kısaysa modele tek tek verilir.
const DIRECT_LIMIT: usize = 6000;
/// Tek araçlı sunumda listenin hedef uzunluğu: sığıyorsa açıklamalar da yazılır.
const LIST_LIMIT: usize = 5000;

/// Modele verilecek araç tanımları. Çok sayıda MCP aracı her sohbetin başında on binlerce karakter tutar ve yerel model
/// hepsini okur; o zaman tek bir `mcp` aracı tanımlanır: açıklamasında araçların kısa imzaları durur, ayrıntı istenince
/// verilir (bkz. `McpManager::resolve`).
pub fn specs(tools: &[McpTool]) -> Vec<Value> {
    let spec = |name: &str, desc: String, params: &Value| json!({"type": "function", "function": {"name": name, "description": desc, "parameters": params}});
    let direct: Vec<Value> =
        tools.iter().map(|t| spec(&t.full_name, format!("[MCP: {}] {}", t.server, t.description), &t.input_schema)).collect();
    if direct.iter().map(|d| d.to_string().len()).sum::<usize>() < DIRECT_LIMIT {
        return direct;
    }
    let list = |level: u8| {
        let mut out = String::new();
        let mut server = "";
        for t in tools {
            if t.server != server {
                server = &t.server;
                out.push_str(&format!("\n## {server}\n"));
            }
            let line = match level {
                0 => {
                    let first = t.description.lines().next().unwrap_or("").split(". ").next().unwrap_or("");
                    format!("{}: {}", t.signature(), crate::util::truncate_end(first, 100))
                }
                1 => t.signature(),
                _ => t.name.clone(),
            };
            out.push_str(&format!("- {line}\n"));
        }
        out
    };
    let text = (0..2).map(list).find(|l| l.len() <= LIST_LIMIT).unwrap_or_else(|| list(2));
    let desc = format!(
        "Bağlı MCP sunucularının araçlarını çalıştırır. Dosya, komut ve web işlerinde önce kendi araçlarını kullan; bunlar ek \
         yetenekler içindir. Bir aracın parametrelerinden emin değilsen yalnızca `tool` ver: açıklaması döner. Araçlar \
         (* zorunlu parametre):\n{text}"
    );
    let params = json!({"type": "object", "properties": {
        "tool": {"type": "string", "description": "sunucu/araç, ör. github/search_repositories"},
        "arguments": {"type": "object", "description": "Aracın parametreleri"}
    }, "required": ["tool"]});
    vec![spec("mcp", desc, &params)]
}

/// Bir sunucunun bilinen araçları (`cache/mcp_tools.json`): sunucu daha açılırken de listelenir, böylece modele giden
/// araç listesi FerIDE açılırken değişmez (değişirse yerel model sabit metni baştan okur).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Known {
    command: String,
    tools: Vec<McpTool>,
}

fn command_line(sc: &ServerConfig) -> String {
    format!("{} {}", sc.command, sc.args.join(" "))
}

#[derive(Clone, Debug, Serialize)]
pub struct ServerStatus {
    pub name: String,
    /// stopped | starting | ready | error | disabled
    pub state: String,
    pub error: Option<String>,
    pub tools: usize,
    pub command: String,
    pub description: String,
    pub missing_runtime: Option<String>,
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

struct Client {
    tx: mpsc::UnboundedSender<String>,
    pending: Pending,
    next_id: AtomicU64,
    kill: KillHandle,
}

impl Client {
    async fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.tx.send(msg.to_string()).map_err(|_| "sunucu kapalı".to_string())?;
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("sunucu bağlantısı kapandı".into()),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                let _ = self.tx.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId": id, "reason": "zaman aşımı"}}).to_string());
                Err(format!("{method}: {} sn içinde yanıt gelmedi", timeout.as_secs()))
            }
        }
    }

    fn notify(&self, method: &str, params: Value) {
        let _ = self.tx.send(json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string());
    }
}

struct ServerEntry {
    status: ServerStatus,
    client: Option<Arc<Client>>,
    tools: Vec<McpTool>,
}

pub struct McpManager {
    paths: Paths,
    events: EventBus,
    servers: Mutex<BTreeMap<String, ServerEntry>>,
    roots: Mutex<Vec<PathBuf>>,
    known: Mutex<BTreeMap<String, Known>>,
    /// Kapanmış bir sunucuyu aynı anda iki çağrı birden başlatmasın.
    reviving: tokio::sync::Mutex<()>,
}

pub fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

impl McpManager {
    pub fn new(paths: Paths, events: EventBus) -> Self {
        let known = std::fs::read(known_file(&paths)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self {
            paths,
            events,
            servers: Mutex::new(BTreeMap::new()),
            roots: Mutex::new(vec![]),
            known: Mutex::new(known),
            reviving: tokio::sync::Mutex::new(()),
        }
    }

    /// Sunucunun araçlarını sonraki açılış için saklar (`None`: sunucu açılamıyor, unutulur).
    fn remember(&self, name: &str, tools: Option<Vec<McpTool>>) {
        let cfg = self.load_config();
        let new = tools.and_then(|tools| Some(Known { command: command_line(cfg.servers.get(name)?), tools }));
        let mut g = self.known.lock().unwrap();
        if g.get(name) == new.as_ref() {
            return;
        }
        match new {
            Some(k) => g.insert(name.to_string(), k),
            None => g.remove(name),
        };
        let _ = crate::util::write_atomic(&known_file(&self.paths), &serde_json::to_vec(&*g).unwrap_or_default());
    }

    /// Sunucu açılıyor: araçları önceki açılıştan biliniyorsa hemen listelenir.
    fn announce(&self, name: &str, sc: &ServerConfig) {
        let known = self.known.lock().unwrap().get(name).filter(|k| k.command == command_line(sc)).map(|k| k.tools.clone());
        self.set_status(name, "starting", None, None, known);
    }

    pub fn load_config(&self) -> McpConfig {
        let f = self.paths.mcp_config();
        let mut cfg: McpConfig = std::fs::read(&f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if cfg.servers.is_empty() && !f.exists() {
            cfg = default_config();
            let _ = self.save_config(&cfg);
        }
        // v5.3.8: arşivlenmiş mcp-server-sqlite → yerleşik sunucu.
        if let Some(s) = cfg.servers.get_mut("sqlite") {
            // Eski sürümler: arşivlenmiş paket ya da v5.3.8 klasörüne mutlak yol.
            let legacy = s.args.iter().any(|a| a == "mcp-server-sqlite")
                || s.args.iter().any(|a| a.ends_with("mcp_sqlite_server.py") && !a.contains("${FERIDE_RESOURCES}"));
            if legacy {
                *s = builtin_sqlite();
                let _ = self.save_config(&cfg);
            }
        }
        cfg
    }

    pub fn save_config(&self, cfg: &McpConfig) -> anyhow::Result<()> {
        crate::util::write_atomic(&self.paths.mcp_config(), &serde_json::to_vec_pretty(cfg)?)
    }

    pub fn set_roots(&self, roots: Vec<PathBuf>) {
        *self.roots.lock().unwrap() = roots;
        for e in self.servers.lock().unwrap().values() {
            if let Some(c) = &e.client {
                c.notify("notifications/roots/list_changed", json!({}));
            }
        }
    }

    pub fn statuses(&self) -> Vec<ServerStatus> {
        let cfg = self.load_config();
        let live = self.servers.lock().unwrap();
        let path_var = crate::proc::child_path(&self.paths, &[]);
        cfg.servers
            .iter()
            .map(|(name, sc)| {
                let mut st = live.get(name).map(|e| e.status.clone()).unwrap_or(ServerStatus {
                    name: name.clone(),
                    state: if sc.disabled { "disabled".into() } else { "stopped".into() },
                    error: None,
                    tools: 0,
                    command: String::new(),
                    description: String::new(),
                    missing_runtime: None,
                });
                if sc.disabled {
                    st.state = "disabled".into();
                }
                st.command = command_line(sc);
                st.description = sc.description.clone();
                let cmd = resolve_command(&self.paths, &sc.command);
                st.missing_runtime = if crate::proc::which_in(&cmd, &path_var).is_none() {
                    Some(match sc.command.as_str() {
                        "npx" | "node" => "Node.js gerekli (Kurulum > Node.js)".into(),
                        "uvx" | "uv" => "uv gerekli (Kurulum > uv)".into(),
                        "python" | "python3" | "feride-python" => "Python ortamı gerekli (Kurulum > Belge stüdyosu)".into(),
                        c => format!("'{c}' bulunamadı"),
                    })
                } else {
                    None
                };
                st
            })
            .collect()
    }

    /// Ada göre sıralı: araç listesi her istekte aynı olmalı, yoksa modelin istem önbelleği boşa gider.
    pub fn tools(&self) -> Vec<McpTool> {
        let mut v: Vec<McpTool> = self.servers.lock().unwrap().values().flat_map(|e| e.tools.clone()).collect();
        v.sort_by(|a, b| a.full_name.cmp(&b.full_name));
        v
    }

    /// Etkin tüm sunucuları arka planda başlatır.
    pub fn start_all(self: &Arc<Self>) {
        let cfg = self.load_config();
        for (name, sc) in cfg.servers {
            if sc.disabled {
                continue;
            }
            self.announce(&name, &sc);
            let me = Arc::clone(self);
            tokio::spawn(async move {
                if let Err(e) = me.start(&name, &sc).await {
                    tracing::warn!("MCP {name}: {e}");
                }
            });
        }
    }

    pub async fn restart(self: &Arc<Self>, name: &str) -> anyhow::Result<()> {
        self.stop(name);
        let cfg = self.load_config();
        let sc = cfg.servers.get(name).cloned().ok_or_else(|| anyhow::anyhow!("sunucu yok: {name}"))?;
        if sc.disabled {
            return Ok(());
        }
        self.announce(name, &sc);
        self.start(name, &sc).await
    }

    pub fn stop(&self, name: &str) {
        if let Some(e) = self.servers.lock().unwrap().remove(name) {
            if let Some(c) = e.client {
                c.kill.kill_tree();
            }
        }
        self.events.emit("mcp.changed", json!({}));
    }

    pub fn stop_all(&self) {
        let names: Vec<String> = self.servers.lock().unwrap().keys().cloned().collect();
        for n in names {
            self.stop(&n);
        }
    }

    fn set_status(&self, name: &str, state: &str, error: Option<String>, client: Option<Arc<Client>>, tools: Option<Vec<McpTool>>) {
        let mut g = self.servers.lock().unwrap();
        let e = g.entry(name.to_string()).or_insert_with(|| ServerEntry {
            status: ServerStatus {
                name: name.into(),
                state: String::new(),
                error: None,
                tools: 0,
                command: String::new(),
                description: String::new(),
                missing_runtime: None,
            },
            client: None,
            tools: vec![],
        });
        e.status.state = state.into();
        e.status.error = error;
        if let Some(c) = client {
            e.client = Some(c);
        }
        if let Some(t) = tools {
            e.status.tools = t.len();
            e.tools = t;
        }
        drop(g);
        self.events.emit("mcp.changed", json!({}));
    }

    async fn start(self: &Arc<Self>, name: &str, sc: &ServerConfig) -> anyhow::Result<()> {
        let res = self.start_inner(name, sc).await;
        if let Err(e) = &res {
            self.set_status(name, "error", Some(e.to_string()), None, Some(vec![]));
            self.remember(name, None);
        }
        res
    }

    async fn start_inner(self: &Arc<Self>, name: &str, sc: &ServerConfig) -> anyhow::Result<()> {
        let program = resolve_command(&self.paths, &sc.command);
        let args: Vec<String> = sc
            .args
            .iter()
            .map(|a| {
                let a = a.replace("${FERIDE_HOME}", &self.paths.data.to_string_lossy()).replace(
                    "${FERIDE_RESOURCES}",
                    &self.paths.resources().to_string_lossy(),
                );
                if a.starts_with('~') {
                    crate::paths::expand_tilde(&a, &self.paths.home).to_string_lossy().to_string()
                } else {
                    a
                }
            })
            .collect();
        let mut cmd = crate::proc::command(&self.paths, &program, &args);
        for (k, v) in &sc.env {
            if !v.is_empty() {
                cmd.env(k, v);
            }
        }
        cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let (mut child, kill) = crate::proc::spawn(&mut cmd).map_err(|e| anyhow::anyhow!("başlatılamadı ({program}): {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let client = Arc::new(Client { tx: tx.clone(), pending: pending.clone(), next_id: AtomicU64::new(1), kill });

        // Yazıcı
        tokio::spawn(async move {
            while let Some(line) = rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.write_all(b"\n").await.is_err() {
                    break;
                }
                let _ = stdin.flush().await;
            }
        });
        // Hata akışı (günlüğe)
        let sname = name.to_string();
        let stderr_tail = Arc::new(Mutex::new(Vec::<String>::new()));
        let st2 = stderr_tail.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                tracing::debug!("MCP {sname}: {l}");
                let mut t = st2.lock().unwrap();
                if t.len() > 20 {
                    t.remove(0);
                }
                t.push(l);
            }
        });
        // Okuyucu: yanıtları eşleştir, sunucu isteklerini yanıtla.
        let me = Arc::clone(self);
        let rname = name.to_string();
        let roots_tx = tx.clone();
        tokio::spawn(async move {
            // Satırlar bayt olarak okunur: geçersiz UTF-8 bağlantıyı koparmaz.
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let line = String::from_utf8_lossy(&buf);
                let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else { continue };
                if let (Some(id), true) = (msg["id"].as_u64(), msg.get("method").is_none()) {
                    if let Some(tx) = pending.lock().unwrap().remove(&id) {
                        let r = if let Some(e) = msg.get("error") {
                            Err(e["message"].as_str().unwrap_or("MCP hatası").to_string())
                        } else {
                            Ok(msg["result"].clone())
                        };
                        let _ = tx.send(r);
                    }
                    continue;
                }
                if let Some(method) = msg["method"].as_str() {
                    let id = msg.get("id").cloned();
                    match (method, id) {
                        ("ping", Some(id)) => {
                            let _ = roots_tx.send(json!({"jsonrpc":"2.0","id":id,"result":{}}).to_string());
                        }
                        ("roots/list", Some(id)) => {
                            let roots: Vec<Value> = me
                                .roots
                                .lock()
                                .unwrap()
                                .iter()
                                .map(|r| json!({"uri": path_to_uri(r), "name": r.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()}))
                                .collect();
                            let _ = roots_tx.send(json!({"jsonrpc":"2.0","id":id,"result":{"roots": roots}}).to_string());
                        }
                        ("notifications/tools/list_changed", None) => {
                            let me2 = Arc::clone(&me);
                            let n = rname.clone();
                            tokio::spawn(async move { me2.refresh_tools(&n).await });
                        }
                        (_, Some(id)) => {
                            let _ = roots_tx.send(
                                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"FerIDE bu isteği desteklemiyor"}}).to_string(),
                            );
                        }
                        _ => {}
                    }
                }
            }
            // Süreç kapandı: yanıt bekleyenler zaman aşımını beklemesin. Araçlar listede kalır; sıradaki çağrı sunucuyu
            // yeniden başlatır (bkz. `connected`).
            pending.lock().unwrap().clear();
            let ours = |e: &ServerEntry| e.status.state == "ready" && e.client.as_ref().is_some_and(|c| Arc::ptr_eq(&c.pending, &pending));
            let still = me.servers.lock().unwrap().get(&rname).is_some_and(ours);
            if still {
                me.set_status(&rname, "error", Some("Sunucu kapandı; gerekince yeniden başlatılır".into()), None, None);
            }
        });
        // Süreç bitince kaynakları bırak.
        tokio::spawn(async move {
            let _ = child.wait().await;
        });

        let init = client
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {"roots": {"listChanged": true}},
                    "clientInfo": {"name": "FerIDE", "version": crate::VERSION}
                }),
                Duration::from_secs(90),
            )
            .await
            .map_err(|e| {
                client.kill.kill_tree();
                let tail = stderr_tail.lock().unwrap().join("\n");
                anyhow::anyhow!("başlatma başarısız: {e}{}", if tail.is_empty() { String::new() } else { format!("\n{tail}") })
            })?;
        let _ = init;
        client.notify("notifications/initialized", json!({}));
        self.set_status(name, "starting", None, Some(client.clone()), None);
        self.refresh_tools(name).await;
        Ok(())
    }

    async fn refresh_tools(&self, name: &str) {
        let Some(client) = self.servers.lock().unwrap().get(name).and_then(|e| e.client.clone()) else { return };
        let mut tools = vec![];
        let mut cursor: Option<String> = None;
        for _ in 0..20 {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            match client.request("tools/list", params, Duration::from_secs(30)).await {
                Ok(r) => {
                    for t in r["tools"].as_array().cloned().unwrap_or_default() {
                        let tname = t["name"].as_str().unwrap_or_default().to_string();
                        let full = format!("mcp__{}__{}", sanitize(name), sanitize(&tname));
                        tools.push(McpTool {
                            server: name.to_string(),
                            name: tname,
                            full_name: full.chars().take(64).collect(),
                            description: crate::util::truncate_end(t["description"].as_str().unwrap_or(""), 1000),
                            input_schema: if t["inputSchema"].is_object() { t["inputSchema"].clone() } else { json!({"type":"object","properties":{}}) },
                            read_only: t["annotations"]["readOnlyHint"].as_bool().unwrap_or(false),
                        });
                    }
                    cursor = r["nextCursor"].as_str().map(String::from);
                    if cursor.is_none() {
                        break;
                    }
                }
                Err(e) => {
                    self.set_status(name, "error", Some(format!("araç listesi alınamadı: {e}")), None, Some(vec![]));
                    return;
                }
            }
        }
        self.set_status(name, "ready", None, None, Some(tools.clone()));
        self.remember(name, Some(tools));
    }

    /// Modelin `mcp` çağrısını (bkz. `specs`) asıl araca çevirir: (tam ad, parametreler). `Err`: modele verilecek yanıt
    /// (araç yok, parametre eksik ya da yalnızca açıklaması istendi).
    pub fn resolve(&self, args: &Value) -> Result<(String, Value), String> {
        let tools = self.tools();
        let key = |s: &str| sanitize(s).replace("__", "_").to_lowercase();
        let raw = args["tool"].as_str().unwrap_or("").trim();
        let want = key(raw.trim_start_matches("mcp__"));
        let mut by_name = tools.iter().filter(|t| key(&t.name) == want);
        let only = by_name.next().filter(|_| by_name.next().is_none());
        let Some(t) = tools.iter().find(|t| key(&format!("{}/{}", t.server, t.name)) == want).or(only) else {
            let words: Vec<&str> = want.split(['_', '-']).filter(|w| w.len() > 2).collect();
            let mut near: Vec<(usize, String)> = tools
                .iter()
                .map(|t| format!("{}/{}", t.server, t.name))
                .map(|n| (words.iter().filter(|w| n.to_lowercase().contains(*w)).count(), n))
                .filter(|(score, _)| *score > 0)
                .collect();
            near.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            let names: Vec<String> = near.into_iter().take(12).map(|(_, n)| n).collect();
            let hint = if names.is_empty() { "Adı aracın açıklamasındaki listeden al.".into() } else { format!("Benzerleri: {}", names.join(", ")) };
            return Err(format!("'{raw}' adında bir MCP aracı yok. {hint}"));
        };
        let given = match &args["arguments"] {
            Value::String(s) => serde_json::from_str(s).unwrap_or_default(),
            // Parametreler `arguments` yerine doğrudan yazılmış.
            Value::Null => {
                let rest = args.as_object().into_iter().flatten().filter(|(k, _)| *k != "tool" && *k != "arguments");
                Value::Object(rest.map(|(k, v)| (k.clone(), v.clone())).collect())
            }
            v => v.clone(),
        };
        let given = if given.is_object() { given } else { json!({}) };
        let missing: Vec<&str> = t.required().into_iter().filter(|r| given[*r].is_null()).collect();
        if !missing.is_empty() {
            return Err(format!("Çağrılmadı; zorunlu parametreler: {}.\n{}", missing.join(", "), t.describe()));
        }
        Ok((t.full_name.clone(), given))
    }

    /// Sunucunun bağlantısı: açılıyorsa beklenir, kapandıysa yeniden başlatılır.
    async fn connected(self: &Arc<Self>, server: &str) -> anyhow::Result<Arc<Client>> {
        let state = || {
            let g = self.servers.lock().unwrap();
            g.get(server).map(|e| (e.status.state.clone(), e.client.clone())).unwrap_or_default()
        };
        // Açılış sınırlı sürer (bkz. `start_inner`): sonunda "ready" ya da "error" olur.
        while state().0 == "starting" {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if let ("ready", Some(c)) = (state().0.as_str(), state().1) {
            return Ok(c);
        }
        let _one = self.reviving.lock().await;
        if state().0 != "ready" {
            self.restart(server).await?;
        }
        state().1.ok_or_else(|| anyhow::anyhow!("MCP sunucusu çalışmıyor: {server}"))
    }

    /// MCP aracını çağırır; içerik metne çevrilir.
    pub async fn call(self: &Arc<Self>, full_name: &str, args: Value) -> anyhow::Result<(String, bool)> {
        let tool = self.tools().into_iter().find(|t| t.full_name == full_name);
        let tool = tool.ok_or_else(|| anyhow::anyhow!("MCP aracı bulunamadı: {full_name}"))?;
        let client = self.connected(&tool.server).await?;
        let r = client
            .request("tools/call", json!({"name": tool.name, "arguments": args}), Duration::from_secs(180))
            .await
            .map_err(|e| anyhow::anyhow!(e))?;
        let is_error = r["isError"].as_bool().unwrap_or(false);
        let mut out = vec![];
        for c in r["content"].as_array().cloned().unwrap_or_default() {
            match c["type"].as_str() {
                Some("text") => out.push(c["text"].as_str().unwrap_or("").to_string()),
                Some("image") => out.push(format!("[görsel: {}]", c["mimeType"].as_str().unwrap_or("?"))),
                Some("resource") => out.push(c["resource"]["text"].as_str().map(String::from).unwrap_or_else(|| format!("[kaynak: {}]", c["resource"]["uri"]))),
                Some("resource_link") => out.push(format!("[bağlantı: {}]", c["uri"].as_str().unwrap_or(""))),
                _ => {}
            }
        }
        if out.is_empty() && !r["structuredContent"].is_null() {
            out.push(r["structuredContent"].to_string());
        }
        if is_error {
            // Kısa imzayla çağrıldıysa model parametrelerin ayrıntısını görmemiş olabilir.
            out.push(format!("[Aracın tanımı] {}", tool.describe()));
        }
        Ok((out.join("\n"), is_error))
    }
}

fn known_file(paths: &Paths) -> PathBuf {
    paths.cache().join("mcp_tools.json")
}

fn path_to_uri(p: &std::path::Path) -> String {
    url::Url::from_file_path(p).map(|u| u.to_string()).unwrap_or_else(|_| format!("file://{}", p.display()))
}

/// "feride-python" → FerIDE'nin Python ortamı; yoksa sistemdeki Python (yerleşik sunucular
/// yalnızca standart kitaplığı kullanır).
fn resolve_command(paths: &Paths, cmd: &str) -> String {
    match cmd {
        "feride-python" => {
            let py = paths.pyenv_python();
            if py.is_file() {
                return py.to_string_lossy().to_string();
            }
            let path_var = crate::proc::child_path(paths, &[]);
            for c in ["python3", "python", "py"] {
                if let Some(p) = crate::proc::which_in(c, &path_var) {
                    // Windows Mağazası'nın sahte python.exe kısayolunu atla.
                    if !p.to_string_lossy().to_lowercase().contains("windowsapps") {
                        return p.to_string_lossy().to_string();
                    }
                }
            }
            py.to_string_lossy().to_string()
        }
        c => c.to_string(),
    }
}

fn builtin_sqlite() -> ServerConfig {
    ServerConfig {
        command: "feride-python".into(),
        args: vec![
            "${FERIDE_RESOURCES}/python/mcp_sqlite_server.py".into(),
            "--db-path".into(),
            "${FERIDE_HOME}/feride_knowledge.db".into(),
        ],
        env: BTreeMap::new(),
        description: "Yerel SQLite veritabanı (FerIDE'ye yerleşik, yalnızca Python standart kitaplığı).".into(),
        disabled: false,
    }
}

pub fn default_config() -> McpConfig {
    let mut s = BTreeMap::new();
    s.insert(
        "filesystem".into(),
        ServerConfig {
            command: "npx".into(),
            args: vec!["-y".into(), "@modelcontextprotocol/server-filesystem".into(), "~".into()],
            description: "Dosya okuma, yazma, dizin listeleme ve arama.".into(),
            disabled: true,
            ..Default::default()
        },
    );
    s.insert(
        "fetch".into(),
        ServerConfig {
            command: "uvx".into(),
            args: vec!["mcp-server-fetch".into()],
            description: "Web sayfalarını markdown olarak çeker.".into(),
            ..Default::default()
        },
    );
    s.insert(
        "memory".into(),
        ServerConfig {
            command: "npx".into(),
            args: vec!["-y".into(), "@modelcontextprotocol/server-memory".into()],
            description: "Kalıcı bilgi grafiği hafızası.".into(),
            disabled: true,
            ..Default::default()
        },
    );
    s.insert("sqlite".into(), builtin_sqlite());
    let mut env = BTreeMap::new();
    env.insert("GITHUB_PERSONAL_ACCESS_TOKEN".into(), String::new());
    s.insert(
        "github".into(),
        ServerConfig {
            command: "npx".into(),
            args: vec!["-y".into(), "@modelcontextprotocol/server-github".into()],
            env,
            description: "GitHub depoları, commit ve issue yönetimi.".into(),
            disabled: true,
        },
    );
    McpConfig { servers: s, other: BTreeMap::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_config_parses() {
        let raw = r#"{"mcpServers":{"fetch":{"command":"uvx","args":["mcp-server-fetch"],"description":"x","disabled":false},
            "github":{"command":"npx","args":["-y","@modelcontextprotocol/server-github"],"env":{"GITHUB_PERSONAL_ACCESS_TOKEN":""},"disabled":true}},
            "updatedAt":"2026-11-02T15:05:00Z","ferideVersion":"5.3.8"}"#;
        let c: McpConfig = serde_json::from_str(raw).unwrap();
        assert_eq!(c.servers.len(), 2);
        assert!(c.servers["github"].disabled);
        assert!(c.other.contains_key("ferideVersion"));
        assert_eq!(sanitize("my.server/x"), "my_server_x");
    }

    fn tool(server: &str, name: &str, required: &[&str], optional: &[&str], desc: &str) -> McpTool {
        let props: serde_json::Map<String, Value> = required.iter().chain(optional).map(|k| (k.to_string(), json!({"type": "string"}))).collect();
        McpTool {
            server: server.into(),
            name: name.into(),
            full_name: format!("mcp__{}__{}", sanitize(server), sanitize(name)),
            description: desc.into(),
            input_schema: json!({"type": "object", "properties": props, "required": required}),
            read_only: false,
        }
    }

    #[test]
    fn many_tools_are_offered_through_one_short_tool() {
        let few = [tool("fetch", "fetch", &["url"], &["raw"], "Sayfa okur.")];
        assert_eq!(specs(&few)[0]["function"]["name"], "mcp__fetch__fetch");
        assert!(specs(&[]).is_empty());

        let mut many: Vec<McpTool> = (0..40).map(|i| tool("github", &format!("tool_{i}"), &["owner", "repo"], &["page"], &"Uzun açıklama. ".repeat(20))).collect();
        many.push(tool("my.db", "search-rows", &["query"], &[], "Satır arar"));
        many.push(tool("fetch", "fetch", &["url"], &["raw"], "Sayfa okur."));
        let s = specs(&many);
        assert_eq!((s.len(), s[0]["function"]["name"].as_str().unwrap()), (1, "mcp"));
        let desc = s[0]["function"]["description"].as_str().unwrap();
        assert!(desc.contains("## github\n") && desc.contains("- tool_7(owner*, repo*, page): Uzun açıklama\n"), "{desc}");
        assert!(desc.len() < 6000 && s == specs(&many), "kısa ve her seferinde aynı olmalı");

        let dir = tempfile::tempdir().unwrap();
        let m = McpManager::new(Paths::with_data_dir(dir.path().to_path_buf()), EventBus::new());
        m.set_status("hepsi", "ready", None, None, Some(many));
        // Ad farklı biçimlerde yazılabilir; parametreler metin olarak ya da doğrudan verilebilir.
        let want = ("mcp__github__tool_7".to_string(), json!({"owner": "a", "repo": "b"}));
        for a in [
            json!({"tool": "github/tool_7", "arguments": {"owner": "a", "repo": "b"}}),
            json!({"tool": "mcp__github__tool_7", "arguments": "{\"owner\": \"a\", \"repo\": \"b\"}"}),
            json!({"tool": "github.tool_7", "owner": "a", "repo": "b"}),
            json!({"tool": "tool_7", "arguments": {"owner": "a", "repo": "b"}}),
        ] {
            assert_eq!(m.resolve(&a).unwrap(), want, "{a}");
        }
        assert_eq!(m.resolve(&json!({"tool": "my.db/search-rows", "arguments": {"query": "x"}})).unwrap().0, "mcp__my_db__search-rows");
        // Eksik parametre ve yalnızca ad: aracın tanımı döner. Olmayan araç: benzerleri.
        assert!(m.resolve(&json!({"tool": "github/tool_7", "arguments": {"owner": "a"}})).unwrap_err().contains("zorunlu parametreler: repo."));
        assert!(m.resolve(&json!({"tool": "fetch/fetch"})).unwrap_err().contains("Sayfa okur."));
        assert!(m.resolve(&json!({"tool": "github/search_rows"})).unwrap_err().contains("my.db/search-rows"));
        assert!(m.resolve(&json!({})).is_err());
    }

    /// Gerçek bir MCP sunucusuyla uçtan uca deneme (Python varsa).
    #[tokio::test]
    async fn python_sqlite_server_roundtrip() {
        let py = which_python();
        let Some(py) = py else { return };
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/python/mcp_sqlite_server.py");
        if !script.is_file() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::with_data_dir(dir.path().to_path_buf());
        let mut cfg = McpConfig::default();
        cfg.servers.insert(
            "sql".into(),
            ServerConfig {
                command: py,
                args: vec![script.to_string_lossy().into(), "--db-path".into(), dir.path().join("k.db").to_string_lossy().into()],
                ..Default::default()
            },
        );
        std::fs::write(paths.mcp_config(), serde_json::to_vec(&cfg).unwrap()).unwrap();
        let m = Arc::new(McpManager::new(paths.clone(), EventBus::new()));
        m.restart("sql").await.unwrap();
        let tools = m.tools();
        assert!(!tools.is_empty(), "araç yok");
        let write = tools.iter().find(|t| t.name.contains("write") || t.name.contains("create")).map(|t| t.full_name.clone());
        if let Some(w) = write {
            let _ = m.call(&w, json!({"query": "CREATE TABLE t(x INTEGER)"})).await;
        }
        // Sunucu çökerse araçlar listede kalır ve sıradaki çağrı onu yeniden başlatır.
        let state = || m.servers.lock().unwrap()["sql"].status.state.clone();
        m.servers.lock().unwrap()["sql"].client.as_ref().unwrap().kill.kill_tree();
        for _ in 0..100 {
            if state() == "error" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(state(), "error");
        assert_eq!(m.tools(), tools);
        let (text, failed) = m.call("mcp__sql__list_tables", json!({})).await.unwrap();
        assert!(!failed && text.contains('t'), "{text}");
        m.stop_all();
        // Sonraki açılışta araçlar sunucu hazır olmadan bilinir.
        let m = Arc::new(McpManager::new(paths, EventBus::new()));
        m.start_all();
        assert_eq!(m.tools(), tools);
        m.stop_all();
    }

    fn which_python() -> Option<String> {
        for c in ["python", "python3"] {
            if std::process::Command::new(c).arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
                return Some(c.to_string());
            }
        }
        None
    }
}
