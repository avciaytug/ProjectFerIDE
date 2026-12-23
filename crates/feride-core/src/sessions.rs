//! Sohbet oturumları.
//!
//! `sessions/<id>/meta.json`       başlık, çalışma alanı, model, zamanlar
//! `sessions/<id>/messages.jsonl`  salt-ekleme mesaj günlüğü (çökmede kayıp olmaz)
//! `sessions/<id>/todos.json`      ajanın yapılacaklar listesi
//! `sessions/<id>/prompt.json`     sohbetin sistem istemi (sohbet sürerken değişmez, bkz. `agent::prompt::Kept`)
//! `sessions/<id>/checkpoints/<tur>/` ajanın değiştirdiği dosyaların önceki halleri

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SessionMeta {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub workspace: Option<PathBuf>,
    pub model: Option<String>,
    pub message_count: usize,
    pub turns: u32,
    pub pinned: bool,
    /// Sohbeti FerIDE dışından başlatan istemci (ör. "claude-code": MCP sunucusu üzerinden). Arayüzde gösterilir.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

/// Ajanın bir turda değiştirdiği dosya (kontrol noktasından).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ChangedFile {
    pub path: PathBuf,
    /// Dosya o turdan önce yoktu (ajan oluşturdu).
    pub created: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Todo {
    pub content: String,
    /// pending | in_progress | completed
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CheckpointEntry {
    path: PathBuf,
    /// Önceki içeriğin yedeği; yoksa dosya ajan tarafından oluşturulmuştur.
    backup: Option<String>,
}

/// Geçmişin arayüze gönderilen parçası (bkz. [`Sessions::page`]).
#[derive(Clone, Debug, Serialize)]
pub struct Page {
    pub messages: Vec<Value>,
    /// Parçanın ilk kaydının dosyadaki sırası (0: sohbetin başı).
    pub first: usize,
    /// Parçadan önceki tur (kullanıcı mesajı) sayısı ve dosyadaki toplam tur sayısı.
    pub turns_before: usize,
    pub turns: usize,
}

/// Kaydın başı: içeriğe (büyük görseller, araç çıktıları) bakmadan rolü okur.
#[derive(Deserialize)]
struct Head<'a> {
    #[serde(borrow, default)]
    role: Cow<'a, str>,
    #[serde(default)]
    auto: bool,
    #[serde(default)]
    steer: bool,
}

impl Head<'_> {
    /// Yeni bir turu başlatan kullanıcı mesajı mı (ajanın kendi eklediği ya da görev sürerken yazılan değil)?
    fn starts_turn(&self) -> bool {
        self.role == "user" && !self.auto && !self.steer
    }
}

/// Bundan uzun görseller arayüze ayrı istekle gider (`chat.image`).
const INLINE_IMAGE_MAX: usize = 4096;

/// Dosyadaki kayıtlar (boş satırlar hariç).
fn rows(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split(|b| *b == b'\n').map(|l| l.trim_ascii()).filter(|l| !l.is_empty()).collect()
}

/// Bir kaydı çözer. Yarım yazılmış ya da kayıt olmayan satır `None` döner; bozuk bir bayt kaydın geri kalanını götürmez.
fn parse_row(row: &[u8]) -> Option<Value> {
    let v: Option<Value> = serde_json::from_slice(row).ok().or_else(|| match String::from_utf8_lossy(row) {
        Cow::Owned(fixed) => serde_json::from_str(&fixed).ok(),
        Cow::Borrowed(_) => None,
    });
    v.filter(Value::is_object)
}

pub struct Sessions {
    root: PathBuf,
    lock: Mutex<()>,
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl Sessions {
    pub fn new(root: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&root);
        Self { root, lock: Mutex::new(()) }
    }

    fn dir(&self, id: &str) -> anyhow::Result<PathBuf> {
        if !valid_id(id) {
            anyhow::bail!("geçersiz oturum kimliği");
        }
        Ok(self.root.join(id))
    }

