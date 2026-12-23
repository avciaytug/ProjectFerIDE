//! Ajan araçları.

use regex::Regex;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::permissions::Risk;
use super::ToolCtx;
use crate::util::{truncate_end, truncate_middle};

pub struct ToolResult {
    pub content: String,
    pub ok: bool,
    /// Dış kaynaktan gelen içerik (web, belge, MCP): modele güvenilmeyen veri olarak verilir.
    pub untrusted: bool,
    /// Arayüze ek bilgi (fark, dosya yolu…).
    pub ui: Option<Value>,
    /// Modele gösterilecek görseller (data: adresleri; yalnızca görsel destekli modelde, ör. tarayıcı ekran görüntüsü).
    pub images: Vec<String>,
}

impl ToolResult {
    pub fn ok(s: impl Into<String>) -> Self {
        Self { content: s.into(), ok: true, untrusted: false, ui: None, images: vec![] }
    }
    pub fn err(s: impl Into<String>) -> Self {
        Self { content: format!("HATA: {}", s.into()), ok: false, untrusted: false, ui: None, images: vec![] }
    }
    fn untrusted(mut self) -> Self {
        self.untrusted = true;
        self
    }
    fn with_ui(mut self, v: Value) -> Self {
        self.ui = Some(v);
        self
    }
}

/// İzin değerlendirmesi için araç çağrısının özeti.
#[derive(Default)]
pub struct Assessment {
    pub risk: Risk,
    pub command: Option<String>,
    pub targets: Vec<PathBuf>,
    pub private_network: bool,
    pub summary: String,
    /// Onay kartında gösterilecek fark (yazma araçları).
    pub preview: Option<String>,
    /// Hiçbir modda yapılmayacak çağrı (gerekçe modele söylenir).
    pub block: Option<String>,
    /// Araç bu işlemi yürütürken kullanıcıya kendisi soracak (ör. tarayıcıda ödeme düğmesi); izin katmanının genel
    /// onayı ikinci kez sorulmaz. Plan modunun engeli geçerliliğini korur.
    pub self_confirm: bool,
}

fn s<'a>(a: &'a Value, k: &str) -> &'a str {
    a.get(k).and_then(|v| v.as_str()).unwrap_or("")
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

fn spec(name: &str, description: &str, params: Value) -> Value {
    json!({"type": "function", "function": {"name": name, "description": description, "parameters": params}})
}

/// Ajana sunulan araç tanımları. `explore`: yalnızca okuma araçları (alt ajan).
pub fn builtin_specs(explore: bool, can_spawn: bool, docs: bool) -> Vec<Value> {
    let mut v = vec![
        spec(
            "read_file",
            "Metin dosyasını satır numaralarıyla okur. Büyük dosyalarda offset/limit kullan. PDF/Office/görsel için read_document.",
            obj(json!({
                "path": {"type": "string", "description": "Dosya yolu (çalışma alanına göre veya mutlak)"},
                "offset": {"type": "integer", "description": "Başlangıç satırı (1'den)"},
                "limit": {"type": "integer", "description": "Okunacak satır sayısı (varsayılan 2000)"}
            }), &["path"]),
        ),
        spec(
            "list_directory",
            "Klasör içeriğini ağaç olarak listeler (node_modules, target, .git gibi ağır klasörler atlanır).",
            obj(json!({"path": {"type": "string"}, "depth": {"type": "integer", "description": "1-4, varsayılan 2"}}), &[]),
        ),
        spec(
            "glob",
            "Desene uyan dosyaları bulur (ör. **/*.rs, src/**/test_*.py). .gitignore'a uyar; en yeni değişen önce.",
            obj(json!({"pattern": {"type": "string"}, "path": {"type": "string", "description": "Arama kökü"}}), &["pattern"]),
        ),
        spec(
            "grep",
            "Dosya içeriklerinde düzenli ifade arar; dosya:satır: metin döndürür.",
            obj(json!({
                "pattern": {"type": "string", "description": "Düzenli ifade"},
                "path": {"type": "string"},
                "include": {"type": "string", "description": "Dosya deseni, ör. *.ts"},
                "case_insensitive": {"type": "boolean"},
                "max_results": {"type": "integer"}
            }), &["pattern"]),
        ),
        spec(
            "web_search",
            "İnternette arama yapar. Başlık, adres ve özet döndürür.",
            obj(json!({"query": {"type": "string"}, "max_results": {"type": "integer"}}), &["query"]),
        ),
        spec(
            "fetch_url",
            "Web sayfasını indirip okunabilir metne çevirir.",
            obj(json!({"url": {"type": "string"}, "max_chars": {"type": "integer"}}), &["url"]),
        ),
        spec(
            "use_skill",
            "Bir skill'in talimatlarını yükler. Göreve uyan bir skill varsa işe başlamadan önce kullan.",
            obj(json!({"name": {"type": "string"}}), &["name"]),
        ),
        spec(
            "recall",
            "Kalıcı hafızada (önceki konuşmalardan öğrenilenler) arama yapar.",
            obj(json!({"query": {"type": "string"}}), &["query"]),
        ),
        spec(
            "process",
            "Arka planda çalışan komutları yönetir: list, output (çıktıyı oku; wait_secs verilirse süreç bitene ya da süre \
             dolana kadar bekler, en fazla 600), kill.",
            obj(
                json!({"action": {"type": "string", "enum": ["list", "output", "kill"]}, "id": {"type": "string"},
                       "wait_secs": {"type": "integer"}}),
                &["action"],
            ),
        ),
    ];
    if docs {
        v.push(spec(
            "read_document",
            "PDF, Word, Excel, PowerPoint, görsel (OCR), ses (Whisper) ve AutoCAD (.dwg/.dxf) dosyalarını metne çevirir.",
            obj(json!({"path": {"type": "string"}}), &["path"]),
        ));
    }
    if explore {
        return v;
    }
    v.extend([
        spec(
            "write_file",
            "Dosya oluşturur veya tamamen yeniden yazar. Var olan dosyada küçük değişiklik için edit_file kullan.",
            obj(json!({"path": {"type": "string"}, "content": {"type": "string"}}), &["path", "content"]),
        ),
        spec(
            "edit_file",
            "Dosyada metin değiştirir. old_string dosyadaki metinle aynı olmalı ve tek yerde geçmeli (girinti ve boşluk farkları tolere edilir, yeni metnin girintisi dosyaya uydurulur); birden çok yerde geçiyorsa daha fazla bağlam ekle ya da replace_all kullan. Aynı dosyada birden çok değişiklik için edits listesini kullan: hepsi birlikte uygulanır ya da hiçbiri. Önce read_file ile oku.",
            obj(json!({
                "path": {"type": "string"},
                "old_string": {"type": "string"},
                "new_string": {"type": "string"},
                "replace_all": {"type": "boolean"},
                "edits": {"type": "array", "description": "Aynı dosyada sırayla uygulanacak birden çok değişiklik",
                    "items": {"type": "object", "properties": {
                        "old_string": {"type": "string"},
                        "new_string": {"type": "string"},
                        "replace_all": {"type": "boolean"}
                    }, "required": ["old_string", "new_string"]}}
            }), &["path"]),
        ),
        spec(
            "run_command",
            "Kabukta komut çalıştırır ve çıktısını döndürür. Sunucu ve izleyici başlatan komutlar (llama-server, npm run dev, \
             python -m http.server…) 20 sn içinde bitmezse arka plana alınır; başka uzun işler için background=true. Süresi \
             (timeout_secs) dolan komut durdurulmaz, arka plana alınır: çıktısını process(action=output, wait_secs=…) ile \
             izle, aynı komutu yeniden çalıştırma.",
            obj(json!({
                "command": {"type": "string"},
                "cwd": {"type": "string", "description": "Çalışma klasörü (varsayılan: çalışma alanı)"},
                "timeout_secs": {"type": "integer"},
                "background": {"type": "boolean"}
            }), &["command"]),
        ),
        spec(
            "todo_write",
            "Çok adımlı işlerde yapılacaklar listesini yazar/günceller (kullanıcı arayüzde görür). Her seferinde listenin tamamını gönder.",
            obj(json!({"todos": {"type": "array", "items": {"type": "object", "properties": {
                "content": {"type": "string"},
                "status": {"type": "string", "enum": ["pending", "in_progress", "completed"]}
            }, "required": ["content", "status"]}}}), &["todos"]),
        ),
        spec(
            "remember",
            "Kullanıcı hakkında ya da proje hakkında kalıcı olarak hatırlanması gereken bir bilgiyi kaydeder.",
            obj(json!({
                "content": {"type": "string"},
                "kind": {"type": "string", "enum": ["fact", "preference", "project", "experience"]},
                "tags": {"type": "string"}
            }), &["content"]),
        ),
        spec(
            "save_skill",
            "Tekrar kullanılabilir bir çalışma yöntemini skill olarak kaydeder.",
            obj(json!({"name": {"type": "string"}, "description": {"type": "string"}, "content": {"type": "string"}}), &["name", "description", "content"]),
        ),
        spec(
            "open_in_system",
            "Dosya, klasör veya web adresini kullanıcının varsayılan uygulamasıyla açar.",
            obj(json!({"path": {"type": "string"}}), &["path"]),
        ),
        crate::schedule::spec(),
    ]);
    if docs {
        v.push(spec(
            "edit_document",
            "Word, Excel/CSV, PowerPoint, PDF, AutoCAD (.dwg/.dxf), görsel ve ses dosyası oluşturur/düzenler/dönüştürür. \
             category + action + output_path ver; içerik alanları kategoriye göre değişir (title, paragraphs, sections, headers, rows, cells, slides, replacements, operations, input_path, input_paths, width, height, rotate, start_sec, end_sec).",
            json!({"type": "object", "properties": {
                "category": {"type": "string", "enum": ["docx", "xlsx", "pptx", "pdf", "cad", "image", "audio"]},
                "action": {"type": "string"},
                "input_path": {"type": "string"},
                "output_path": {"type": "string"}
            }, "required": ["category", "output_path"], "additionalProperties": true}),
        ));
    }
    if can_spawn {
        v.push(spec(
            "spawn_agent",
            "Bağımsız bir alt görevi ayrı bağlamda çalışan bir alt ajana verir; sonucunu özet olarak döndürür. \
             mode=explore: yalnızca okur/araştırır (geniş kod taraması için ideal). mode=general: dosya değiştirebilir.",
            obj(json!({"task": {"type": "string"}, "mode": {"type": "string", "enum": ["explore", "general"]}}), &["task"]),
        ));
    }
    v
}

