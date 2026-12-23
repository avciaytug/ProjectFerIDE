//! Kısa görev raporu: FerIDE dışından (MCP sunucusu üzerinden, ör. Claude Code) verilen görevlerin durumu.
//!
//! Rapor bilerek kısadır, çünkü onu okuyan istemcinin (bulut modeli) kullanım hakkı sınırlıdır: ajanın son yanıtı
//! (en fazla ~300 kelime; uzun kod blokları kısaltılır), değişen dosyaların yalnızca yolları, görev sürüyorsa son
//! adımlar, yapılacaklar ve onay bekleyen işlemler. Dosya içeriği rapora hiçbir zaman eklenmez.

use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

use super::Outcome;
use crate::config::PermissionMode;
use crate::core::Core;
use crate::sessions::{content_text, ChangedFile, SessionMeta, Todo};
use crate::util::truncate_end;

/// Son yanıtın varsayılan kelime sınırı.
pub const DEFAULT_MAX_WORDS: usize = 300;
/// Bundan uzun kod blokları kısaltılır (yanıtın içinde dosya içeriği dönmesin).
const CODE_MAX_LINES: usize = 12;
/// Kısaltılan kod bloğunun baştan korunan satırları.
const CODE_KEEP_LINES: usize = 4;
/// Görev sürerken gösterilen son adım sayısı.
const RECENT_STEPS: usize = 5;
/// Raporda en fazla bu kadar değişen dosya listelenir.
const MAX_FILES: usize = 30;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct FileChange {
    /// Çalışma klasörüne göreli yol (dışındaysa tam yol).
    pub path: String,
    /// yeni | değişti | silindi
    pub kind: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct PendingApproval {
    pub id: String,
    pub summary: String,
    pub reason: String,
    /// Onay değil, "ajan seni bekliyor" kartı (ör. tarayıcıda giriş yapılması).
    pub wait: bool,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct TodoSummary {
    pub done: usize,
    pub total: usize,
    pub current: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub session: String,
    pub title: String,
    pub workspace: Option<PathBuf>,
    pub turn: u32,
    /// running | completed | error | cancelled | loop | repetition | max_steps | length | unknown
    pub state: String,
    pub error: Option<String>,
    /// Sürüyorsa geçen süre, bittiyse turun süresi (biliniyorsa).
    pub seconds: Option<f64>,
    /// Model adımı sayısı (biliniyorsa).
    pub steps: Option<u32>,
    /// Ajanın son yanıtı (kısaltılmış). Görev sürerken yok.
    pub reply: Option<String>,
    pub reply_truncated: bool,
    pub changed: Vec<FileChange>,
    /// Listeye sığmayan değişen dosya sayısı.
    pub changed_more: usize,
    /// Görev sürerken son araç adımları.
    pub recent_steps: Vec<String>,
    pub todos: Option<TodoSummary>,
    pub approvals: Vec<PendingApproval>,
    pub permission_mode: String,
}

/// Çalışan turun bilgisi (`Run`'dan).
pub struct RunInfo {
    pub seconds: f64,
    pub steps: u32,
    pub pending: Vec<Value>,
}

/// Raporun girdileri (çekirdekten toplanır; testler doğrudan verir).
pub struct Inputs<'a> {
    pub meta: &'a SessionMeta,
    pub messages: &'a [Value],
    pub changed: Vec<ChangedFile>,
    pub run: Option<RunInfo>,
    pub outcome: Option<Outcome>,
    pub todos: Vec<Todo>,
    pub mode: PermissionMode,
    pub max_words: usize,
}

/// Oturumun son turu için rapor.
pub fn build(core: &Core, session: &str, max_words: usize) -> anyhow::Result<Report> {
    if !crate::sessions::valid_id(session) {
        anyhow::bail!("Geçersiz oturum kimliği: {session}");
    }
    let meta = core.sessions.meta(session).map_err(|_| anyhow::anyhow!("FerIDE'de böyle bir oturum yok: {session}"))?;
    let messages = core.sessions.messages(session)?;
    let run = core.runs.lock().unwrap().get(session).map(|r| RunInfo {
        seconds: r.started.elapsed().as_secs_f64(),
        steps: r.usage.lock().unwrap().steps,
        pending: r.pending.lock().unwrap().clone(),
    });
    let outcome = core.outcomes.lock().unwrap().get(session).filter(|o| o.turn == meta.turns).cloned();
    Ok(assemble(Inputs {
        meta: &meta,
        changed: core.sessions.changed_files(session, meta.turns),
        messages: &messages,
        run,
        outcome,
        todos: core.sessions.todos(session),
        mode: core.settings().agent.permission_mode,
        max_words,
    }))
}

pub fn assemble(i: Inputs) -> Report {
    let ws = i.meta.workspace.as_deref();
    let turn_msgs = last_turn(i.messages);
    let running = i.run.is_some();
    let (state, error, seconds, steps) = match (&i.run, &i.outcome) {
        (Some(r), _) => ("running".to_string(), None, Some(r.seconds), Some(r.steps)),
        (None, Some(o)) => (o.reason.clone(), o.error.clone(), Some(o.seconds), Some(o.steps)),
        // Sonuç bellekte yok (ör. FerIDE yeniden başlatıldı): yanıta bakarak tahmin et.
        (None, None) => (if final_reply(turn_msgs).is_some() { "completed" } else { "unknown" }.to_string(), None, None, None),
    };
    let (reply, reply_truncated) = if running {
        (None, false)
    } else {
        match final_reply(turn_msgs).or_else(|| last_assistant_text(turn_msgs)) {
            Some(t) => {
                // Uzun kod blokları kısaltıldıysa da yanıtın tamamı yalnızca FerIDE'dedir.
                let (collapsed, shortened) = collapse_code_flag(&t);
                let (t, cut) = limit_words(&collapsed, i.max_words);
                (Some(t), cut || shortened)
            }
            None => (None, false),
        }
    };
    let mut changed: Vec<FileChange> = i
        .changed
        .iter()
        .filter_map(|c| {
            let exists = c.path.exists();
            let kind = match (c.created, exists) {
                (true, true) => "yeni",
                (true, false) => return None, // oluşturulup sonra silinmiş: değişiklik yok
                (false, true) => "değişti",
                (false, false) => "silindi",
            };
            Some(FileChange { path: rel_path(&c.path, ws), kind })
        })
        .collect();
    let changed_more = changed.len().saturating_sub(MAX_FILES);
    changed.truncate(MAX_FILES);
    let recent_steps = if running { recent_steps(turn_msgs, ws, RECENT_STEPS) } else { vec![] };
    let todos = (!i.todos.is_empty()).then(|| TodoSummary {
        done: i.todos.iter().filter(|t| t.status == "completed").count(),
        total: i.todos.len(),
        current: i.todos.iter().find(|t| t.status == "in_progress").map(|t| truncate_end(&t.content, 120)),
    });
    let approvals = i
        .run
        .as_ref()
        .map(|r| {
            r.pending
                .iter()
                .map(|c| PendingApproval {
                    id: c["id"].as_str().unwrap_or("").to_string(),
                    summary: truncate_end(c["summary"].as_str().unwrap_or(""), 240),
                    reason: c["reason"].as_str().unwrap_or("").to_string(),
                    wait: c["wait"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    Report {
        session: i.meta.id.clone(),
        title: i.meta.title.clone(),
        workspace: i.meta.workspace.clone(),
        turn: i.meta.turns,
        state,
        error,
        seconds,
        steps,
        reply,
        reply_truncated,
        changed,
        changed_more,
        recent_steps,
        todos,
        approvals,
        permission_mode: mode_label(i.mode).to_string(),
    }
}

pub fn mode_label(m: PermissionMode) -> &'static str {
    match m {
        PermissionMode::Plan => "Plan (salt okunur)",
        PermissionMode::Ask => "Her işlemde sor",
        PermissionMode::AutoEdit => "Düzenlemelere izin ver",
        PermissionMode::FullAuto => "Tam otonom",
    }
}

fn state_label(state: &str) -> &'static str {
    match state {
        "running" => "sürüyor",
        "completed" => "tamamlandı",
        "error" => "hatayla bitti",
        "cancelled" => "durduruldu",
        "loop" => "durdu: ajan aynı işlemleri sonuç alamadan tekrarlayıp döngüye girdi",
        "repetition" => "durdu: model takılıp aynı şeyi tekrar tekrar yazmaya başladı",
        "max_steps" => "durdu: en fazla adım sayısına ulaşıldı (sürdürmek için aynı oturuma yeni görev verin)",
        "length" => "bitti, ama son yanıt uzunluk sınırında kesildi",
        _ => "bitmiş; sonucu bilinmiyor (FerIDE bu arada yeniden başlatılmış olabilir)",
    }
}

impl Report {
    /// İstemciye (Claude) giden düz metin.
    pub fn to_text(&self) -> String {
        let mut out = format!("FerIDE görevi {} — oturum {}", state_label(&self.state), self.session);
        let mut facts = vec![format!("{}. tur", self.turn)];
        if let Some(s) = self.seconds {
            facts.push(crate::llm::fmt_secs(s.round() as u64));
        }
        if let Some(n) = self.steps.filter(|n| *n > 0) {
            facts.push(format!("{n} model adımı"));
        }
        out.push_str(&format!(" ({})\n", facts.join(", ")));
        if let Some(w) = &self.workspace {
            out.push_str(&format!("Klasör: {}\n", w.display()));
        }
        if let Some(e) = &self.error {
            out.push_str(&format!("Hata: {}\n", truncate_end(e, 600)));
        }
        if self.state == "running" {
            if !self.recent_steps.is_empty() {
                out.push_str(&format!("Son adımlar: {}\n", self.recent_steps.join(" · ")));
            }
        }
        if let Some(t) = &self.todos {
            out.push_str(&format!("Yapılacaklar: {}/{} tamam", t.done, t.total));
            if let Some(c) = &t.current {
                out.push_str(&format!("; şu an: {c}"));
            }
            out.push('\n');
        }
        for a in &self.approvals {
            if a.wait {
                out.push_str(&format!("KULLANICI BEKLENİYOR: {} — kullanıcı FerIDE'de \"{}\" sohbetinden \"Devam et\"e basmalı.\n", a.summary, self.title));
            } else {
                out.push_str(&format!(
                    "ONAY BEKLENİYOR ({}): {} — kullanıcı FerIDE'de \"{}\" sohbetinden onaylamalı (izin modu: {}).\n",
                    a.reason, a.summary, self.title, self.permission_mode
                ));
            }
        }
        if let Some(r) = &self.reply {
            out.push_str("\nYanıt:\n");
            out.push_str(r.trim());
            out.push('\n');
            if self.reply_truncated {
                out.push_str(&format!("(Yanıt kısaltıldı; tamamı FerIDE'de \"{}\" sohbetinde.)\n", self.title));
            }
        } else if self.state != "running" {
            out.push_str("\nAjan bu turda yanıt yazmadı.\n");
        }
        let label = if self.state == "running" { "Şu ana kadar değişen dosyalar" } else { "Değişen dosyalar" };
        if self.changed.is_empty() {
            out.push_str(&format!("\n{label}: yok (ajanın dosya araçlarıyla).\n"));
        } else {
            out.push_str(&format!("\n{label} ({}):\n", self.changed.len() + self.changed_more));
            for c in &self.changed {
                out.push_str(&format!("- {}: {}\n", c.kind, c.path));
            }
            if self.changed_more > 0 {
                out.push_str(&format!("- … ve {} dosya daha\n", self.changed_more));
            }
        }
        out.push_str("(Liste ajanın dosya araçlarıyla yaptığı değişikliklerdir; komutlarla değişenler için `git status`.)\n");
        if self.state == "running" {
            out.push_str(&format!(
                "\nBeklemeye devam etmek için: feride_gorev_durum {{\"oturum\": \"{}\", \"bekle_sn\": 300}}\n",
                self.session
            ));
        }
        out
    }
}

// ------------------------------------------------------------------ bekleme

/// `wait` neden bitti.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitEnd {
    /// Ajan zaten çalışmıyordu.
    NotRunning,
    Done,
    /// Kullanıcının yanıtını bekleyen yeni bir onay kartı çıktı (istemci kullanıcıya haber versin).
    Approval,
    Timeout,
    Cancelled,
}

/// Oturumdaki tur bitene, yeni bir onay isteği çıkana, süre dolana ya da `cancel` tetiklenene kadar bekler.
/// İstemciye henüz bildirilmemiş (`mark_reported`) bekleyen bir onay varsa hemen döner; bildirilmiş onaylar beklemeyi
/// kesmez (istemci aynı onay için art arda sorup kullanım hakkı harcamasın).
pub async fn wait(core: &Core, session: &str, timeout: Duration, cancel: &CancellationToken) -> WaitEnd {
    // Önce abone ol, sonra durumu oku: arada biten tur kaçmaz.
    let mut rx = core.events.subscribe();
    let pending_ids = |core: &Core| -> Option<(HashSet<String>, HashSet<String>)> {
        let runs = core.runs.lock().unwrap();
        let r = runs.get(session)?;
        let ids = r.pending.lock().unwrap().iter().filter_map(|c| c["id"].as_str().map(String::from)).collect();
        let reported = r.reported.lock().unwrap().clone();
        Some((ids, reported))
    };
    let Some((known, reported)) = pending_ids(core) else { return WaitEnd::NotRunning };
    if known.iter().any(|id| !reported.contains(id)) {
        return WaitEnd::Approval;
    }
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => return WaitEnd::Timeout,
            _ = cancel.cancelled() => return WaitEnd::Cancelled,
            ev = rx.recv() => match ev {
                Ok(ev) => {
                    if ev.topic != "agent" || ev.data["session"].as_str() != Some(session) {
                        continue;
                    }
                    match ev.data["kind"].as_str() {
                        Some("done") => return WaitEnd::Done,
                        Some("approval") if !ev.data["id"].as_str().is_some_and(|id| known.contains(id)) => return WaitEnd::Approval,
                        _ => {}
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    // Olay kaçırıldıysa durumdan karar ver.
                    match pending_ids(core) {
                        None => return WaitEnd::Done,
                        Some((now, _)) if now.iter().any(|id| !known.contains(id)) => return WaitEnd::Approval,
                        Some(_) => {}
                    }
                }
                Err(_) => return WaitEnd::Done,
            }
        }
    }
}

/// Rapordaki onay isteklerini "istemciye bildirildi" diye işaretler (bkz. `wait`).
pub fn mark_reported(core: &Core, report: &Report) {
    if report.approvals.is_empty() {
        return;
    }
    if let Some(r) = core.runs.lock().unwrap().get(&report.session) {
        r.reported.lock().unwrap().extend(report.approvals.iter().map(|a| a.id.clone()));
    }
}

// ------------------------------------------------------------------ yardımcılar

/// Son kullanıcı turunun mesajları (ajanın kendi eklediği "devam et" mesajları tur başlatmaz).
pub fn last_turn(messages: &[Value]) -> &[Value] {
    match messages.iter().rposition(|m| m["role"] == "user" && m["auto"] != true) {
        Some(i) => &messages[i + 1..],
        None => messages,
    }
}

fn has_tool_calls(m: &Value) -> bool {
    m["tool_calls"].as_array().is_some_and(|a| !a.is_empty())
}

/// Turun son (araç çağrısı olmayan) yanıtı.
pub fn final_reply(turn: &[Value]) -> Option<String> {
    turn.iter()
        .rev()
        .filter(|m| m["role"] == "assistant" && !has_tool_calls(m))
        .map(|m| content_text(&m["content"]))
        .find(|t| !t.trim().is_empty())
}

/// Turda ajanın yazdığı son metin (araç çağrısıyla birlikte yazılmış olsa da).
fn last_assistant_text(turn: &[Value]) -> Option<String> {
    turn.iter().rev().filter(|m| m["role"] == "assistant").map(|m| content_text(&m["content"])).find(|t| !t.trim().is_empty())
}

/// Turun son araç adımlarının kısa özetleri (eskiden yeniye).
pub fn recent_steps(turn: &[Value], ws: Option<&Path>, n: usize) -> Vec<String> {
    let mut v: Vec<String> = turn
        .iter()
        .filter(|m| m["role"] == "assistant")
        .flat_map(|m| m["tool_calls"].as_array().cloned().unwrap_or_default())
        .map(|c| {
            let name = c["function"]["name"].as_str().unwrap_or("");
            let args = c["function"]["arguments"]
                .as_str()
                .and_then(|a| serde_json::from_str::<Value>(a).ok())
                .unwrap_or_else(|| c["function"]["arguments"].clone());
            step_summary(name, &args, ws)
        })
        .collect();
    let skip = v.len().saturating_sub(n);
    v.drain(..skip);
    v
}

/// Bir araç çağrısının tek satırlık özeti (ör. "düzenle src/main.rs", "$ cargo test").
pub fn step_summary(name: &str, args: &Value, ws: Option<&Path>) -> String {
    let s = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let p = |k: &str| rel_str(&s(k), ws);
    let text = match name {
        "read_file" | "read_document" => format!("oku {}", p("path")),
        "write_file" => format!("yaz {}", p("path")),
        "edit_file" => format!("düzenle {}", p("path")),
        "edit_document" => format!("belge {}", p("output_path")),
        "list_directory" => format!("listele {}", if s("path").is_empty() { ".".to_string() } else { p("path") }),
        "glob" => format!("dosya ara {}", s("pattern")),
        "grep" => format!("içerik ara {}", s("pattern")),
        "run_command" => format!("$ {}", s("command").lines().next().unwrap_or("")),
        "web_search" => format!("web'de ara: {}", s("query")),
        "fetch_url" => format!("sayfa oku {}", s("url")),
        "browser" => format!("tarayıcı {} {}", s("action"), s("url")),
        "spawn_agent" => format!("alt ajan: {}", s("task").lines().next().unwrap_or("")),
        "uzmana_danis" => format!("uzman: {}", s("gorev").lines().next().unwrap_or("")),
        "todo_write" => "yapılacaklar listesi".to_string(),
        "mcp" => format!("mcp {}", s("tool")),
        other => other.to_string(),
    };
    truncate_end(text.trim(), 90)
}

fn rel_str(raw: &str, ws: Option<&Path>) -> String {
    if raw.is_empty() {
        return String::new();
    }
    rel_path(Path::new(raw), ws)
}

/// Çalışma klasörünün içindeki yolları göreli yazar (`/` ile); dışındakileri olduğu gibi.
fn rel_path(p: &Path, ws: Option<&Path>) -> String {
    if let Some(ws) = ws {
        if p.is_absolute() && crate::paths::is_within(ws, p) {
            if let Ok(r) = crate::paths::normalize(p).strip_prefix(crate::paths::normalize(ws)) {
                let s = r.to_string_lossy().replace('\\', "/");
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    p.display().to_string()
}

/// Metni en çok `max` kelimeyle sınırlar; satır yapısı korunur. Dönüş: (metin, kısaltıldı mı).
pub fn limit_words(text: &str, max: usize) -> (String, bool) {
    let mut words = 0usize;
    let mut prev_space = true;
    for (i, ch) in text.char_indices() {
        let space = ch.is_whitespace();
        if prev_space && !space {
            words += 1;
            if words > max {
                return (format!("{} …", text[..i].trim_end()), true);
            }
        }
        prev_space = space;
    }
    (text.to_string(), false)
}

/// Uzun kod bloklarını (``` … ```) ilk birkaç satırına indirir: yanıtla birlikte dosya içeriği dönmesin.
pub fn collapse_code(text: &str) -> String {
    collapse_code_flag(text).0
}

/// `collapse_code` ve bir kod bloğundan satır atılıp atılmadığı.
fn collapse_code_flag(text: &str) -> (String, bool) {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut shortened = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if !line.trim_start().starts_with("```") {
            out.push(line.to_string());
            i += 1;
            continue;
        }
        // Bloğun sonunu bul (kapanmamışsa metnin sonu).
        let end = (i + 1..lines.len()).find(|&j| lines[j].trim_start().starts_with("```"));
        let body_end = end.unwrap_or(lines.len());
        let body = &lines[i + 1..body_end];
        out.push(line.to_string());
        if body.len() > CODE_MAX_LINES {
            out.extend(body[..CODE_KEEP_LINES].iter().map(|l| l.to_string()));
            out.push(format!("… ({} satır daha kısaltıldı)", body.len() - CODE_KEEP_LINES));
            shortened = true;
        } else {
            out.extend(body.iter().map(|l| l.to_string()));
        }
        match end {
            Some(j) => {
                out.push(lines[j].to_string());
                i = j + 1;
            }
            None => {
                out.push("```".to_string());
                i = lines.len();
            }
        }
    }
    (out.join("\n"), shortened)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(ws: &Path) -> SessionMeta {
        SessionMeta { id: "20261205-101010-abc123".into(), title: "Testleri düzelt".into(), workspace: Some(ws.to_path_buf()), turns: 2, ..Default::default() }
    }

    fn call(name: &str, args: Value) -> Value {
        json!({"id": "c1", "type": "function", "function": {"name": name, "arguments": args.to_string()}})
    }

    #[test]
    fn word_limit_keeps_layout() {
        let (t, cut) = limit_words("bir iki\nüç dört beş", 3);
        assert!(cut);
        assert_eq!(t, "bir iki\nüç …");
        let (t, cut) = limit_words("  kısa metin  ", 5);
        assert!(!cut);
        assert_eq!(t, "  kısa metin  ");
    }

    #[test]
    fn long_code_blocks_are_collapsed() {
        let long: Vec<String> = (1..=40).map(|i| format!("satir{i}")).collect();
        let text = format!("Önce:\n```rust\n{}\n```\nSonra kısa:\n```\na\nb\n```", long.join("\n"));
        let c = collapse_code(&text);
        assert!(c.contains("satir4\n… (36 satır daha kısaltıldı)\n```"), "{c}");
        assert!(!c.contains("satir5\n"));
        assert!(c.contains("```\na\nb\n```"), "kısa blok olduğu gibi kalmalı: {c}");
        // Kapanmamış (yarıda kesilmiş) blok da kısaltılır ve kapatılır.
        let open = format!("```\n{}", long.join("\n"));
        let c = collapse_code(&open);
        assert!(c.ends_with("… (36 satır daha kısaltıldı)\n```"), "{c}");
        // Kısaltma bayrağı: yalnızca satır atıldıysa (satır sonları ya da kısa bloğun kapatılması sayılmaz).
        assert!(collapse_code_flag(&text).1);
        assert!(!collapse_code_flag("Merhaba\r\n```\na\n```\n").1);
        assert!(!collapse_code_flag("```\nkısa ama kapanmamış").1);
    }

    #[test]
    fn last_turn_skips_auto_messages_and_finds_reply() {
        let msgs = vec![
            json!({"role": "user", "content": "eski görev"}),
            json!({"role": "assistant", "content": "eski yanıt"}),
            json!({"role": "user", "content": "yeni görev"}),
            json!({"role": "assistant", "content": "bakıyorum", "tool_calls": [call("read_file", json!({"path": "a.rs"}))]}),
            json!({"role": "tool", "tool_call_id": "c1", "content": "…"}),
            json!({"role": "assistant", "content": "yarım"}),
            json!({"role": "user", "content": "[FerIDE] devam et", "auto": true}),
            json!({"role": "assistant", "content": "Bitti: a.rs düzeltildi."}),
        ];
        let t = last_turn(&msgs);
        assert_eq!(t.len(), 5);
        assert_eq!(final_reply(t).as_deref(), Some("Bitti: a.rs düzeltildi."));
        assert_eq!(final_reply(last_turn(&msgs[..3])), None);
    }

    #[test]
    fn steps_are_short_and_relative() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let p = ws.join("src").join("main.rs");
        let msgs = vec![
            json!({"role": "user", "content": "görev"}),
            json!({"role": "assistant", "content": "", "tool_calls": [
                call("edit_file", json!({"path": p.to_string_lossy()})),
                call("run_command", json!({"command": "cargo test\n--quiet"})),
            ]}),
            json!({"role": "assistant", "content": "", "tool_calls": [call("mcp__fetch__fetch", json!({"url": "x"}))]}),
        ];
        assert_eq!(recent_steps(&msgs, Some(ws), 5), vec!["düzenle src/main.rs", "$ cargo test", "mcp__fetch__fetch"]);
        assert_eq!(recent_steps(&msgs, Some(ws), 1), vec!["mcp__fetch__fetch"]);
        assert_eq!(step_summary("read_file", &json!({"path": "C:/baska/x.txt"}), Some(ws)), "oku C:/baska/x.txt");
    }

    #[test]
    fn finished_report_is_short_and_lists_files() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::write(ws.join("yeni.py"), "print(1)").unwrap();
        std::fs::write(ws.join("var.py"), "x").unwrap();
        let long_reply = format!("Yaptım.\n```python\n{}\n```\n{}", "satır\n".repeat(50), "kelime ".repeat(400));
        let msgs = vec![json!({"role": "user", "content": "görev"}), json!({"role": "assistant", "content": long_reply})];
        let m = meta(ws);
        let r = assemble(Inputs {
            meta: &m,
            messages: &msgs,
            changed: vec![
                ChangedFile { path: ws.join("var.py"), created: false },
                ChangedFile { path: ws.join("yeni.py"), created: true },
                ChangedFile { path: ws.join("gecici.py"), created: true },
                ChangedFile { path: ws.join("silinen.py"), created: false },
            ],
            run: None,
            outcome: Some(Outcome { turn: 2, reason: "completed".into(), error: None, seconds: 75.0, steps: 6 }),
            todos: vec![],
            mode: PermissionMode::AutoEdit,
            max_words: DEFAULT_MAX_WORDS,
        });
        assert_eq!(r.state, "completed");
        assert!(r.reply_truncated);
        assert_eq!(
            r.changed,
            vec![
                FileChange { path: "var.py".into(), kind: "değişti" },
                FileChange { path: "yeni.py".into(), kind: "yeni" },
                FileChange { path: "silinen.py".into(), kind: "silindi" },
            ]
        );
        let text = r.to_text();
        assert!(text.starts_with("FerIDE görevi tamamlandı — oturum 20261205-101010-abc123 (2. tur, 1 dk 15 sn, 6 model adımı)"), "{text}");
        assert!(text.contains("- yeni: yeni.py"));
        assert!(text.contains("(Yanıt kısaltıldı; tamamı FerIDE'de \"Testleri düzelt\" sohbetinde.)"));
        assert!(!text.contains("satır\nsatır\nsatır\nsatır\nsatır"), "uzun kod bloğu rapora girmemeli");
        assert!(text.split_whitespace().count() < 420, "rapor kısa olmalı: {}", text.split_whitespace().count());
    }

    #[test]
    fn running_report_shows_progress_and_approvals() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let msgs = vec![
            json!({"role": "user", "content": "görev"}),
            json!({"role": "assistant", "content": "", "tool_calls": [call("run_command", json!({"command": "rm -rf build"}))]}),
        ];
        let m = meta(ws);
        let r = assemble(Inputs {
            meta: &m,
            messages: &msgs,
            changed: vec![],
            run: Some(RunInfo {
                seconds: 130.0,
                steps: 3,
                pending: vec![json!({"id": "a1", "summary": "$ rm -rf build", "reason": "Komut çalıştırma"})],
            }),
            outcome: None,
            todos: vec![
                Todo { content: "derle".into(), status: "completed".into() },
                Todo { content: "temizle".into(), status: "in_progress".into() },
            ],
            mode: PermissionMode::AutoEdit,
            max_words: DEFAULT_MAX_WORDS,
        });
        assert_eq!(r.state, "running");
        assert!(r.reply.is_none());
        let text = r.to_text();
        assert!(text.contains("FerIDE görevi sürüyor"), "{text}");
        assert!(text.contains("Son adımlar: $ rm -rf build"));
        assert!(text.contains("Yapılacaklar: 1/2 tamam; şu an: temizle"));
        assert!(text.contains("ONAY BEKLENİYOR (Komut çalıştırma): $ rm -rf build"));
        assert!(text.contains("izin modu: Düzenlemelere izin ver"));
        assert!(text.contains("feride_gorev_durum {\"oturum\": \"20261205-101010-abc123\""));
    }

    #[test]
    fn unknown_outcome_is_inferred_from_history() {
        let dir = tempfile::tempdir().unwrap();
        let m = meta(dir.path());
        let msgs = vec![json!({"role": "user", "content": "görev"}), json!({"role": "tool", "content": "x"})];
        let r = assemble(Inputs {
            meta: &m,
            messages: &msgs,
            changed: vec![],
            run: None,
            outcome: None,
            todos: vec![],
            mode: PermissionMode::Plan,
            max_words: 10,
        });
        assert_eq!(r.state, "unknown");
        assert!(r.to_text().contains("Ajan bu turda yanıt yazmadı."));
    }
}