    pub fn create(&self, workspace: Option<PathBuf>, model: Option<String>) -> anyhow::Result<SessionMeta> {
        let id = format!("{}-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), &uuid::Uuid::new_v4().simple().to_string()[..6]);
        let now = crate::util::now_iso();
        let meta = SessionMeta {
            id: id.clone(),
            title: "Yeni sohbet".into(),
            created_at: now.clone(),
            updated_at: now,
            workspace,
            model,
            ..Default::default()
        };
        std::fs::create_dir_all(self.dir(&id)?)?;
        self.save_meta(&meta)?;
        Ok(meta)
    }

    pub fn save_meta(&self, meta: &SessionMeta) -> anyhow::Result<()> {
        let d = self.dir(&meta.id)?;
        crate::util::write_atomic(&d.join("meta.json"), &serde_json::to_vec_pretty(meta)?)
    }

    pub fn meta(&self, id: &str) -> anyhow::Result<SessionMeta> {
        let d = self.dir(id)?;
        Ok(serde_json::from_slice(&std::fs::read(d.join("meta.json"))?)?)
    }

    pub fn list(&self) -> Vec<SessionMeta> {
        let mut v: Vec<SessionMeta> = std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| std::fs::read(e.path().join("meta.json")).ok())
            .filter_map(|b| serde_json::from_slice(&b).ok())
            .collect();
        v.sort_by(|a, b| (b.pinned, &b.updated_at).cmp(&(a.pinned, &a.updated_at)));
        v
    }

    pub fn append(&self, id: &str, msg: &Value) -> anyhow::Result<()> {
        let mut line = serde_json::to_vec(msg)?;
        line.push(b'\n');
        let _g = self.lock.lock().unwrap();
        let d = self.dir(id)?;
        let mut f = std::fs::OpenOptions::new().create(true).read(true).append(true).open(d.join("messages.jsonl"))?;
        // Son satır yarım kaldıysa (elektrik kesintisi) yeni kayıt ona yapışıp kaybolmasın.
        if f.seek(SeekFrom::End(0))? > 0 {
            let mut last = [0u8; 1];
            f.seek(SeekFrom::End(-1))?;
            f.read_exact(&mut last)?;
            if last[0] != b'\n' {
                line.insert(0, b'\n');
            }
        }
        f.write_all(&line)?;
        Ok(())
    }