/// Orkestratör + uzman: zor işi uzman modele verme aracı (yalnızca uzman model varsa ana ajanda).
pub fn expert_spec() -> Value {
    spec(
        "uzmana_danis",
        "Zor bir işi uzman modele verir: derin kod mühendisliği (karmaşık hata ayıklama, zor algoritma, büyük ve \
         riskli değişiklik), yüksek doğruluk isteyen hesaplama ve matematik, bilimsel analiz, siber güvenlik. Kod mimarisi \
         ve hızlı yazılım işleri sende kalır. Uzman ayrı, daha güçlü ama daha yavaş bir modeldir ve \
         sohbeti görmez: görevi tek başına anlaşılır yaz, ilgili dosya yollarını ve beklenen sonucu belirt. Uzman dosyaları \
         okuyup düzenleyebilir, komut çalıştırabilir; sonunda rapor döner. seviye uzmanın ne kadar düşüneceğidir: basit iş \
         dusuk/orta, zor iş yuksek/cok_yuksek, kritik doğruluk en_yuksek.",
        obj(
            json!({
                "gorev": {"type": "string", "description": "Uzmanın yapacağı iş: tek başına anlaşılır, dosya yolları ve beklenen sonuçla"},
                "alan": {"type": "string", "enum": ["kod", "matematik", "bilim", "guvenlik", "genel"]},
                "seviye": {"type": "string", "enum": ["dusuk", "orta", "yuksek", "cok_yuksek", "en_yuksek"]}
            }),
            &["gorev"],
        ),
    )
}

pub fn resolve_path(ctx: &ToolCtx, raw: &str) -> PathBuf {
    let raw = raw.trim().trim_matches('"');
    let p = crate::paths::expand_tilde(raw, &ctx.core.paths.home);
    // Git Bash biçimi: /c/Users/... → C:\Users\...
    #[cfg(windows)]
    let p = {
        let st = p.to_string_lossy().to_string();
        let b = st.as_bytes();
        if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b'/' {
            PathBuf::from(format!("{}:\\{}", (b[1] as char).to_ascii_uppercase(), st[3..].replace('/', "\\")))
        } else {
            p
        }
    };
    let abs = if p.is_absolute() { p } else { ctx.workspace.join(p) };
    crate::paths::normalize(&abs)
}

const DOC_EXTS: &[&str] = &[
    "pdf", "docx", "doc", "odt", "xlsx", "xls", "ods", "pptx", "ppt", "odp", "png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff",
    "mp3", "wav", "flac", "ogg", "m4a", "aac", "opus", "dwg", "dxf",
];
const EXEC_EXTS: &[&str] = &["exe", "bat", "cmd", "ps1", "msi", "sh", "bash", "command", "app", "appimage", "run", "bin", "jar", "py", "vbs", "lnk", "scr", "desktop"];

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Çağrının riskini ve hedeflerini belirler (izin katmanı için).
pub fn assess(ctx: &ToolCtx, name: &str, a: &Value) -> Assessment {
    let mut asm = Assessment::default();
    match name {
        "read_file" | "read_document" => {
            asm.summary = format!("Oku: {}", s(a, "path"));
            asm.targets.push(resolve_path(ctx, s(a, "path")));
        }
        "list_directory" => asm.summary = format!("Listele: {}", if s(a, "path").is_empty() { "." } else { s(a, "path") }),
        "glob" => asm.summary = format!("Dosya ara: {}", s(a, "pattern")),
        "grep" => {
            asm.summary = format!("İçerik ara: {}", s(a, "pattern"));
            // Kök bir kimlik bilgisi dosyası/klasörüyse sorulur; klasör taramasında bu dosyalar atlanır (grep_tool).
            asm.targets.push(if s(a, "path").is_empty() { ctx.workspace.clone() } else { resolve_path(ctx, s(a, "path")) });
        }
        "write_file" => {
            let p = resolve_path(ctx, s(a, "path"));
            let old = std::fs::read_to_string(&p).unwrap_or_default();
            asm.preview = Some(unified_diff(&old, s(a, "content"), &p));
            asm.summary = format!("{} {}", if p.exists() { "Yeniden yaz:" } else { "Oluştur:" }, p.display());
            asm.risk = Risk::Write;
            asm.targets.push(p);
        }
        "edit_file" => {
            let p = resolve_path(ctx, s(a, "path"));
            if let Ok(old) = std::fs::read_to_string(&p) {
                if let Ok((new, _, _)) = apply_edit_args(&old, a) {
                    asm.preview = Some(unified_diff(&old, &new, &p));
                }
            }
            asm.summary = format!("Düzenle: {}", p.display());
            asm.risk = Risk::Write;
            asm.targets.push(p);
        }
        "edit_document" => {
            let p = resolve_path(ctx, s(a, "output_path"));
            asm.summary = format!("Belge oluştur/düzenle: {}", p.display());
            asm.risk = Risk::Write;
            asm.targets.push(p);
        }
        "save_skill" => {
            asm.summary = format!("Skill kaydet: {}", s(a, "name"));
            asm.risk = Risk::Write;
            asm.targets.push(ctx.core.paths.skills().join(s(a, "name")));
        }
        "run_command" => {
            let cmd = s(a, "command").to_string();
            asm.summary = format!("$ {}", truncate_end(&cmd, 300));
            asm.risk = Risk::Execute;
            asm.command = Some(cmd);
        }
        "process" => {
            asm.summary = format!("Arka plan işlemi: {} {}", s(a, "action"), s(a, "id"));
        }
        "web_search" => {
            asm.summary = format!("Web'de ara: {}", s(a, "query"));
            asm.risk = Risk::Network;
        }
        "fetch_url" => {
            let u = s(a, "url");
            asm.summary = format!("Sayfa oku: {u}");
            asm.risk = Risk::Network;
            asm.private_network = is_private_url(u);
        }
        "open_in_system" => {
            let raw = s(a, "path");
            if raw.starts_with("http://") || raw.starts_with("https://") {
                asm.summary = format!("Tarayıcıda aç: {raw}");
                asm.private_network = is_private_url(raw);
            } else {
                let p = resolve_path(ctx, raw);
                asm.summary = format!("Sistemde aç: {}", p.display());
                if EXEC_EXTS.contains(&ext_of(&p).as_str()) {
                    asm.risk = Risk::Execute;
                    asm.command = Some(p.display().to_string());
                }
            }
        }
        "spawn_agent" => asm.summary = format!("Alt ajan: {}", truncate_end(s(a, "task"), 160)),
        "uzmana_danis" => asm.summary = format!("Uzman: {}", truncate_end(s(a, "gorev"), 160)),
        "todo_write" => asm.summary = "Yapılacaklar listesi".into(),
        "remember" => asm.summary = format!("Hatırla: {}", truncate_end(s(a, "content"), 120)),
        "recall" => asm.summary = format!("Hafızada ara: {}", s(a, "query")),
        "use_skill" => asm.summary = format!("Skill: {}", s(a, "name")),
        "schedule" => {
            let action = if s(a, "action").is_empty() { "list" } else { s(a, "action") };
            asm.summary = match action {
                "list" => "Zamanlanmış görevler".into(),
                _ => format!("Zamanlanmış görev ({action}): {}", truncate_end(if s(a, "title").is_empty() { s(a, "id") } else { s(a, "title") }, 120)),
            };
            if action != "list" {
                // Plan modunda engellenir; "Tam otonom" dışındaki modlarda araç kendisi sorar (bkz. schedule::confirm).
                asm.risk = Risk::Write;
                asm.self_confirm = true;
            }
        }
        "mcp" => asm.summary = format!("MCP: {}", s(a, "tool")),
        n if n.starts_with("mcp__") => {
            let ro = ctx.core.mcp.tools().iter().find(|t| t.full_name == n).map(|t| t.read_only).unwrap_or(false);
            asm.risk = if ro { Risk::Read } else { Risk::Execute };
            // Dosyalara dokunan sunucular (ör. filesystem) da FerIDE'nin sır ve kimlik bilgisi kurallarına uyar.
            path_args(ctx, a, &mut asm.targets);
            asm.summary = format!("MCP: {}", n.trim_start_matches("mcp__").replacen("__", " → ", 1));
            asm.command = None;
        }
        _ => asm.summary = name.to_string(),
    }
    asm
}