    fn raw(&self, id: &str) -> anyhow::Result<Vec<u8>> {
        match std::fs::read(self.dir(id)?.join("messages.jsonl")) {
            Ok(b) => Ok(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]), // henüz mesaj yok
            Err(e) => Err(anyhow::anyhow!("sohbet geçmişi okunamadı: {e}")),
        }
    }

    pub fn messages(&self, id: &str) -> anyhow::Result<Vec<Value>> {
        Ok(rows(&self.raw(id)?).into_iter().filter_map(parse_row).collect())
    }

    /// Arayüz için geçmişin bir parçası: `before` sırasından (yoksa sondan) önceki en fazla `count` kayıt, olabildiğince bir
    /// turun başından. Uzun sohbetlerde (binlerce kayıt, onlarca MB görsel) geçmişin tamamını göndermek ekranı ve sesli
    /// sohbeti donduruyordu. Sıkıştırma kayıtlarının modele giden kopyası gönderilmez; büyük görsellerin yerine `image_ref`
    /// konur (bkz. [`Sessions::image`]).
    pub fn page(&self, id: &str, before: Option<usize>, count: usize) -> anyhow::Result<Page> {
        let bytes = self.raw(id)?;
        let rows = rows(&bytes);
        let heads: Vec<Option<Head>> = rows.iter().map(|r| serde_json::from_slice(r).ok()).collect();
        let turn_at = |i: usize| heads[i].as_ref().is_some_and(Head::starts_turn);
        let end = before.unwrap_or(rows.len()).min(rows.len());
        let from = end.saturating_sub(count.max(1));
        // Bir turun başından başlar; tek tur istenenden uzunsa içinden bölünür (araç yanıtı çağrısından ayrılmaz).
        let first = if from == 0 { Some(0) } else { (from..end).find(|i| turn_at(*i)) };
        let first = first.unwrap_or_else(|| {
            (0..=from).rev().find(|i| heads[*i].as_ref().is_some_and(|h| h.role != "tool")).unwrap_or(0)
        });
        let messages = (first..end)
            .filter_map(|i| {
                let mut m = parse_row(rows[i])?;
                if m["role"] == "compaction" {
                    m.as_object_mut()?.remove("messages");
                }
                for (k, p) in m["content"].as_array_mut().into_iter().flatten().enumerate() {
                    if p["image_url"]["url"].as_str().is_some_and(|u| u.len() > INLINE_IMAGE_MAX) {
                        *p = json!({"type": "image_ref", "n": i, "part": k});
                    }
                }
                Some(m)
            })
            .collect();
        let turns = (0..rows.len()).filter(|i| turn_at(*i)).count();
        Ok(Page { messages, first, turns_before: (0..first).filter(|i| turn_at(*i)).count(), turns })
    }

    /// Bir kayıttaki görsel (`data:` adresi); bkz. [`Sessions::page`].
    pub fn image(&self, id: &str, n: usize, part: usize) -> anyhow::Result<String> {
        let bytes = self.raw(id)?;
        rows(&bytes)
            .get(n)
            .and_then(|r| parse_row(r))
            .and_then(|m| m["content"][part]["image_url"]["url"].as_str().map(String::from))
            .ok_or_else(|| anyhow::anyhow!("görsel bulunamadı"))
    }

    /// Son kullanıcı mesajı ve ona verilen yanıt geçmişten çıkarılabilir mi? Araç çalıştıysa, görev sürerken talimat
    /// verildiyse ya da bağlam sıkıştırıldıysa çıkarılamaz: yapılan iş geri alınamaz. Dönüş: mesajın kaydı, dosyadaki yeri ve
    /// ondan başlayarak mesaj sayısı.
    fn last_plain_turn(bytes: &[u8]) -> Option<(Value, usize, usize)> {
        let rows = rows(bytes);
        let i = rows.iter().rposition(|r| serde_json::from_slice::<Head>(r).is_ok_and(|h| h.starts_turn()))?;
        let mut count = 1;
        for r in &rows[i + 1..] {
            let m = parse_row(r)?;
            match m["role"].as_str() {
                Some("note") => {}
                Some("assistant") if m["tool_calls"].is_null() => count += 1,
                _ => return None,
            }
        }
        Some((parse_row(rows[i])?, rows[i].as_ptr() as usize - bytes.as_ptr() as usize, count))
    }

    /// Bkz. [`Sessions::withdraw_last`].
    pub fn can_withdraw(&self, id: &str) -> anyhow::Result<bool> {
        Ok(Self::last_plain_turn(&self.raw(id)?).is_some())
    }

    /// Sohbetin son kullanıcı mesajını ve ona verilen yanıtı geçmişten çıkarır (canlı sohbet: kullanıcı, yanıtı duymadan
    /// sözünü sürdürdü; iki parça tek mesaj olacak). Dönüş: çıkarılan mesaj; çıkarılamıyorsa `None` ve geçmiş aynen kalır.
    pub fn withdraw_last(&self, id: &str) -> anyhow::Result<Option<Value>> {
        let (msg, count) = {
            let d = self.dir(id)?;
            let _g = self.lock.lock().unwrap();
            let Some((msg, at, count)) = Self::last_plain_turn(&self.raw(id)?) else { return Ok(None) };
            std::fs::OpenOptions::new().write(true).open(d.join("messages.jsonl"))?.set_len(at as u64)?;
            (msg, count)
        };
        self.touch(id, |m| {
            m.turns = m.turns.saturating_sub(1);
            m.message_count = m.message_count.saturating_sub(count);
        })?;
        Ok(Some(msg))
    }

    /// Mesaj listesini baştan yazar (bağlam sıkıştırma, düzenleme sonrası).
    pub fn rewrite(&self, id: &str, msgs: &[Value]) -> anyhow::Result<()> {
        let d = self.dir(id)?;
        let _g = self.lock.lock().unwrap();
        let mut buf = Vec::new();
        for m in msgs {
            buf.extend(serde_json::to_vec(m)?);
            buf.push(b'\n');
        }
        crate::util::write_atomic(&d.join("messages.jsonl"), &buf)
    }

    pub fn touch(&self, id: &str, f: impl FnOnce(&mut SessionMeta)) -> anyhow::Result<SessionMeta> {
        // Kilitli: aynı anda iki değişiklik (ör. ajan ve başlık) birbirini silmesin.
        let _g = self.lock.lock().unwrap();
        let mut m = self.meta(id)?;
        f(&mut m);
        m.updated_at = crate::util::now_iso();
        self.save_meta(&m)?;
        Ok(m)
    }

    pub fn delete(&self, id: &str, trash: &Path) -> anyhow::Result<()> {
        let d = self.dir(id)?;
        let dest = trash.join(format!("sohbet-{id}"));
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&d, &dest).or_else(|_| std::fs::remove_dir_all(&d))?;
        Ok(())
    }

    pub fn prompt(&self, id: &str) -> Option<crate::agent::prompt::Kept> {
        serde_json::from_slice(&std::fs::read(self.dir(id).ok()?.join("prompt.json")).ok()?).ok()
    }

    pub fn save_prompt(&self, id: &str, p: &crate::agent::prompt::Kept) -> anyhow::Result<()> {
        crate::util::write_atomic(&self.dir(id)?.join("prompt.json"), &serde_json::to_vec(p)?)
    }

    /// Sohbetin mesaj dosyası (model eski bir ayrıntıyı orada arayabilsin).
    pub fn messages_file(&self, id: &str) -> PathBuf {
        self.root.join(id).join("messages.jsonl")
    }

    pub fn todos(&self, id: &str) -> Vec<Todo> {
        self.dir(id)
            .ok()
            .and_then(|d| std::fs::read(d.join("todos.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn set_todos(&self, id: &str, todos: &[Todo]) -> anyhow::Result<()> {
        let d = self.dir(id)?;
        crate::util::write_atomic(&d.join("todos.json"), &serde_json::to_vec_pretty(todos)?)
    }

    /// Markdown dışa aktarım.
    pub fn export_markdown(&self, id: &str) -> anyhow::Result<String> {
        let meta = self.meta(id)?;
        let mut out = format!("# {}\n\n_{}_\n\n", meta.title, meta.created_at);
        for m in self.messages(id)? {
            let role = m["role"].as_str().unwrap_or("");
            let content = content_text(&m["content"]);
            match role {
                "user" if m["auto"] == true => out.push_str(&format!("> _{content}_\n\n")),
                "user" => out.push_str(&format!("## Siz\n\n{content}\n\n")),
                "note" => out.push_str(&format!("> _{}_\n\n", m["text"].as_str().unwrap_or(""))),
                "compaction" => {
                    out.push_str("---\n\n_Bağlam sıkıştırıldı");
                    if let Some(s) = m["summary"].as_str() {
                        out.push_str(&format!("; eski kısmın özeti:_\n\n{s}\n\n---\n\n"));
                    } else {
                        out.push_str(" (eski araç çıktıları kısaltıldı)._\n\n---\n\n");
                    }
                }
                "assistant" => {
                    if !content.trim().is_empty() {
                        out.push_str(&format!("## Feride\n\n{content}\n\n"));
                    }
                    if let Some(tc) = m["tool_calls"].as_array() {
                        for c in tc {
                            out.push_str(&format!(
                                "> araç: `{}` {}\n\n",
                                c["function"]["name"].as_str().unwrap_or(""),
                                crate::util::truncate_end(c["function"]["arguments"].as_str().unwrap_or(""), 200)
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------- kontrol noktaları

    /// Ajan bir dosyayı değiştirmeden önce çağrılır; dosyanın o turdaki ilk halini saklar.
    pub fn checkpoint_file(&self, id: &str, turn: u32, path: &Path) -> anyhow::Result<()> {
        let _g = self.lock.lock().unwrap();
        let cp = self.dir(id)?.join("checkpoints").join(turn.to_string());
        std::fs::create_dir_all(cp.join("files"))?;
        let manifest_path = cp.join("manifest.json");
        let mut entries: Vec<CheckpointEntry> = std::fs::read(&manifest_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if entries.iter().any(|e| e.path == path) {
            return Ok(());
        }
        let backup = if path.is_file() {
            let name = format!("{}", entries.len());
            std::fs::copy(path, cp.join("files").join(&name))?;
            Some(name)
        } else {
            None
        };
        entries.push(CheckpointEntry { path: path.to_path_buf(), backup });
        crate::util::write_atomic(&manifest_path, &serde_json::to_vec_pretty(&entries)?)
    }

    /// Kontrol noktası olan turlar ve değişen dosyalar.
    pub fn checkpoints(&self, id: &str) -> Vec<(u32, Vec<PathBuf>)> {
        let Ok(d) = self.dir(id) else { return vec![] };
        let mut v: Vec<(u32, Vec<PathBuf>)> = std::fs::read_dir(d.join("checkpoints"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let turn: u32 = e.file_name().to_string_lossy().parse().ok()?;
                let entries: Vec<CheckpointEntry> =
                    serde_json::from_slice(&std::fs::read(e.path().join("manifest.json")).ok()?).ok()?;
                Some((turn, entries.into_iter().map(|e| e.path).collect()))
            })
            .collect();
        v.sort_by_key(|x| x.0);
        v
    }

    /// Bir turda ajanın dosya araçlarıyla değiştirdiği dosyalar (değişiklik sırasıyla).
    pub fn changed_files(&self, id: &str, turn: u32) -> Vec<ChangedFile> {
        let Ok(d) = self.dir(id) else { return vec![] };
        let entries: Vec<CheckpointEntry> = std::fs::read(d.join("checkpoints").join(turn.to_string()).join("manifest.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        entries.into_iter().map(|e| ChangedFile { path: e.path, created: e.backup.is_none() }).collect()
    }

    /// Belirtilen turdan itibaren ajanın yaptığı tüm dosya değişikliklerini geri alır.
    pub fn revert_from(&self, id: &str, turn: u32) -> anyhow::Result<Vec<PathBuf>> {
        let d = self.dir(id)?;
        let mut restored = vec![];
        let mut turns: Vec<u32> = self.checkpoints(id).into_iter().map(|x| x.0).filter(|t| *t >= turn).collect();
        turns.sort_unstable_by(|a, b| b.cmp(a)); // en yeniden eskiye
        for t in turns {
            let cp = d.join("checkpoints").join(t.to_string());
            let entries: Vec<CheckpointEntry> = serde_json::from_slice(&std::fs::read(cp.join("manifest.json"))?)?;
            for e in entries.iter().rev() {
                match &e.backup {
                    Some(b) => {
                        if let Some(p) = e.path.parent() {
                            std::fs::create_dir_all(p)?;
                        }
                        std::fs::copy(cp.join("files").join(b), &e.path)?;
                    }
                    None => {
                        let _ = std::fs::remove_file(&e.path);
                    }
                }
                restored.push(e.path.clone());
            }
            std::fs::remove_dir_all(&cp)?;
        }
        restored.sort();
        restored.dedup();
        Ok(restored)
    }
}

/// Mesaj içeriğini düz metne çevirir (çok parçalı içerikte metin parçaları).
pub fn content_text(c: &Value) -> String {
    match c {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| if p["type"] == "text" { p["text"].as_str().map(String::from) } else { Some("[görsel]".into()) })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn append_and_checkpoints() {
        let dir = tempfile::tempdir().unwrap();
        let s = Sessions::new(dir.path().join("sessions"));
        let m = s.create(None, None).unwrap();
        s.append(&m.id, &json!({"role": "user", "content": "selam"})).unwrap();
        s.append(&m.id, &json!({"role": "assistant", "content": "merhaba"})).unwrap();
        assert_eq!(s.messages(&m.id).unwrap().len(), 2);

        let f = dir.path().join("a.txt");
        std::fs::write(&f, "eski").unwrap();
        let newf = dir.path().join("yeni.txt");
        s.checkpoint_file(&m.id, 1, &f).unwrap();
        s.checkpoint_file(&m.id, 1, &newf).unwrap();
        std::fs::write(&f, "değişti").unwrap();
        std::fs::write(&newf, "oluşturuldu").unwrap();
        s.checkpoint_file(&m.id, 2, &f).unwrap();
        std::fs::write(&f, "yine değişti").unwrap();

        assert_eq!(
            s.changed_files(&m.id, 1),
            vec![ChangedFile { path: f.clone(), created: false }, ChangedFile { path: newf.clone(), created: true }]
        );
        assert_eq!(s.changed_files(&m.id, 2).len(), 1);
        assert!(s.changed_files(&m.id, 3).is_empty());

        let restored = s.revert_from(&m.id, 1).unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "eski");
        assert!(!newf.exists());
        assert!(s.checkpoints(&m.id).is_empty());
    }

    #[test]
    fn withdraws_only_a_turn_without_side_effects() {
        let dir = tempfile::tempdir().unwrap();
        let s = Sessions::new(dir.path().join("sessions"));
        let id = s.create(None, None).unwrap().id;
        let add = |m: Value| s.append(&id, &m).unwrap();
        assert!(s.withdraw_last(&id).unwrap().is_none(), "boş sohbet");
        add(json!({"role": "user", "content": "ilk soru"}));
        add(json!({"role": "assistant", "content": "ilk yanıt"}));
        add(json!({"role": "user", "content": "yarın sabah için", "voice": true, "info": "Bugün salı."}));
        s.touch(&id, |m| (m.turns, m.message_count) = (2, 3)).unwrap();
        let m = s.withdraw_last(&id).unwrap().unwrap();
        assert_eq!((m["content"].as_str(), m["info"].as_str()), (Some("yarın sabah için"), Some("Bugün salı.")));
        assert_eq!(s.messages(&id).unwrap().len(), 2);
        let meta = s.meta(&id).unwrap();
        assert_eq!((meta.turns, meta.message_count), (1, 2));
        // Yanıtı yazılmış ama duyulmamış mesaj da çıkar; sonraki kayıt doğru yere eklenir.
        add(json!({"role": "user", "content": "yarın sabah için"}));
        add(json!({"role": "assistant", "content": "Ne yapayım?", "reasoning": "…"}));
        assert!(s.can_withdraw(&id).unwrap());
        assert!(s.withdraw_last(&id).unwrap().is_some());
        add(json!({"role": "user", "content": "yarın sabah için alarm kur"}));
        assert_eq!(s.messages(&id).unwrap()[2]["content"], "yarın sabah için alarm kur");
        // Araç çalıştı, talimat verildi ya da bağlam sıkıştırıldı: dokunulmaz. Not kaydı engel değildir.
        for (extra, ok) in [
            (json!({"role": "assistant", "content": "", "tool_calls": [{"id": "1"}]}), false),
            (json!({"role": "user", "content": "dur", "steer": true}), false),
            (json!({"role": "compaction", "messages": []}), false),
            (json!({"role": "note", "text": "Bağlam küçültüldü."}), true),
        ] {
            let id = s.create(None, None).unwrap().id;
            s.append(&id, &json!({"role": "user", "content": "masaüstündeki dosyaları"})).unwrap();
            s.append(&id, &extra).unwrap();
            assert_eq!(s.can_withdraw(&id).unwrap(), ok, "{extra}");
            assert_eq!(s.withdraw_last(&id).unwrap().is_some(), ok);
            assert_eq!(s.messages(&id).unwrap().len(), if ok { 0 } else { 2 });
        }
    }

    #[test]
    fn export_shows_compaction_notes_and_auto_messages() {
        let dir = tempfile::tempdir().unwrap();
        let s = Sessions::new(dir.path().join("sessions"));
        let m = s.create(None, None).unwrap();
        s.append(&m.id, &json!({"role": "user", "content": "uzun görev"})).unwrap();
        s.append(&m.id, &json!({"role": "compaction", "kind": "summary", "summary": "ÖZET METNİ", "messages": []})).unwrap();
        s.append(&m.id, &json!({"role": "note", "text": "Bağlam büyütüldü: 128K → 256K."})).unwrap();
        s.append(&m.id, &json!({"role": "user", "content": "[FerIDE] devam et", "auto": true})).unwrap();
        s.append(&m.id, &json!({"role": "assistant", "content": "bitti"})).unwrap();
        let md = s.export_markdown(&m.id).unwrap();
        assert!(md.contains("## Siz\n\nuzun görev"));
        assert!(md.contains("ÖZET METNİ"));
        assert!(md.contains("_Bağlam büyütüldü: 128K → 256K._"));
        assert!(!md.contains("## Siz\n\n[FerIDE]"), "otomatik mesaj kullanıcı mesajı gibi görünmemeli");
        assert!(md.contains("## Feride\n\nbitti"));
    }

    #[test]
    fn pages_long_chats_without_big_images() {
        let dir = tempfile::tempdir().unwrap();
        let s = Sessions::new(dir.path().join("sessions"));
        let id = s.create(None, None).unwrap().id;
        let img = format!("data:image/png;base64,{}", "A".repeat(9000));
        for t in 0..5 {
            s.append(&id, &json!({"role": "user", "content": [{"type": "text", "text": format!("soru {t}")}, {"type": "image_url", "image_url": {"url": img}}]})).unwrap();
            s.append(&id, &json!({"role": "assistant", "content": "", "tool_calls": [{"id": "1"}]})).unwrap();
            s.append(&id, &json!({"role": "tool", "tool_call_id": "1", "content": "çıktı"})).unwrap();
            s.append(&id, &json!({"role": "user", "content": "ek talimat", "steer": true})).unwrap();
            s.append(&id, &json!({"role": "assistant", "content": format!("yanıt {t}")})).unwrap();
        }
        // Sondan parça bir turun başından başlar (ek talimat yeni tur sayılmaz); önceki parça onun başladığı yerde biter.
        let p = s.page(&id, None, 12).unwrap();
        assert_eq!((p.first, p.messages.len(), p.turns_before, p.turns), (15, 10, 3, 5));
        assert_eq!(p.messages[5]["content"][1], json!({"type": "image_ref", "n": 20, "part": 1}), "büyük görsel ayrı istenir");
        assert_eq!(s.image(&id, 20, 1).unwrap(), img);
        assert!(s.image(&id, 21, 0).is_err());
        assert!(s.image(&id, 999, 0).is_err());
        let q = s.page(&id, Some(15), 100).unwrap();
        assert_eq!((q.first, q.messages.len(), q.turns_before), (0, 15, 0));
        // Tek tur istenenden uzunsa içinden bölünür; araç yanıtı çağrısından ayrılmaz.
        let p = s.page(&id, None, 3).unwrap();
        assert_eq!(p.messages[0]["tool_calls"][0]["id"], "1");
        assert_eq!((p.first, p.turns_before), (21, 5));
        // Boş sohbet.
        let bos = s.create(None, None).unwrap().id;
        assert!(s.page(&bos, None, 5).unwrap().messages.is_empty());
    }

    #[test]
    fn a_damaged_line_does_not_lose_the_chat() {
        let dir = tempfile::tempdir().unwrap();
        let s = Sessions::new(dir.path().join("sessions"));
        let id = s.create(None, None).unwrap().id;
        s.append(&id, &json!({"role": "user", "content": "bir"})).unwrap();
        let file = dir.path().join("sessions").join(&id).join("messages.jsonl");
        // Bozuk bir bayt, kayıt olmayan iki satır ve yarım kalmış bir satır (elektrik kesintisi).
        let mut b = std::fs::read(&file).unwrap();
        b.extend(b"{\"role\":\"assistant\",\"content\":\"i\xFFki\"}\n17\n\"x\"\n{\"role\":\"tool\",\"cont");
        std::fs::write(&file, b).unwrap();
        s.append(&id, &json!({"role": "user", "content": "üç"})).unwrap();
        let m = s.messages(&id).unwrap();
        assert_eq!(m.len(), 3, "{m:?}");
        assert_eq!(m[1]["content"], "i\u{FFFD}ki");
        assert_eq!(m[2]["content"], "üç");
        assert_eq!(s.page(&id, None, 50).unwrap().messages, m);
    }

    #[test]
    fn rejects_bad_ids() {
        let dir = tempfile::tempdir().unwrap();
        let s = Sessions::new(dir.path().to_path_buf());
        assert!(s.meta("../../etc").is_err());
        assert!(s.messages("a/b").is_err());
    }
}