/// Bir MCP çağrısının parametrelerindeki mutlak yollar (`C:\…`, `/…`, `~/…`, `file://…`).
fn path_args(ctx: &ToolCtx, v: &Value, out: &mut Vec<PathBuf>) {
    match v {
        Value::String(t) if t.len() < 1000 && !t.contains('\n') => {
            let file = url::Url::parse(t).ok().filter(|u| u.scheme() == "file").and_then(|u| u.to_file_path().ok());
            if let Some(p) = file {
                out.push(p);
            } else if t.starts_with(['/', '~']) || t.as_bytes().get(1..3).is_some_and(|b| b == b":\\" || b == b":/") {
                out.push(resolve_path(ctx, t));
            }
        }
        Value::Array(l) => l.iter().for_each(|x| path_args(ctx, x, out)),
        Value::Object(o) => o.values().for_each(|x| path_args(ctx, x, out)),
        _ => {}
    }
}

pub fn unified_diff(old: &str, new: &str, path: &Path) -> String {
    let d = similar::TextDiff::from_lines(old, new);
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let text = d.unified_diff().context_radius(3).header(&format!("a/{name}"), &format!("b/{name}")).to_string();
    truncate_middle(&text, 12_000)
}

/// Metin değişikliği uygular. Windows satır sonları (CRLF) farkını tolere eder.
pub fn apply_edit(text: &str, old: &str, new: &str, replace_all: bool) -> Result<(String, usize), String> {
    super::edit::apply(text, old, new, replace_all).map(|a| (a.text, a.count))
}

/// edit_file'ın tüm değişikliklerini sırayla uygular: `old_string`/`new_string` ve `edits` listesi. Biri bile
/// uygulanamazsa hata döner ve hiçbiri yazılmaz. Dönüş: yeni metin, değişiklik sayısı, modele bildirilecek notlar.
fn apply_edit_args(text: &str, a: &Value) -> Result<(String, usize, Vec<String>), String> {
    let edits = a["edits"].as_array().filter(|e| !e.is_empty());
    let mut list: Vec<(&str, &str, bool)> = vec![];
    if !s(a, "old_string").is_empty() || edits.is_none() {
        list.push((s(a, "old_string"), s(a, "new_string"), a["replace_all"].as_bool().unwrap_or(false)));
    }
    for e in edits.into_iter().flatten() {
        list.push((s(e, "old_string"), s(e, "new_string"), e["replace_all"].as_bool().unwrap_or(false)));
    }
    let many = list.len() > 1;
    let mut cur = text.to_string();
    let (mut total, mut notes) = (0, vec![]);
    for (i, (old, new, all)) in list.into_iter().enumerate() {
        let r = super::edit::apply(&cur, old, new, all).map_err(|e| {
            if many {
                format!("{}. değişiklik uygulanamadı; hiçbir değişiklik yazılmadı: {e}", i + 1)
            } else {
                e
            }
        })?;
        cur = r.text;
        total += r.count;
        if let Some(n) = r.note {
            notes.push(if many { format!("{}. değişiklik: {n}", i + 1) } else { n });
        }
    }
    Ok((cur, total, notes))
}

pub fn is_private_url(u: &str) -> bool {
    let Ok(url) = url::Url::parse(u) else { return false };
    match url.host() {
        Some(url::Host::Domain(d)) => {
            let d = d.to_lowercase();
            d == "localhost" || d.ends_with(".localhost") || d.ends_with(".local") || d.ends_with(".internal") || !d.contains('.')
        }
        Some(url::Host::Ipv4(ip)) => is_private_ip(&IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => is_private_ip(&IpAddr::V6(ip)),
        None => true,
    }
}

fn is_private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified() || v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]),
        IpAddr::V6(v) => v.is_loopback() || v.is_unspecified() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

// ----------------------------------------------------------------- arka plan süreçleri

pub struct BgProc {
    pub command: String,
    pub output: Arc<Mutex<String>>,
    pub kill: crate::proc::KillHandle,
    pub exited: Arc<Mutex<Option<Option<i32>>>>,
    pub session: String,
}

#[derive(Default)]
pub struct Background {
    procs: Mutex<HashMap<String, BgProc>>,
}

impl Background {
    pub fn kill_all(&self) {
        for (_, p) in self.procs.lock().unwrap().drain() {
            p.kill.kill_tree();
        }
    }

    pub fn list(&self) -> Vec<Value> {
        self.procs
            .lock()
            .unwrap()
            .iter()
            .map(|(id, p)| {
                json!({"id": id, "command": p.command, "running": p.exited.lock().unwrap().is_none(),
                       "exit_code": p.exited.lock().unwrap().flatten(), "session": p.session})
            })
            .collect()
    }

    /// Yeni arka plan işlemini kaydeder; kısa kimliğini döndürür.
    pub fn add(&self, p: BgProc) -> String {
        let id = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
        self.procs.lock().unwrap().insert(id.clone(), p);
        id
    }

    /// Bu sohbette aynı komutla hâlâ çalışan arka plan işlemi.
    pub fn running_same(&self, session: &str, command: &str) -> Option<String> {
        self.procs
            .lock()
            .unwrap()
            .iter()
            .find(|(_, p)| p.session == session && p.command.trim() == command.trim() && p.exited.lock().unwrap().is_none())
            .map(|(id, _)| id.clone())
    }

    pub fn kill(&self, id: &str) -> bool {
        if let Some(p) = self.procs.lock().unwrap().remove(id) {
            p.kill.kill_tree();
            return true;
        }
        false
    }
}

/// Ajanın her oturumda gördüğü (okuduğu, yazdığı, düzenlediği) dosyalar ve o andaki değiştirilme zamanları.
/// Var olan bir dosyanın üzerine, ajan onu görmeden ya da gördükten sonra dosya değişmişken yazılmasını önler.
#[derive(Default)]
pub struct SeenFiles(Mutex<HashMap<String, HashMap<PathBuf, Option<std::time::SystemTime>>>>);

impl SeenFiles {
    fn key(p: &Path) -> PathBuf {
        std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
    }

    fn mtime(p: &Path) -> Option<std::time::SystemTime> {
        std::fs::metadata(p).and_then(|m| m.modified()).ok()
    }

    pub fn mark(&self, session: &str, p: &Path) {
        self.0.lock().unwrap().entry(session.to_string()).or_default().insert(Self::key(p), Self::mtime(p));
    }

    /// Dosyanın bu oturumda görülen hâli hâlâ güncel mi?
    pub fn fresh(&self, session: &str, p: &Path) -> bool {
        let now = Self::mtime(p);
        self.0.lock().unwrap().get(session).and_then(|m| m.get(&Self::key(p))).is_some_and(|t| *t == now)
    }
}

// ----------------------------------------------------------------- yürütme

/// Aracı çalıştırır. Kullanıcı durdurunca ağ ve MCP istekleri beklenmeden bırakılır; ötekiler kendi temizliğini yapar
/// (komut kapatılır, tarayıcı ve alt ajan durur) ya da başladığı yazma işini bitirir.
pub async fn execute(ctx: &ToolCtx, name: &str, a: &Value) -> ToolResult {
    if !matches!(name, "web_search" | "fetch_url" | "read_document") && !name.starts_with("mcp__") {
        return run(ctx, name, a).await;
    }
    tokio::select! {
        r = run(ctx, name, a) => r,
        _ = ctx.cancel.cancelled() => ToolResult::err("İptal edildi."),
    }
}

async fn run(ctx: &ToolCtx, name: &str, a: &Value) -> ToolResult {
    let r = match name {
        "read_file" => read_file(ctx, a),
        "list_directory" => on_disk(|| list_directory(ctx, a)),
        "glob" => on_disk(|| glob_tool(ctx, a)),
        "grep" => on_disk(|| grep_tool(ctx, a)),
        "write_file" | "edit_file" => {
            let r = if name == "write_file" { write_file(ctx, a) } else { edit_file(ctx, a) };
            return match r {
                Ok(mut res) => {
                    // Yazılan dosyayı dilinin denetleyicisiyle denetle; hatalar aynı çıktıda modele gider.
                    let settings = ctx.core.settings();
                    if res.ok && settings.agent.check_after_edit {
                        let p = resolve_path(ctx, s(a, "path"));
                        let full = settings.agent.permission_mode == crate::config::PermissionMode::FullAuto;
                        tokio::select! {
                            extra = super::checks::after_write(&ctx.core.paths, &p, full) => {
                                if let Some(x) = extra {
                                    res.content.push_str(&x);
                                }
                            }
                            _ = ctx.cancel.cancelled() => {}
                        }
                    }
                    res
                }
                Err(e) => ToolResult::err(e),
            };
        }
        "run_command" => return run_command(ctx, a).await,
        "process" => process_tool(ctx, a).await,
        "web_search" => return web_search(ctx, a).await,
        "fetch_url" => return fetch_url(a).await,
        "browser" => return super::browse::execute(ctx, a).await,
        "schedule" => return crate::schedule::execute(ctx, a).await,
        "computer" => return super::computer::execute(ctx, a).await,
        "todo_write" => todo_write(ctx, a),
        "use_skill" => use_skill(ctx, a),
        "save_skill" => crate::skills::save(&ctx.core.paths.skills(), s(a, "name"), s(a, "description"), s(a, "content"))
            .map(|d| ToolResult::ok(format!("Skill kaydedildi: {}", d.display())))
            .map_err(|e| e.to_string()),
        "remember" => match &ctx.core.memory {
            Some(m) => m
                .add(s(a, "kind"), s(a, "content"), s(a, "tags"))
                .map(|id| ToolResult::ok(format!("Hafızaya kaydedildi (#{id}).")))
                .map_err(|e| e.to_string()),
            None => Err("hafıza kullanılamıyor".into()),
        },
        "recall" => Ok(match &ctx.core.memory {
            Some(m) => {
                let r = m.search(s(a, "query"), 8);
                if r.is_empty() {
                    ToolResult::ok("Hafızada ilgili kayıt bulunamadı.")
                } else {
                    ToolResult::ok(r.iter().map(|m| format!("- [{}] {}", m.kind, m.content)).collect::<Vec<_>>().join("\n"))
                }
            }
            None => ToolResult::err("hafıza kullanılamıyor"),
        }),
        "open_in_system" => {
            let raw = s(a, "path");
            let target = if raw.starts_with("http://") || raw.starts_with("https://") {
                raw.to_string()
            } else {
                resolve_path(ctx, raw).to_string_lossy().to_string()
            };
            open::that_detached(&target).map(|_| ToolResult::ok(format!("Açıldı: {target}"))).map_err(|e| e.to_string())
        }
        "read_document" => return read_document(ctx, a).await,
        "edit_document" => return edit_document(ctx, a).await,
        "spawn_agent" => return super::run_subagent(ctx, s(a, "task"), s(a, "mode") != "general").await,
        "uzmana_danis" => return super::run_expert(ctx, s(a, "gorev"), s(a, "alan"), s(a, "seviye")).await,
        // Çözülemeyen `mcp` çağrısı: hangi aracın nasıl çağrılacağı anlatılır (çözülebilen buraya asıl adıyla gelir).
        "mcp" => match ctx.core.mcp.resolve(a) {
            Err(e) => Err(e),
            Ok(_) => Err("Araç listesi az önce değişti; çağrıyı yinele.".into()),
        },
        n if n.starts_with("mcp__") => {
            return match ctx.core.mcp.call(n, a.clone()).await {
                Ok((text, is_err)) => {
                    let mut r = if is_err { ToolResult::err(text) } else { ToolResult::ok(text) };
                    r.untrusted = true;
                    r
                }
                Err(e) => ToolResult::err(e.to_string()),
            }
        }
        _ => Err(format!("Bilinmeyen araç: {name}. Yalnızca tanımlı araçları kullan.")),
    };
    r.unwrap_or_else(ToolResult::err)
}

fn read_file(ctx: &ToolCtx, a: &Value) -> Result<ToolResult, String> {
    let p = resolve_path(ctx, s(a, "path"));
    if p.is_dir() {
        return Err(format!("{} bir klasör; list_directory kullan.", p.display()));
    }
    let md = std::fs::metadata(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    if DOC_EXTS.contains(&ext_of(&p).as_str()) {
        return Err(format!("{} bir belge/medya dosyası; read_document kullan.", p.display()));
    }
    if md.len() > 20 << 20 {
        return Err(format!("Dosya çok büyük ({}); grep ile ara.", crate::util::human_bytes(md.len())));
    }
    let bytes = std::fs::read(&p).map_err(|e| e.to_string())?;
    if crate::util::looks_binary(&bytes) {
        return Err("İkili dosya; metin olarak okunamaz.".into());
    }
    let text = String::from_utf8_lossy(&bytes);
    let offset = a["offset"].as_u64().unwrap_or(1).max(1) as usize;
    let limit = a["limit"].as_u64().unwrap_or(2000).clamp(1, 5000) as usize;
    let total = text.lines().count();
    let mut out = String::new();
    for (i, line) in text.lines().enumerate().skip(offset - 1).take(limit) {
        out.push_str(&format!("{:>6}\t{}\n", i + 1, truncate_end(line, 2000)));
        if out.len() > 120_000 {
            out.push_str("… (çıktı sınırı)\n");
            break;
        }
    }
    if total == 0 {
        out = "(boş dosya)".into();
    } else if offset - 1 + limit < total {
        out.push_str(&format!("\n[{total} satırın {offset}-{} arası gösterildi; devamı için offset kullan]", (offset - 1 + limit).min(total)));
    }
    ctx.core.seen_files.mark(&ctx.session_id, &p);
    Ok(ToolResult::ok(out))
}

/// Büyük klasörlerde uzun sürebilen araç: o sırada öbür işler (ses, ekran, başka görevler) başka iş parçacıklarında sürer.
fn on_disk<T>(tool: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::current().runtime_flavor() {
        tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(tool),
        _ => tool(),
    }
}

/// Klasör taraması en çok bu kadar sürer (ör. bütün diskte arama).
const SCAN_LIMIT: Duration = Duration::from_secs(60);
const SCAN_NOTE: &str = "\n[Klasör çok büyük: arama 60 sn sonra kesildi, sonuçlar eksik olabilir. Daha dar bir klasör (path) ver.]";

fn list_directory(ctx: &ToolCtx, a: &Value) -> Result<ToolResult, String> {
    let raw = s(a, "path");
    let root = if raw.is_empty() { ctx.workspace.clone() } else { resolve_path(ctx, raw) };
    let depth = a["depth"].as_u64().unwrap_or(2).clamp(1, 4) as usize;
    let mut out = format!("{}\n", root.display());
    let mut count = 0;
    fn walk(dir: &Path, prefix: &str, depth: usize, max: usize, out: &mut String, count: &mut usize) {
        let Ok(entries) = crate::fsops::list_dir(dir) else { return };
        for e in entries {
            if *count >= 400 {
                out.push_str(&format!("{prefix}… (daha fazlası var)\n"));
                return;
            }
            *count += 1;
            if e.is_dir {
                out.push_str(&format!("{prefix}{}/\n", e.name));
                let heavy = ["node_modules", "target", ".git", "build", ".dart_tool", "__pycache__", ".venv", "dist"].contains(&e.name.as_str());
                if depth < max && !heavy {
                    walk(&e.path, &format!("{prefix}  "), depth + 1, max, out, count);
                }
            } else {
                out.push_str(&format!("{prefix}{} ({})\n", e.name, crate::util::human_bytes(e.size)));
            }
        }
    }
    if !root.is_dir() {
        return Err(format!("klasör bulunamadı: {}", root.display()));
    }
    walk(&root, "  ", 1, depth, &mut out, &mut count);
    Ok(ToolResult::ok(out))
}

fn glob_tool(ctx: &ToolCtx, a: &Value) -> Result<ToolResult, String> {
    let raw = s(a, "path");
    let root = if raw.is_empty() { ctx.workspace.clone() } else { resolve_path(ctx, raw) };
    let pat = s(a, "pattern").replace('\\', "/");
    let pat = if pat.contains('/') || pat.starts_with("**") { pat } else { format!("**/{pat}") };
    let m = globset::GlobBuilder::new(&pat).literal_separator(true).build().map_err(|e| e.to_string())?.compile_matcher();
    let mut hits: Vec<(std::time::SystemTime, PathBuf)> = vec![];
    let since = std::time::Instant::now();
    let mut cut = false;
    for e in ignore::WalkBuilder::new(&root).hidden(false).filter_entry(|e| e.file_name() != ".git").build().flatten() {
        cut = since.elapsed() > SCAN_LIMIT;
        if cut || ctx.cancel.is_cancelled() {
            break;
        }
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let rel = p.strip_prefix(&root).unwrap_or(p);
        let rel_s = rel.to_string_lossy().replace('\\', "/");
        if m.is_match(&rel_s) || (pat.starts_with("**/") && m.is_match(format!("/{rel_s}"))) {
            hits.push((e.metadata().ok().and_then(|m| m.modified().ok()).unwrap_or(std::time::UNIX_EPOCH), p.to_path_buf()));
        }
        if hits.len() > 5000 {
            break;
        }
    }
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    let note = if cut { SCAN_NOTE } else { "" };
    if hits.is_empty() {
        return Ok(ToolResult::ok(format!("Eşleşen dosya yok.{note}")));
    }
    let n = hits.len();
    let mut out: Vec<String> = hits.into_iter().take(300).map(|(_, p)| p.display().to_string()).collect();
    if n > 300 {
        out.push(format!("… toplam {n} dosya (ilk 300)"));
    }
    Ok(ToolResult::ok(out.join("\n") + note))
}

fn grep_tool(ctx: &ToolCtx, a: &Value) -> Result<ToolResult, String> {
    let raw = s(a, "path");
    let root = if raw.is_empty() { ctx.workspace.clone() } else { resolve_path(ctx, raw) };
    let max = a["max_results"].as_u64().unwrap_or(200).clamp(1, 1000) as usize;
    let include = Some(s(a, "include")).filter(|x| !x.is_empty());
    if root.is_file() {
        let re = regex::RegexBuilder::new(s(a, "pattern"))
            .case_insensitive(a["case_insensitive"].as_bool().unwrap_or(false))
            .build()
            .map_err(|e| e.to_string())?;
        let text = std::fs::read_to_string(&root).map_err(|e| e.to_string())?;
        let out: Vec<String> = text
            .lines()
            .enumerate()
            .filter(|(_, l)| re.is_match(l))
            .take(max)
            .map(|(i, l)| format!("{}:{}: {}", root.display(), i + 1, truncate_end(l.trim(), 300)))
            .collect();
        return Ok(ToolResult::ok(if out.is_empty() { "Eşleşme yok.".into() } else { out.join("\n") }));
    }
    let since = std::time::Instant::now();
    let stop = || ctx.cancel.is_cancelled() || since.elapsed() > SCAN_LIMIT;
    let mut hits = crate::fsops::search(&root, s(a, "pattern"), !a["case_insensitive"].as_bool().unwrap_or(false), include, max, &stop)
        .map_err(|e| format!("geçersiz düzenli ifade: {e}"))?;
    let cut = since.elapsed() > SCAN_LIMIT;
    // Klasör taramasında kimlik bilgisi/anahtar dosyaları ve FerIDE'nin sırları atlanır (okumaları ayrıca onay ister).
    let before = hits.len();
    hits.retain(|h| super::permissions::read_decision(&ctx.core.paths, &h.path).is_none());
    let skipped = before - hits.len();
    let mut note = if skipped > 0 { format!("\n({skipped} eşleşme gizli/kimlik bilgisi dosyasında olduğu için gösterilmedi.)") } else { String::new() };
    if cut {
        note.push_str(SCAN_NOTE);
    }
    if hits.is_empty() {
        return Ok(ToolResult::ok(format!("Eşleşme yok.{note}")));
    }
    Ok(ToolResult::ok(hits.iter().map(|h| format!("{}:{}: {}", h.path.display(), h.line, h.text)).collect::<Vec<_>>().join("\n") + &note))
}

fn write_file(ctx: &ToolCtx, a: &Value) -> Result<ToolResult, String> {
    let p = resolve_path(ctx, s(a, "path"));
    let content = a["content"].as_str().ok_or("content gerekli")?;
    // Var olan dosyanın üzerine, ajan onu bu oturumda görmeden ya da gördükten sonra dosya değişmişken yazılmaz
    // (yerel modeller kullanıcının dosyasını okumadan baştan yazabiliyor).
    if p.is_file() && !ctx.core.seen_files.fresh(&ctx.session_id, &p) {
        return Err(format!(
            "{} zaten var ve bu oturumda okumadın (ya da okuduktan sonra değişti). Üzerine yazmadan önce read_file ile \
             oku; küçük bir değişiklik için edit_file kullan.",
            p.display()
        ));
    }
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    ctx.core.sessions.checkpoint_file(&ctx.session_id, ctx.turn, &p).map_err(|e| e.to_string())?;
    crate::util::write_atomic(&p, content.as_bytes()).map_err(|e| e.to_string())?;
    ctx.core.seen_files.mark(&ctx.session_id, &p);
    let diff = unified_diff(&old, content, &p);
    Ok(ToolResult::ok(format!("Yazıldı: {} ({} satır)", p.display(), content.lines().count()))
        .with_ui(json!({"path": p, "diff": diff})))
}

fn edit_file(ctx: &ToolCtx, a: &Value) -> Result<ToolResult, String> {
    let p = resolve_path(ctx, s(a, "path"));
    let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let (new, n, notes) = apply_edit_args(&text, a)?;
    ctx.core.sessions.checkpoint_file(&ctx.session_id, ctx.turn, &p).map_err(|e| e.to_string())?;
    crate::util::write_atomic(&p, new.as_bytes()).map_err(|e| e.to_string())?;
    ctx.core.seen_files.mark(&ctx.session_id, &p);
    let diff = unified_diff(&text, &new, &p);
    let mut msg = format!("Düzenlendi: {} ({n} değişiklik)", p.display());
    if !notes.is_empty() {
        // Metin birebir uygulanmadı: model sonucu dosyayı yeniden okumadan görebilsin.
        for note in &notes {
            msg.push_str("\nNot: ");
            msg.push_str(note);
        }
        let lines: Vec<&str> = diff.lines().filter(|l| !l.starts_with("---") && !l.starts_with("+++")).collect();
        msg.push_str("\nYapılan değişiklik:\n");
        msg.push_str(&lines.iter().take(40).copied().collect::<Vec<_>>().join("\n"));
        if lines.len() > 40 {
            msg.push_str(&format!("\n… {} satır daha", lines.len() - 40));
        }
    }
    Ok(ToolResult::ok(msg).with_ui(json!({"path": p, "diff": diff})))
}

/// Komut ve çalıştırdığı .ps1/.bat/.cmd/.sh/.py betiklerinin içeriği.
fn with_scripts(command: &str, cwd: &Path) -> String {
    static SCRIPT: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"(?i)[^\s'"]+\.(ps1|bat|cmd|sh|py)\b"#).unwrap());
    let mut text = command.to_string();
    for m in SCRIPT.find_iter(command).take(8) {
        let p = m.as_str();
        // Git Bash yolları: /tmp/… → Geçici klasör, /c/… → C:\…
        let path = if let Some(rest) = p.strip_prefix("/tmp/") {
            std::env::temp_dir().join(rest)
        } else if p.len() > 3 && p.as_bytes()[0] == b'/' && p.as_bytes()[2] == b'/' && p.as_bytes()[1].is_ascii_alphabetic() {
            PathBuf::from(format!("{}:\\{}", &p[1..2], &p[3..]))
        } else {
            let pb = PathBuf::from(p);
            if pb.is_absolute() { pb } else { cwd.join(pb) }
        };
        if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 256 * 1024) {
            if let Ok(t) = std::fs::read_to_string(&path) {
                text.push('\n');
                text.push_str(&t);
            }
        }
    }
    text
}

/// Komut FerIDE'yi ya da ajanın model sunucusunu kapatır mı? `text`: bkz. `with_scripts`.
fn own_process_kill(ctx: &ToolCtx, text: &str) -> Option<&'static str> {
    // Ana model sunucusu da uzman model sunucusu da korunur (orkestratör + uzman).
    let app = std::process::id();
    super::permissions::kills_own_processes(text, ctx.core.llama.server_pid(), ctx.core.llama.status().port, app)
        .or_else(|| super::permissions::kills_own_processes(text, ctx.core.expert.server_pid(), ctx.core.expert.status().port, app))
}

async fn run_command(ctx: &ToolCtx, a: &Value) -> ToolResult {
    let command = s(a, "command");
    if command.trim().is_empty() {
        return ToolResult::err("command boş");
    }
    // Başka bir işletim sistemine ait komut (ör. Windows'ta sudo/apt/systemctl): çalıştırmadan karşılığını söyle.
    let os = super::oscmd::Os::current();
    if let Some(msg) = super::oscmd::foreign_command(command, os) {
        return ToolResult::err(msg);
    }
    let cwd = match s(a, "cwd") {
        "" => ctx.workspace.clone(),
        c => resolve_path(ctx, c),
    };
    if !cwd.is_dir() {
        return ToolResult::err(format!("çalışma klasörü yok: {}", cwd.display()));
    }
    let text = with_scripts(command, &cwd);
    if let Some(what) = super::permissions::changes_own_files(&text, &ctx.core.paths.data) {
        return ToolResult::err(format!(
            "Bu komut çalıştırılmadı: FerIDE'nin kendi {what} değiştiriyor ya da siliyor; seni çalıştıran FerIDE bozulurdu. Bir \
             iyileştirme deneyeceksen dosyaları çalışma klasörüne kopyala ve orada çalış; FerIDE'nin kendisinde değişiklik \
             gerekiyorsa kullanıcıya öner. (Bu dosyaları okumak ve oradaki programları çalıştırmak serbest.)"
        ));
    }
    // FerIDE'yi ya da ajanın kendi model sunucusunu kapatacak komut çalıştırılmaz (konuşma kopardı).
    if let Some(why) = own_process_kill(ctx, &text) {
        let server = if ctx.expert { &ctx.core.expert } else { &ctx.core.llama };
        let pid = server.server_pid();
        let port = server.status().port;
        return ToolResult::err(format!(
            "Bu komut çalıştırılmadı: {why}. Seni çalıştıran FerIDE model sunucusu da kapanır ve konuşma kopardı{}. \
             Başka bir llama-server'ı kapatman gerekiyorsa yalnızca onun PID'ini ver (Stop-Process -Id <PID> ya da \
             taskkill /PID <PID>){}. Çalışanları görmek için: powershell -NoProfile -Command \"Get-Process llama-server | \
             Select-Object Id, StartTime\"",
            match (pid, port) {
                (Some(p), Some(o)) => format!(" (PID {p}, port {o})"),
                (Some(p), None) => format!(" (PID {p})"),
                _ => String::new(),
            },
            pid.map(|p| format!("; {p} numaralı süreci kapatma")).unwrap_or_default()
        ));
    }
    // Windows'ta Git Bash: "2>nul" çıktıyı atmaz, silinemeyen bir "nul" dosyası oluşturur.
    let command: Cow<str> = if cfg!(windows) && ctx.shell.kind == crate::shell::ShellKind::Bash {
        crate::shell::fix_nul_redirects(command)
    } else {
        Cow::Borrowed(command)
    };
    let (prog, args) = ctx.shell.command_args(&command);
    let mut cmd = crate::proc::command(&ctx.core.paths, &prog, &args);
    cmd.current_dir(&cwd).env("FERIDE_AGENT", "1").env("GIT_TERMINAL_PROMPT", "0").env("PYTHONIOENCODING", "utf-8");
    if cfg!(windows) {
        cmd.env("CHERE_INVOKING", "1");
    }
    let background = a["background"].as_bool();
    // Aynı komut bu sohbette hâlâ çalışıyorsa (arka planda ya da süresi dolup arka plana alınmış) ikincisini başlatma:
    // port çakışır, bellek dolar. Ajan aynı sunucu komutunu saatlerce yeniden çalıştırıp duruyordu.
    if let Some(id) = ctx.core.background.running_same(&ctx.session_id, &command) {
        return ToolResult::err(format!(
            "Bu komut zaten arka planda çalışıyor (id: {id}); yeniden başlatılmadı. Çıktısını \
             process(action=output, id={id}, wait_secs=30) ile izle; yeniden başlatman gerekiyorsa önce \
             process(action=kill, id={id}) ile durdur."
        ));
    }
    // Sunucu ya da izleyici başlatan komut (llama-server, npm run dev, python -m http.server…) kendiliğinden bitmez.
    // Ön planda çalıştırılınca ajan zaman aşımına dek bekleyip "donuyor", sonra aynı komutu daha uzun sürelerle yeniden
    // deniyordu. Böyle görünen komut kısa bir süre beklenir; bitmezse durdurulmadan arka plana alınır (kısa süren
    // sorgular, ör. "Get-Process llama-server", her zamanki gibi sonuçlanır).
    let server_like = background != Some(true) && looks_like_server(&command);
    if background == Some(true) {
        cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let (mut child, kill) = match crate::proc::spawn(&mut cmd) {
            Ok(x) => x,
            Err(e) => return ToolResult::err(format!("komut başlatılamadı ({}): {e}", ctx.shell.display_name())),
        };
        let output = Arc::new(Mutex::new(String::new()));
        pump(child.stdout.take(), output.clone());
        pump(child.stderr.take(), output.clone());
        let (exited, _waiter) = watch_exit(child);
        let id = ctx.core.background.add(BgProc {
            command: command.to_string(),
            output: output.clone(),
            kill,
            exited: exited.clone(),
            session: ctx.session_id.clone(),
        });
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let first = output.lock().unwrap().clone();
        let state = match *exited.lock().unwrap() {
            None => "çalışıyor".to_string(),
            Some(c) => format!("bitti, çıkış kodu {}", c.map(|c| c.to_string()).unwrap_or("?".into())),
        };
        return ToolResult::ok(format!(
            "Arka planda başlatıldı (id: {id}, durum: {state}). Hazır olup olmadığını \
             process(action=output, id={id}, wait_secs=30) ile ya da sunucuya istek atarak denetle; aynı komutu yeniden \
             çalıştırma.\nİlk çıktı:\n{}",
            truncate_middle(&first, 3000)
        ));
    }
    // Ön planda bekleme süresi: ayar (varsayılan) ya da ajanın istediği, ama en fazla 15 dk (ayar daha uzunsa o).
    // Süre dolunca komut öldürülmez, arka plana alınır: uzun derleme/indirme boşa gitmez, ajan da saatlerce beklemez.
    let cap = ctx.settings.agent.command_timeout_secs.max(900);
    let mut timeout = a["timeout_secs"].as_u64().unwrap_or(ctx.settings.agent.command_timeout_secs).clamp(5, cap);
    if server_like {
        timeout = timeout.min(SERVER_GRACE_SECS);
    }
    cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let (mut child, kill) = match crate::proc::spawn(&mut cmd) {
        Ok(x) => x,
        Err(e) => return ToolResult::err(format!("komut başlatılamadı ({}): {e}", ctx.shell.display_name())),
    };
    let output = Arc::new(Mutex::new(String::new()));
    let pumps: Vec<_> = [pump(child.stdout.take(), output.clone()), pump(child.stderr.take(), output.clone())]
        .into_iter()
        .flatten()
        .collect();
    let (exited, mut waiter) = watch_exit(child);
    let code = tokio::select! {
        r = &mut waiter => r.ok().flatten(),
        _ = tokio::time::sleep(Duration::from_secs(timeout)) => {
            let so_far = output.lock().unwrap().clone();
            let id = ctx.core.background.add(BgProc {
                command: command.to_string(),
                output,
                kill,
                exited,
                session: ctx.session_id.clone(),
            });
            let text = truncate_middle(so_far.trim_end(), ctx.settings.agent.max_tool_output_chars);
            let why = if server_like {
                format!("Sürekli çalışan bir sunucu ya da izleyici gibi göründüğü için {timeout} sn sonra")
            } else {
                format!("{timeout} sn içinde bitmedi.")
            };
            return ToolResult {
                content: format!(
                    "çıkış kodu: yok (hâlâ çalışıyor)\n{}\n\n[{why} Durdurulmadı, arka plana alındı (id: {id}). Aynı \
                     komutu yeniden çalıştırma: çıktısını process(action=output, id={id}, wait_secs=60) ile izle (sunucuysa \
                     hazır olup olmadığını ona istek atarak da denetleyebilirsin); gerekmiyorsa process(action=kill, \
                     id={id}) ile durdur.]",
                    if text.trim().is_empty() { "(henüz çıktı yok)".to_string() } else { text }
                ),
                ok: true,
                untrusted: false,
                ui: Some(json!({"exit_code": null, "cwd": cwd, "background": id})),
                images: vec![],
            };
        }
        _ = ctx.cancel.cancelled() => {
            kill.kill_tree();
            return ToolResult::err("İptal edildi.");
        }
    };
    // Süreç bitti; çıktının kalanını topla. Arka planda kalan bir torun süreç boruyu açık tutabilir: en fazla 2 sn bekle.
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        for p in pumps {
            let _ = p.await;
        }
    })
    .await;
    drop(kill);
    let raw = output.lock().unwrap().clone();
    let mut text = truncate_middle(raw.trim_end(), ctx.settings.agent.max_tool_output_chars);
    if code != Some(0) {
        if let Some(hint) = super::oscmd::not_found_hint(&text, os) {
            text.push('\n');
            text.push_str(&hint);
        }
    }
    let code_txt = code.map(|c| c.to_string()).unwrap_or_else(|| "?".into());
    let body = format!("çıkış kodu: {code_txt}\n{}", if text.trim().is_empty() { "(çıktı yok)".into() } else { text });
    ToolResult { content: body, ok: code == Some(0), untrusted: false, ui: Some(json!({"exit_code": code, "cwd": cwd})), images: vec![] }
}

/// Bir çıktı akışını satır satır ortak metne ekler (UTF-8 değilse Windows kod sayfasıyla çözülür); metin çok büyürse
/// baştan kırpılır.
fn pump<R: tokio::io::AsyncRead + Send + Unpin + 'static>(
    stream: Option<R>,
    out: Arc<Mutex<String>>,
) -> Option<tokio::task::JoinHandle<()>> {
    let stream = stream?;
    Some(tokio::spawn(async move {
        use tokio::io::AsyncBufReadExt;
        let mut reader = tokio::io::BufReader::new(stream);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let text = crate::proc::decode_output(&line);
                    let mut o = out.lock().unwrap();
                    o.push_str(&text);
                    if o.len() > 200_000 {
                        let cut = o.len() - 150_000;
                        let cut = (cut..o.len()).find(|i| o.is_char_boundary(*i)).unwrap_or(o.len());
                        o.drain(..cut);
                    }
                }
            }
        }
    }))
}

/// Sürecin bitişini izler: çıkış kodu paylaşılan alana yazılır (arka plan listesi için) ve görevden de döner.
#[allow(clippy::type_complexity)]
fn watch_exit(mut child: tokio::process::Child) -> (Arc<Mutex<Option<Option<i32>>>>, tokio::task::JoinHandle<Option<i32>>) {
    let exited = Arc::new(Mutex::new(None));
    let ex = exited.clone();
    let handle = tokio::spawn(async move {
        let st = child.wait().await.ok().and_then(|s| s.code());
        *ex.lock().unwrap() = Some(st);
        st
    });
    (exited, handle)
}

/// Sunucu ya da izleyici gibi görünen komutun ön planda beklendiği en uzun süre (sn); sonra arka plana alınır.
const SERVER_GRACE_SECS: u64 = 20;

/// Kendiliğinden bitmeyen (sunucu, izleyici) bir süreç başlatan komut mu? Yardım/sürüm sorguları ve kurulumlar hariç.
pub fn looks_like_server(command: &str) -> bool {
    static SERVER: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)(\bllama-server\b|\bollama\s+serve\b|\bvllm\s+serve\b|\bkoboldcpp\b|\bwhisper-server\b",
            r"|\bhttp\.server\b|\buvicorn\b|\bgunicorn\b|\bhypercorn\b|\bflask\s+run\b|\brunserver\b|\bstreamlit\s+run\b",
            r"|\bjupyter(-lab|\s+lab|\s+notebook)\b|\btensorboard\b|\bmain\.py\b.*\s--listen\b",
            r"|\b(npm|pnpm|bun|yarn)\s+(run\s+)?(dev|start|serve|watch)\b|\bnext\s+(dev|start)\b|\bng\s+serve\b",
            r"|\bvite\s*($|[;&|]|\s+(dev|serve|preview)\b|\s+--)|\bwebpack(-dev-server|\s+serve)\b|\bnodemon\b",
            r"|\bhttp-server\b|\blive-server\b|\bserve\s+-s\b|\bphp\s+-S\b|\bhugo\s+server\b|\bmkdocs\s+serve\b",
            r"|\bjekyll\s+serve\b|\btail\b[^|;&]*\s(-[a-z]*f[a-z]*|--follow)\b|\bGet-Content\b.*\s-Wait\b",
            r"|\bcargo\s+watch\b|\s--watch(=true)?(\s|$)|\bping\b.*\s-t\b|\bdocker(-compose|\s+compose)\s+up\b)"
        ))
        .unwrap()
    });
    static QUICK: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| {
            Regex::new(concat!(
                r"(?i)\s(--help|--version|--list-devices|-h)(\s|$)",
                r"|\b(pip3?|uv\s+pip|uv|npm|pnpm|yarn|bun|cargo|winget|choco|scoop|apt(-get)?|brew|conda)\s+(install|i|add)\b"
            ))
            .unwrap()
        });
    if QUICK.is_match(command) || !SERVER.is_match(command) {
        return false;
    }
    // "docker compose up -d" zaten arka planda çalışır.
    let lc = command.to_lowercase();
    !(lc.contains("compose") && (lc.contains(" -d") || lc.contains("--detach")))
}

async fn process_tool(ctx: &ToolCtx, a: &Value) -> Result<ToolResult, String> {
    let bg = &ctx.core.background;
    match s(a, "action") {
        "list" => Ok(ToolResult::ok(serde_json::to_string_pretty(&bg.list()).unwrap_or_default())),
        "output" => {
            // İstenirse süreç bitene ya da süre dolana kadar bekle: sık sık sorup durmak yerine (ör. model yüklenirken).
            let wait = a["wait_secs"].as_u64().unwrap_or(0).min(600);
            if wait > 0 {
                let until = std::time::Instant::now() + Duration::from_secs(wait);
                loop {
                    let done = bg.procs.lock().unwrap().get(s(a, "id")).is_none_or(|p| p.exited.lock().unwrap().is_some());
                    if done || std::time::Instant::now() >= until {
                        break;
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                        _ = ctx.cancel.cancelled() => return Err("İptal edildi.".into()),
                    }
                }
            }
            let g = bg.procs.lock().unwrap();
            let p = g.get(s(a, "id")).ok_or("böyle bir arka plan işlemi yok")?;
            let out = p.output.lock().unwrap().clone();
            let status = match *p.exited.lock().unwrap() {
                None => "çalışıyor".to_string(),
                Some(c) => format!("bitti (çıkış kodu {})", c.map(|c| c.to_string()).unwrap_or("?".into())),
            };
            Ok(ToolResult::ok(format!("durum: {status}\n{}", truncate_middle(&out, ctx.settings.agent.max_tool_output_chars))))
        }
        "kill" => Ok(if bg.kill(s(a, "id")) { ToolResult::ok("Durduruldu.") } else { ToolResult::err("böyle bir işlem yok") }),
        _ => Err("action: list | output | kill".into()),
    }
}

/// Arama sitesi robot denetimi gösterdiyse bu süre boyunca ona yeniden sorulmaz: her arama boşuna beklemesin, site de
/// zorlanmasın.
const SEARCH_PAUSE: Duration = Duration::from_secs(15 * 60);

async fn web_search(ctx: &ToolCtx, a: &Value) -> ToolResult {
    static REFUSED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let q = s(a, "query").trim();
    if q.is_empty() {
        return ToolResult::err("query boş: ne aranacağını yaz");
    }
    let max = a["max_results"].as_u64().unwrap_or(8).clamp(1, 20) as usize;
    let mut found = vec![];
    let mut why = String::new();
    let mut refused = REFUSED.lock().unwrap().is_some_and(|t| t.elapsed() < SEARCH_PAUSE);
    if !refused {
        let client = reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130 Safari/537.36")
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap();
        match client.post("https://html.duckduckgo.com/html/").form(&[("q", q), ("kl", "tr-tr")]).send().await {
            Ok(r) => {
                let code = r.status().as_u16();
                found = parse_ddg(&r.text().await.unwrap_or_default(), max);
                // Robot denetimi 202 ile gelir; 403 ve 429 da "şimdilik arama yapma" demektir.
                refused = found.is_empty() && matches!(code, 202 | 403 | 429);
                if refused {
                    *REFUSED.lock().unwrap() = Some(std::time::Instant::now());
                }
            }
            Err(e) => why = format!("arama sitesine ulaşılamadı: {e}"),
        }
    }
    if found.is_empty() {
        // Yedek: Python ddgs (belge paketi kuruluysa).
        let py = ctx.core.paths.pyenv_python();
        let script = ctx.core.paths.resources().join("python").join("search_engine.py");
        if py.is_file() && script.is_file() {
            let args = [script.to_string_lossy().into(), q.to_string(), max.to_string()];
            let mut c = crate::proc::command(&ctx.core.paths, &py.to_string_lossy(), &args);
            if let Ok((Some(0), out, _, _)) = crate::proc::run_capture(&mut c, Duration::from_secs(40)).await {
                match parse_ddgs(&out, max) {
                    Ok(r) => found = r,
                    Err(e) if why.is_empty() => why = e,
                    Err(_) => {}
                }
            }
        }
    }
    if found.is_empty() {
        let mut msg = String::from("Arama sonuç vermedi");
        if refused {
            msg += "; arama sitesi bu bilgisayardan gelen aramaları şu an robot denetimine alıyor (bir süre sonra geçer)";
        }
        if !why.is_empty() {
            msg += &format!(" ({})", crate::util::truncate_end(&why, 200));
        }
        msg += ". Daha kısa ve genel sözcüklerle bir kez daha dene; olmazsa bilginin bulunduğu sitenin adresini fetch_url ile oku";
        if ctx.depth == 0 && ctx.core.browser.available(&ctx.settings.browser) {
            msg += " ya da browser aracıyla o siteyi aç";
        }
        return ToolResult::err(msg + ".");
    }
    let text = found
        .iter()
        .enumerate()
        .map(|(i, (t, u, sn))| format!("{}. {t}\n   {u}\n   {}", i + 1, crate::util::truncate_end(sn, 600)))
        .collect::<Vec<_>>()
        .join("\n\n");
    ToolResult::ok(text).untrusted()
}

/// `search_engine.py` çıktısı: başlık, adres, özet listesi ya da hata.
fn parse_ddgs(out: &str, max: usize) -> Result<Vec<(String, String, String)>, String> {
    let rows: Vec<Value> = out.lines().rev().find_map(|l| serde_json::from_str(l.trim()).ok()).ok_or("yedek arama anlaşılmaz yanıt verdi")?;
    if let Some(e) = rows.iter().find_map(|r| r["error"].as_str()) {
        return Err(e.to_string());
    }
    let text = |r: &Value, k: &str| r[k].as_str().unwrap_or("").trim().to_string();
    Ok(rows.iter().map(|r| (text(r, "title"), text(r, "href"), text(r, "body"))).filter(|r| r.1.starts_with("http")).take(max).collect())
}

pub fn parse_ddg(html: &str, max: usize) -> Vec<(String, String, String)> {
    let a_re = Regex::new(r#"(?s)<a[^>]*class="result__a"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#).unwrap();
    let sn_re = Regex::new(r#"(?s)class="result__snippet"[^>]*>(.*?)</a>"#).unwrap();
    let tag = Regex::new(r"<[^>]+>").unwrap();
    let clean = |s: &str| html_unescape(&tag.replace_all(s, "")).trim().to_string();
    let snippets: Vec<String> = sn_re.captures_iter(html).map(|c| clean(&c[1])).collect();
    a_re.captures_iter(html)
        .enumerate()
        .filter_map(|(i, c)| {
            let mut href = html_unescape(&c[1]);
            if let Some(pos) = href.find("uddg=") {
                let enc = href[pos + 5..].split('&').next().unwrap_or("");
                href = url::form_urlencoded::parse(format!("x={enc}").as_bytes()).next().map(|(_, v)| v.to_string()).unwrap_or(href);
            }
            if href.starts_with("//") {
                href = format!("https:{href}");
            }
            if href.contains("duckduckgo.com/y.js") {
                return None; // reklam
            }
            Some((clean(&c[2]), href, snippets.get(i).cloned().unwrap_or_default()))
        })
        .take(max)
        .collect()
}

fn html_unescape(s: &str) -> String {
    s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#x27;", "'").replace("&#39;", "'").replace("&nbsp;", " ")
}

async fn fetch_url(a: &Value) -> ToolResult {
    let u = s(a, "url");
    let Ok(url) = url::Url::parse(u) else { return ToolResult::err("geçersiz adres") };
    if url.scheme() != "http" && url.scheme() != "https" {
        return ToolResult::err("yalnızca http/https adresleri okunabilir");
    }
    let start_private = is_private_url(u);
    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (compatible; FerIDE/5.4)")
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::custom(move |att| {
            if att.previous().len() > 5 {
                att.error("çok fazla yönlendirme")
            } else if !start_private && is_private_url(att.url().as_str()) {
                att.error("yerel ağa yönlendirme engellendi")
            } else {
                att.follow()
            }
        }))
        .build()
        .unwrap();
    let resp = match client.get(url.clone()).send().await {
        Ok(r) => r,
        Err(e) => return ToolResult::err(format!("sayfa alınamadı: {e}")),
    };
    let status = resp.status();
    let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    use futures::StreamExt;
    while let Some(Ok(chunk)) = stream.next().await {
        body.extend_from_slice(&chunk);
        if body.len() > 5 << 20 {
            break;
        }
    }
    let max = a["max_chars"].as_u64().unwrap_or(20_000).clamp(1000, 100_000) as usize;
    let text = if ctype.contains("html") || body.starts_with(b"<!") || body.starts_with(b"<html") {
        html2text::from_read(&body[..], 110).unwrap_or_else(|_| String::from_utf8_lossy(&body).into_owned())
    } else if ctype.contains("json") || ctype.starts_with("text/") || ctype.contains("xml") {
        String::from_utf8_lossy(&body).into_owned()
    } else {
        return ToolResult::err(format!("metin olmayan içerik ({ctype}); dosyayı indirip read_document kullanın"));
    };
    ToolResult::ok(format!("HTTP {status} — {url}\n\n{}", truncate_middle(&text, max))).untrusted()
}

fn todo_write(ctx: &ToolCtx, a: &Value) -> Result<ToolResult, String> {
    let todos: Vec<crate::sessions::Todo> = serde_json::from_value(a["todos"].clone()).map_err(|e| format!("todos biçimi hatalı: {e}"))?;
    ctx.core.sessions.set_todos(&ctx.session_id, &todos).map_err(|e| e.to_string())?;
    ctx.core.events.emit("agent", json!({"session": ctx.session_id, "kind": "todos", "todos": todos}));
    let done = todos.iter().filter(|t| t.status == "completed").count();
    Ok(ToolResult::ok(format!("Liste güncellendi ({done}/{} tamamlandı).", todos.len())))
}

fn use_skill(ctx: &ToolCtx, a: &Value) -> Result<ToolResult, String> {
    let want = s(a, "name").trim().to_lowercase();
    let skills = ctx.core.skills();
    let sk = skills
        .iter()
        .find(|k| k.name.to_lowercase() == want)
        .or_else(|| skills.iter().find(|k| k.name.to_lowercase().contains(&want) || want.contains(&k.name.to_lowercase())))
        .ok_or_else(|| format!("Skill bulunamadı: {want}. Mevcutlar: {}", skills.iter().map(|k| k.name.as_str()).collect::<Vec<_>>().join(", ")))?;
    if !sk.enabled {
        return Err(format!("'{}' skill'i kullanıcı tarafından kapatılmış.", sk.name));
    }
    crate::skills::load(sk).map(ToolResult::ok).map_err(|e| e.to_string())
}

fn python_ready(ctx: &ToolCtx) -> Result<PathBuf, String> {
    let py = ctx.core.paths.pyenv_python();
    if !py.is_file() || !ctx.core.paths.pyenv().join(".feride-docs").exists() {
        return Err("Belge stüdyosu kurulu değil. Kullanıcıdan Ayarlar > Kurulum > \"Belge ve CAD stüdyosu\"nu kurmasını isteyin.".into());
    }
    Ok(py)
}

async fn read_document(ctx: &ToolCtx, a: &Value) -> ToolResult {
    let py = match python_ready(ctx) {
        Ok(p) => p,
        Err(e) => return ToolResult::err(e),
    };
    let p = resolve_path(ctx, s(a, "path"));
    if !p.is_file() {
        return ToolResult::err(format!("dosya yok: {}", p.display()));
    }
    let script = ctx.core.paths.resources().join("python").join("file_parser.py");
    let mut c = crate::proc::command(&ctx.core.paths, &py.to_string_lossy(), &[script.to_string_lossy().into(), p.to_string_lossy().into()]);
    c.env("PYTHONIOENCODING", "utf-8").env("FERIDE_ROOT", ctx.core.paths.voice());
    match crate::proc::run_capture(&mut c, Duration::from_secs(600)).await {
        Ok((_, out, err, _)) => match py_json(&out) {
            Some(j) if j["success"].as_bool() == Some(false) => {
                ToolResult::err(j["error"].as_str().unwrap_or("belge okunamadı").to_string())
            }
            Some(j) => {
                let content = j["content"].as_str().map(String::from).unwrap_or_else(|| j.to_string());
                let mut meta = j.clone();
                if let Some(o) = meta.as_object_mut() {
                    o.remove("content");
                }
                ToolResult::ok(format!(
                    "{}\n\n{}",
                    truncate_end(&meta.to_string(), 1500),
                    truncate_middle(&content, ctx.settings.agent.max_tool_output_chars.max(30_000))
                ))
                .untrusted()
            }
            None => ToolResult::err(truncate_middle(&format!("{out}\n{err}"), 4000)),
        },
        Err(e) => ToolResult::err(e.to_string()),
    }
}

/// Python betiğinin son JSON satırı.
fn py_json(out: &str) -> Option<Value> {
    out.lines().rev().find(|l| l.trim_start().starts_with('{')).and_then(|l| serde_json::from_str(l).ok())
}

async fn edit_document(ctx: &ToolCtx, a: &Value) -> ToolResult {
    let py = match python_ready(ctx) {
        Ok(p) => p,
        Err(e) => return ToolResult::err(e),
    };
    let mut spec = a.clone();
    for k in ["input_path", "output_path"] {
        if let Some(v) = a[k].as_str().filter(|v| !v.is_empty()) {
            spec[k] = json!(resolve_path(ctx, v));
        }
    }
    if let Some(list) = a["input_paths"].as_array() {
        spec["input_paths"] = json!(list.iter().filter_map(|v| v.as_str()).map(|v| resolve_path(ctx, v)).collect::<Vec<_>>());
    }
    let out_path = resolve_path(ctx, s(a, "output_path"));
    if let Err(e) = ctx.core.sessions.checkpoint_file(&ctx.session_id, ctx.turn, &out_path) {
        return ToolResult::err(e.to_string());
    }
    let script = ctx.core.paths.resources().join("python").join("file_studio.py");
    let tmp = ctx.core.paths.run().join(format!("spec-{}.json", uuid::Uuid::new_v4().simple()));
    if let Err(e) = std::fs::write(&tmp, spec.to_string()) {
        return ToolResult::err(e.to_string());
    }
    let mut c = crate::proc::command(
        &ctx.core.paths,
        &py.to_string_lossy(),
        &[script.to_string_lossy().into(), "--spec-file".into(), tmp.to_string_lossy().into()],
    );
    c.env("PYTHONIOENCODING", "utf-8");
    let r = crate::proc::run_capture(&mut c, Duration::from_secs(600)).await;
    let _ = std::fs::remove_file(&tmp);
    match r {
        Ok((_, out, err, _)) => match py_json(&out) {
            Some(j) if j["success"].as_bool() == Some(true) => {
                ToolResult::ok(truncate_middle(&j.to_string(), 8000)).with_ui(json!({"path": out_path}))
            }
            Some(j) => ToolResult::err(j["error"].as_str().unwrap_or("işlem başarısız").to_string()),
            None => ToolResult::err(truncate_middle(&format!("{out}\n{err}"), 4000)),
        },
        Err(e) => ToolResult::err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seen_files_guard_overwrites() {
        let d = std::env::temp_dir().join(format!("feride-seen-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.txt");
        std::fs::write(&f, "eski").unwrap();
        let seen = SeenFiles::default();
        assert!(!seen.fresh("s1", &f), "okunmamış dosya güncel sayılmamalı");
        seen.mark("s1", &f);
        assert!(seen.fresh("s1", &f));
        assert!(!seen.fresh("s2", &f), "başka oturumun gördüğü sayılmaz");
        // Dosya sonradan (ör. kullanıcı ya da bir komut) değişirse yeniden okunmalı.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(later).unwrap();
        assert!(!seen.fresh("s1", &f));
        // Aynı dosyanın farklı yazılışı (./a.txt) aynı kayda düşer.
        seen.mark("s1", &d.join(".").join("a.txt"));
        assert!(seen.fresh("s1", &f));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn edit_args_apply_all_or_nothing() {
        let t = "a = 1\nb = 2\n";
        let a = json!({"edits": [{"old_string": "a = 1", "new_string": "a = 10"}, {"old_string": "b = 2", "new_string": "b = 20"}]});
        let (n, c, notes) = apply_edit_args(t, &a).unwrap();
        assert_eq!((n.as_str(), c, notes.len()), ("a = 10\nb = 20\n", 2, 0));
        // İkincisi bulunamazsa hiçbiri uygulanmaz ve hangi değişiklik olduğu söylenir.
        let a = json!({"edits": [{"old_string": "a = 1", "new_string": "a = 10"}, {"old_string": "yok", "new_string": "x"}]});
        let e = apply_edit_args(t, &a).unwrap_err();
        assert!(e.starts_with("2. değişiklik uygulanamadı; hiçbir değişiklik yazılmadı"), "{e}");
        // Tek değişiklik: eski biçim.
        let (n, _, _) = apply_edit_args(t, &json!({"old_string": "b = 2", "new_string": "b = 3"})).unwrap();
        assert_eq!(n, "a = 1\nb = 3\n");
        assert!(apply_edit_args(t, &json!({})).unwrap_err().contains("boş olamaz"));
    }

    #[test]
    fn edits() {
        let t = "a\nfn x() {}\nb\nfn x() {}\n";
        assert!(apply_edit(t, "fn x() {}", "fn y() {}", false).unwrap_err().contains("2 kez"));
        let (n, c) = apply_edit(t, "fn x() {}", "fn y() {}", true).unwrap();
        assert_eq!(c, 2);
        assert!(!n.contains("fn x"));
        let crlf = "satır1\r\nsatır2\r\n";
        let (n, _) = apply_edit(crlf, "satır1\nsatır2", "A\nB", false).unwrap();
        assert_eq!(n, "A\r\nB\r\n");
        assert!(apply_edit("x", "yok", "z", false).is_err());
    }

    #[test]
    fn private_urls() {
        for u in ["http://localhost:8080", "http://127.0.0.1/", "http://192.168.1.5", "http://10.0.0.1", "http://[::1]/", "http://router/", "http://169.254.169.254/latest"] {
            assert!(is_private_url(u), "{u}");
        }
        for u in ["https://example.com", "https://8.8.8.8/", "https://docs.rs/x"] {
            assert!(!is_private_url(u), "{u}");
        }
    }

    #[test]
    fn ddg_parse() {
        let html = r#"<div class="result"><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.rust-lang.org%2Ftr&amp;rut=x">Rust <b>Dili</b></a>
            <a class="result__snippet" href="x">Güvenilir &amp; hızlı</a></div>"#;
        let r = parse_ddg(html, 5);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, "Rust Dili");
        assert_eq!(r[0].1, "https://www.rust-lang.org/tr");
        assert_eq!(r[0].2, "Güvenilir & hızlı");
        // Yedek arama: sonuçlar okunur biçimde gelir, hatası sonuç sanılmaz.
        let r = parse_ddgs("uyarı\n[{\"title\": \"\\u0130stanbul\", \"href\": \"https://a.example\", \"body\": \"Ya\\u011fmur\"}, {\"title\": \"adressiz\"}, {\"title\": \"yarım adres\", \"href\": \"/go/x\"}]\n", 5);
        assert_eq!(r.unwrap(), [("İstanbul".to_string(), "https://a.example".to_string(), "Yağmur".to_string())]);
        assert!(parse_ddgs("[{\"error\": \"Arama hatası: No results found.\"}]", 5).unwrap_err().contains("No results"));
        assert!(parse_ddgs("", 5).is_err());
    }
}
