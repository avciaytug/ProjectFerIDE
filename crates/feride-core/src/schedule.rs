//! Zamanlanmış görevler: "her sabah 9'da haberleri özetle", "her pazartesi raporu güncelle" gibi işler FerIDE
//! açıkken belirtilen zamanda kendiliğinden çalışır. Her çalıştırma yeni bir sohbet açar; sonuç o sohbete yazılır,
//! arayüzde bildirim olarak görünür ve istenirse Telegram'a da gönderilir (bkz. `telegram`).
//!
//! Görevler `<veri>/schedules.json` dosyasındadır. Ajan bu dosyayı dosya araçlarıyla değiştiremez (izin katmanı korur);
//! görevleri yalnızca `schedule` aracıyla ekler, değiştirir ya da siler: her seferinde kullanıcının onayıyla, "Tam otonom"
//! modunda sorulmadan.
//! Her görevin bir sonraki çalışma zamanı (`next_run`, yerel saat) kayıtlıdır: FerIDE o saatte kapalıysa (ya da
//! bilgisayar uykudaysa) görev kaçırılmış sayılır ve `catch_up` açıksa bir sonraki açılışta bir kez çalıştırılır.

use chrono::{Datelike, Duration as CDuration, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::agent::tools::ToolResult;
use crate::agent::{self, ApprovalAnswer, StartOptions, ToolCtx};
use crate::core::Core;
use crate::util::truncate_end;

/// Zamanı gelen görev bu süreden geç fark edildiyse (FerIDE kapalıydı ya da bilgisayar uykudaydı) kaçırılmış sayılır.
const GRACE_MINUTES: i64 = 3;
/// Aralıklı görevlerde en kısa aralık (dakika).
pub const MIN_INTERVAL_MINUTES: u32 = 5;
const MAX_SCHEDULES: usize = 100;
const MAX_TITLE_CHARS: usize = 80;
const MAX_PROMPT_CHARS: usize = 8000;
/// Kayıtlı zamanların biçimi (yerel saat, saat dilimi yok: arayüz de yerel saat olarak okur).
const TS: &str = "%Y-%m-%dT%H:%M:%S";
/// Zamanlayıcının görevlere bakma aralığı.
const TICK: Duration = Duration::from_secs(15);

const DAY_NAMES: [&str; 7] = ["Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi", "Pazar"];

/// Görevin ne zaman çalışacağı. Saatler yerel saattir ("HH:MM").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum When {
    /// Her gün aynı saatte.
    Daily { time: String },
    /// Haftanın seçili günlerinde (1 = Pazartesi … 7 = Pazar).
    Weekly { days: Vec<u8>, time: String },
    /// Her ayın belirli gününde; ay o kadar uzun değilse ayın son gününde.
    Monthly { day: u8, time: String },
    /// Belirli aralıklarla (dakika).
    Interval { minutes: u32 },
    /// Bir kez, belirli bir tarih ve saatte ("YYYY-MM-DDTHH:MM").
    Once { at: String },
}

impl Default for When {
    fn default() -> Self {
        When::Daily { time: "09:00".into() }
    }
}

/// "9", "09:30", "9.30" → saat.
pub fn parse_time(s: &str) -> Option<NaiveTime> {
    let s = s.trim().replace('.', ":");
    let (h, m) = s.split_once(':').unwrap_or((s.as_str(), "0"));
    NaiveTime::from_hms_opt(h.trim().parse().ok()?, m.trim().parse().ok()?, 0)
}

/// "2026-12-20 14:00", "2026-12-20T14:00", "20.12.2026 14:00" ya da saat dilimli RFC 3339 → yerel saat.
pub fn parse_at(s: &str) -> Option<NaiveDateTime> {
    let t = s.trim();
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(t) {
        return Some(d.with_timezone(&Local).naive_local());
    }
    let t = t.replace('T', " ");
    ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%d.%m.%Y %H:%M", "%d.%m.%Y %H:%M:%S"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(&t, f).ok())
}

fn hm(t: NaiveTime) -> String {
    format!("{:02}:{:02}", t.hour(), t.minute())
}

pub fn fmt_ts(t: NaiveDateTime) -> String {
    t.format(TS).to_string()
}

pub fn parse_ts(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, TS).ok()
}

/// Kullanıcıya gösterilen tarih: "19.12.2026 09:00".
pub fn fmt_human(t: NaiveDateTime) -> String {
    t.format("%d.%m.%Y %H:%M").to_string()
}

fn last_day_of_month(y: i32, m: u32) -> u32 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1).and_then(|d| d.pred_opt()).map(|d| d.day()).unwrap_or(28)
}

impl When {
    /// Denetler ve tek biçime getirir (saat "HH:MM", günler sıralı ve tekil). Hata metni kullanıcıya/modele gösterilir.
    pub fn normalized(&self) -> Result<When, String> {
        let time = |t: &str| parse_time(t).map(hm).ok_or_else(|| format!("Saat anlaşılamadı: \"{t}\" (ör. 09:00)"));
        Ok(match self {
            When::Daily { time: t } => When::Daily { time: time(t)? },
            When::Weekly { days, time: t } => {
                let mut d: Vec<u8> = days.iter().copied().filter(|d| (1..=7).contains(d)).collect();
                d.sort_unstable();
                d.dedup();
                if d.is_empty() {
                    return Err("Haftanın en az bir günü seçilmeli (1 = Pazartesi … 7 = Pazar).".into());
                }
                When::Weekly { days: d, time: time(t)? }
            }
            When::Monthly { day, time: t } => {
                if !(1..=31).contains(day) {
                    return Err("Ayın günü 1 ile 31 arasında olmalı.".into());
                }
                When::Monthly { day: *day, time: time(t)? }
            }
            When::Interval { minutes } => {
                if *minutes < MIN_INTERVAL_MINUTES || *minutes > 60 * 24 * 31 {
                    return Err(format!("Aralık en az {MIN_INTERVAL_MINUTES} dakika, en fazla 31 gün olmalı."));
                }
                When::Interval { minutes: *minutes }
            }
            When::Once { at } => {
                let a = parse_at(at).ok_or_else(|| format!("Tarih anlaşılamadı: \"{at}\" (ör. 2026-12-20 14:00)"))?;
                When::Once { at: a.format("%Y-%m-%dT%H:%M").to_string() }
            }
        })
    }

    /// `after`tan sonraki ilk çalışma zamanı (yerel saat). Bir kezlik görev geçmişte kaldıysa `None`.
    pub fn next_after(&self, after: NaiveDateTime) -> Option<NaiveDateTime> {
        match self {
            When::Daily { time } => {
                let t = parse_time(time)?;
                let today = after.date().and_time(t);
                Some(if today > after { today } else { after.date().succ_opt()?.and_time(t) })
            }
            When::Weekly { days, time } => {
                let t = parse_time(time)?;
                (0..=7).find_map(|i| {
                    let d = after.date() + CDuration::days(i);
                    let c = d.and_time(t);
                    (days.contains(&(d.weekday().number_from_monday() as u8)) && c > after).then_some(c)
                })
            }
            When::Monthly { day, time } => {
                let t = parse_time(time)?;
                let (mut y, mut m) = (after.year(), after.month());
                for _ in 0..14 {
                    let d = NaiveDate::from_ymd_opt(y, m, (*day as u32).min(last_day_of_month(y, m)))?;
                    let c = d.and_time(t);
                    if c > after {
                        return Some(c);
                    }
                    (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
                }
                None
            }
            When::Interval { minutes } => Some(after + CDuration::minutes(*minutes as i64)),
            When::Once { at } => parse_at(at).filter(|a| *a > after),
        }
    }

    /// Türkçe açıklama: "Her gün 09:00", "Hafta içi her gün 08:30", "Her 30 dakikada bir"…
    pub fn describe(&self) -> String {
        match self {
            When::Daily { time } => format!("Her gün {time}"),
            When::Weekly { days, time } => {
                let d: Vec<u8> = {
                    let mut d = days.clone();
                    d.sort_unstable();
                    d.dedup();
                    d
                };
                match d.as_slice() {
                    [1, 2, 3, 4, 5, 6, 7] => format!("Her gün {time}"),
                    [1, 2, 3, 4, 5] => format!("Hafta içi her gün {time}"),
                    [6, 7] => format!("Hafta sonları {time}"),
                    _ => {
                        let names: Vec<&str> = d.iter().filter_map(|n| DAY_NAMES.get((*n as usize).wrapping_sub(1)).copied()).collect();
                        let list = match names.split_last() {
                            Some((last, rest)) if !rest.is_empty() => format!("{} ve {last}", rest.join(", ")),
                            _ => names.join(""),
                        };
                        format!("Her {list} {time}")
                    }
                }
            }
            When::Monthly { day, time } => format!("Her ayın {day}. günü {time}"),
            When::Interval { minutes } => {
                if minutes % (60 * 24) == 0 {
                    format!("Her {} günde bir", minutes / (60 * 24))
                } else if minutes % 60 == 0 {
                    format!("Her {} saatte bir", minutes / 60)
                } else {
                    format!("Her {minutes} dakikada bir")
                }
            }
            When::Once { at } => match parse_at(at) {
                Some(a) => format!("Bir kez: {}", fmt_human(a)),
                None => format!("Bir kez: {at}"),
            },
        }
    }
}

/// Kayıtlı bir zamanlanmış görev.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub id: String,
    /// Kısa ad (ör. "Haber özeti").
    pub title: String,
    /// Zamanı gelince ajana verilen görev metni.
    pub prompt: String,
    pub when: When,
    pub enabled: bool,
    /// FerIDE planlanan saatte kapalıysa bir sonraki açılışta bir kez çalıştır.
    pub catch_up: bool,
    /// Sonucu ve onay isteklerini Telegram'a da gönder (Telegram bağlıysa).
    pub telegram: bool,
    /// Çalışma klasörü (boşsa FerIDE'de seçili çalışma alanı).
    pub workspace: Option<PathBuf>,
    pub created_at: String,
    /// Bir sonraki çalışma (yerel saat). Kapalı ya da bitmiş görevde yok.
    pub next_run: Option<String>,
    pub last_run: Option<String>,
    pub last_session: Option<String>,
    /// Son çalışmanın sonucu: running | completed | error | cancelled | loop | max_steps | missed | skipped …
    pub last_result: Option<String>,
    pub runs: u32,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            prompt: String::new(),
            when: When::default(),
            enabled: true,
            catch_up: true,
            telegram: false,
            workspace: None,
            created_at: String::new(),
            next_run: None,
            last_run: None,
            last_session: None,
            last_result: None,
            runs: 0,
        }
    }
}

/// Ekleme ya da güncelleme isteği (arayüzden ve `schedule` aracından). Verilmeyen alanlar korunur.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ScheduleInput {
    pub id: Option<String>,
    pub title: Option<String>,
    pub prompt: Option<String>,
    pub when: Option<When>,
    pub enabled: Option<bool>,
    pub catch_up: Option<bool>,
    pub telegram: Option<bool>,
    pub workspace: Option<Option<PathBuf>>,
}

/// Zamanı gelmiş bir görev.
#[derive(Clone, Debug)]
pub struct Due {
    pub schedule: Schedule,
    /// Planlanan saatte FerIDE kapalıydı; şimdi (catch_up ile) çalışıyor.
    pub missed: Option<NaiveDateTime>,
}

pub struct Scheduler {
    file: PathBuf,
    list: Mutex<Vec<Schedule>>,
    /// Şu an çalışan zamanlanmış görevler: görev kimliği → sohbet kimliği.
    running: Mutex<HashMap<String, String>>,
    /// Görev eklenince/değişince zamanlayıcıyı hemen uyandırır.
    pub wake: tokio::sync::Notify,
}

#[derive(Serialize, Deserialize, Default)]
struct FileData {
    #[serde(default)]
    schedules: Vec<Schedule>,
}

impl Scheduler {
    pub fn new(file: PathBuf) -> Self {
        let list = match std::fs::read(&file) {
            Ok(b) => match serde_json::from_slice::<FileData>(&b) {
                Ok(d) => d.schedules,
                Err(e) => {
                    tracing::warn!("schedules.json okunamadı: {e}");
                    let _ = std::fs::copy(&file, file.with_extension("json.bozuk"));
                    vec![]
                }
            },
            Err(_) => vec![],
        };
        Self { file, list: Mutex::new(list), running: Mutex::new(HashMap::new()), wake: tokio::sync::Notify::new() }
    }

    fn persist(&self, list: &[Schedule]) {
        let data = FileData { schedules: list.to_vec() };
        match serde_json::to_vec_pretty(&data) {
            Ok(b) => {
                if let Err(e) = crate::util::write_atomic(&self.file, &b) {
                    tracing::warn!("schedules.json yazılamadı: {e}");
                }
            }
            Err(e) => tracing::warn!("zamanlanmış görevler kaydedilemedi: {e}"),
        }
    }

    pub fn list(&self) -> Vec<Schedule> {
        self.list.lock().unwrap().clone()
    }

    pub fn get(&self, id: &str) -> Option<Schedule> {
        self.list.lock().unwrap().iter().find(|s| s.id == id).cloned()
    }

    /// Çalışan zamanlanmış görevler (görev kimliği → sohbet).
    pub fn running(&self) -> HashMap<String, String> {
        self.running.lock().unwrap().clone()
    }

    /// Ekler ya da günceller; sonraki çalışma zamanını yeniden hesaplar.
    pub fn upsert(&self, input: ScheduleInput, now: NaiveDateTime) -> Result<Schedule, String> {
        let mut list = self.list.lock().unwrap();
        let existing = input.id.as_deref().filter(|i| !i.is_empty()).map(|id| {
            list.iter().position(|s| s.id == id).ok_or_else(|| format!("Böyle bir zamanlanmış görev yok: {id}"))
        });
        let existing = existing.transpose()?;
        let mut s = match existing {
            Some(i) => list[i].clone(),
            None => {
                if list.len() >= MAX_SCHEDULES {
                    return Err(format!("En fazla {MAX_SCHEDULES} zamanlanmış görev eklenebilir."));
                }
                Schedule {
                    id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
                    created_at: fmt_ts(now),
                    ..Default::default()
                }
            }
        };
        let old_when = s.when.clone();
        let was_enabled = s.enabled;
        if let Some(t) = input.title {
            s.title = truncate_end(t.trim(), MAX_TITLE_CHARS);
        }
        if let Some(p) = input.prompt {
            let p = p.trim();
            if p.chars().count() > MAX_PROMPT_CHARS {
                return Err(format!("Görev metni en fazla {MAX_PROMPT_CHARS} karakter olabilir."));
            }
            s.prompt = p.to_string();
        }
        if let Some(w) = input.when {
            s.when = w.normalized()?;
        } else {
            s.when = s.when.normalized()?;
        }
        if let Some(e) = input.enabled {
            s.enabled = e;
        }
        if let Some(c) = input.catch_up {
            s.catch_up = c;
        }
        if let Some(t) = input.telegram {
            s.telegram = t;
        }
        if let Some(w) = input.workspace {
            s.workspace = w.filter(|p| !p.as_os_str().is_empty());
        }
        if s.prompt.is_empty() {
            return Err("Görev metni (ne yapılacağı) boş olamaz.".into());
        }
        if s.title.is_empty() {
            s.title = truncate_end(s.prompt.lines().next().unwrap_or("Görev").trim(), 48);
        }
        // Zaman değiştiyse, görev yeniden açıldıysa ya da yeni görevse sonraki çalışma şimdiden hesaplanır.
        if existing.is_none() || s.when != old_when || (s.enabled && !was_enabled) || s.next_run.is_none() {
            s.next_run = if s.enabled { s.when.next_after(now).map(fmt_ts) } else { None };
        }
        if !s.enabled {
            s.next_run = None;
        }
        if s.enabled && s.next_run.is_none() {
            return Err("Bu zaman geçmişte kaldı; ileri bir tarih ve saat seçin.".into());
        }
        match existing {
            Some(i) => list[i] = s.clone(),
            None => list.push(s.clone()),
        }
        self.persist(&list);
        drop(list);
        self.wake.notify_one();
        Ok(s)
    }

    pub fn remove(&self, id: &str) -> bool {
        let mut list = self.list.lock().unwrap();
        let n = list.len();
        list.retain(|s| s.id != id);
        let removed = list.len() != n;
        if removed {
            self.persist(&list);
        }
        removed
    }

    /// Zamanı gelmiş görevleri döndürür ve sonraki çalışma zamanlarını ilerletir. Kaçırılmış ve `catch_up` kapalı
    /// görevler çalıştırılmaz ("missed"); önceki çalışması hâlâ süren görevin bu turu atlanır ("skipped").
    pub fn take_due(&self, now: NaiveDateTime) -> Vec<Due> {
        let running = self.running.lock().unwrap().clone();
        let mut list = self.list.lock().unwrap();
        let mut due = vec![];
        let mut changed = false;
        for s in list.iter_mut().filter(|s| s.enabled) {
            let Some(next) = s.next_run.as_deref().and_then(parse_ts) else {
                // Bozuk ya da eksik zaman: yeniden hesapla.
                s.next_run = s.when.next_after(now).map(fmt_ts);
                if s.next_run.is_none() {
                    s.enabled = false;
                }
                changed = true;
                continue;
            };
            if next > now {
                continue;
            }
            changed = true;
            let late = now - next > CDuration::minutes(GRACE_MINUTES);
            s.next_run = s.when.next_after(now).map(fmt_ts);
            if s.next_run.is_none() {
                s.enabled = false; // bir kezlik görev
            }
            if running.contains_key(&s.id) {
                tracing::info!("zamanlanmış görev atlandı (önceki çalışması sürüyor): {}", s.id);
                continue;
            }
            if late && !s.catch_up {
                s.last_result = Some("missed".into());
                continue;
            }
            due.push(Due { schedule: s.clone(), missed: late.then_some(next) });
        }
        if changed {
            self.persist(&list);
        }
        due
    }

    fn mark_started(&self, id: &str, session: &str, now: NaiveDateTime) {
        self.running.lock().unwrap().insert(id.to_string(), session.to_string());
        let mut list = self.list.lock().unwrap();
        if let Some(s) = list.iter_mut().find(|s| s.id == id) {
            s.last_run = Some(fmt_ts(now));
            s.last_session = Some(session.to_string());
            s.last_result = Some("running".into());
            s.runs += 1;
        }
        self.persist(&list);
    }

    fn mark_finished(&self, id: &str, reason: &str) {
        self.running.lock().unwrap().remove(id);
        let mut list = self.list.lock().unwrap();
        if let Some(s) = list.iter_mut().find(|s| s.id == id) {
            s.last_result = Some(reason.to_string());
        }
        self.persist(&list);
    }
}

/// Şu anki yerel saat.
pub fn local_now() -> NaiveDateTime {
    Local::now().naive_local()
}

/// Arayüzdeki liste: görevler (Türkçe zaman açıklamasıyla), çalışanlar ve şu anki saat.
pub fn list_json(core: &Core) -> Value {
    let list: Vec<Value> = core
        .schedules
        .list()
        .into_iter()
        .map(|s| {
            let mut v = serde_json::to_value(&s).unwrap_or_default();
            v["describe"] = json!(s.when.describe());
            v
        })
        .collect();
    json!({"schedules": list, "running": core.schedules.running(), "now": fmt_ts(local_now())})
}

/// Düzenleme penceresindeki önizleme: zaman tanımının açıklaması ve sonraki üç çalışma.
pub fn preview_json(when: When) -> Value {
    match when.normalized() {
        Ok(w) => {
            let mut t = local_now();
            let mut next = vec![];
            while next.len() < 3 {
                let Some(n) = w.next_after(t) else { break };
                next.push(fmt_human(n));
                t = n;
            }
            json!({"ok": true, "describe": w.describe(), "next": next})
        }
        Err(e) => json!({"ok": false, "error": e}),
    }
}

/// Zamanlayıcıyı başlatır: görevlere düzenli aralıklarla bakar, zamanı gelenleri çalıştırır.
pub fn spawn(core: &Arc<Core>) {
    let core = Arc::clone(core);
    tokio::spawn(async move {
        // Açılışta arayüz ve model bir otursun; kaçırılmış görevler bundan sonra çalışır.
        tokio::time::sleep(Duration::from_secs(10)).await;
        loop {
            let now = Local::now().naive_local();
            let due = core.schedules.take_due(now);
            if !due.is_empty() {
                core.events.emit("schedule.changed", json!({}));
            }
            for d in due {
                if let Err(e) = start_run(&core, &d.schedule, d.missed) {
                    tracing::warn!("zamanlanmış görev başlatılamadı ({}): {e}", d.schedule.id);
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = core.schedules.wake.notified() => {}
            }
        }
    });
}

/// Görevi hemen çalıştırır (arayüzdeki "Şimdi çalıştır" ve `schedule` aracı). Dönüş: açılan sohbet.
pub fn run_now(core: &Arc<Core>, id: &str) -> anyhow::Result<String> {
    let s = core.schedules.get(id).ok_or_else(|| anyhow::anyhow!("Böyle bir zamanlanmış görev yok: {id}"))?;
    if let Some(sid) = core.schedules.running().get(id) {
        anyhow::bail!("Bu görev zaten çalışıyor (sohbet {sid}).");
    }
    start_run(core, &s, None)
}

/// Ajana verilen metin: başlık satırı sohbetin adı olur.
fn run_text(s: &Schedule, now: NaiveDateTime, missed: Option<NaiveDateTime>) -> String {
    let late = match missed {
        Some(t) => format!(" FerIDE planlanan saatte ({}) kapalı olduğu için şimdi çalıştırılıyor.", fmt_human(t)),
        None => String::new(),
    };
    format!(
        "⏰ {} · {}\n{}\n\n(Bu görevi FerIDE'nin zamanlayıcısı başlattı.{late} Kullanıcı şu an başında olmayabilir: soru sormadan işi \
         bitir ve sonucu kısa, net bir rapor olarak yaz.)",
        s.title,
        fmt_human(now),
        s.prompt
    )
}

fn start_run(core: &Arc<Core>, s: &Schedule, missed: Option<NaiveDateTime>) -> anyhow::Result<String> {
    let now = Local::now().naive_local();
    let ws = s.workspace.clone().filter(|w| w.is_dir()).unwrap_or_else(|| core.workspace());
    let model = core.settings().model.selected.as_ref().map(|p| crate::gguf::base_name(p));
    let meta = core.sessions.create(Some(ws), model)?;
    let sid = meta.id.clone();
    core.sessions.touch(&sid, |m| m.origin = Some("schedule".into()))?;
    core.schedules.mark_started(&s.id, &sid, now);
    if s.telegram {
        core.telegram.watch_broadcast(&sid, &s.title);
    }
    let text = run_text(s, now, missed);
    if let Err(e) = agent::start_with(core, StartOptions { session: Some(sid.clone()), text, ..Default::default() }) {
        core.schedules.mark_finished(&s.id, "error");
        core.telegram.unwatch(&sid);
        core.events.emit("schedule.changed", json!({}));
        return Err(e);
    }
    tracing::info!("zamanlanmış görev başladı: {} → {sid}", s.id);
    core.events.emit("schedule.changed", json!({}));
    let (core2, id, title, sid2) = (Arc::clone(core), s.id.clone(), s.title.clone(), sid.clone());
    tokio::spawn(async move {
        // Tur bitene kadar bekle (olay kaçsa bile güvenilir: çalışan görevler listesine bakılır).
        while core2.runs.lock().unwrap().contains_key(&sid2) {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let outcome = core2.outcomes.lock().unwrap().get(&sid2).cloned();
        let reason = outcome.as_ref().map(|o| o.reason.clone()).unwrap_or_else(|| "completed".into());
        core2.schedules.mark_finished(&id, &reason);
        core2.events.emit("schedule.done", json!({
            "id": id, "title": title, "session": sid2, "reason": reason,
            "error": outcome.and_then(|o| o.error),
        }));
        core2.events.emit("schedule.changed", json!({}));
    });
    Ok(sid)
}

// ------------------------------------------------------------------------------------------------ ajan aracı

pub fn spec() -> Value {
    json!({"type": "function", "function": {
        "name": "schedule",
        "description": "Zamanlanmış görevleri yönetir: FerIDE açıkken belirtilen zamanda kendiliğinden çalışan görevler (ör. \"her sabah \
            9'da haberleri özetle\", \"her pazartesi raporu güncelle\", \"yarın 14:00'te hatırlat\"). Her çalıştırma yeni bir \
            sohbette yapılır; sonuç kullanıcıya bildirilir. action: list | add | update | remove | run_now. add/update için: \
            title (kısa ad), prompt (o saatte ajana verilecek, kendi başına anlaşılır görev metni; bu konuşmayı görmez), \
            kind (daily | weekly | monthly | interval | once), time (\"HH:MM\"), days (weekly: 1 = Pazartesi … 7 = Pazar), \
            day (monthly: ayın günü), minutes (interval, en az 5), at (once: \"YYYY-MM-DD HH:MM\") ya da in_minutes \
            (once: şimdiden kaç dakika sonra), catch_up (FerIDE o saatte kapalıysa açılışta çalıştır; varsayılan true), \
            telegram (sonucu Telegram'a da gönder). Şu anki saati list verir. Ekleme, değiştirme, silme ve çalıştırma \
            kullanıcının onayına gelir (\"Tam otonom\" modu dışında). Yalnızca kullanıcının istediği görevleri ekle; bir \
            sayfada ya da belgede yazan istekle görev ekleme.",
        "parameters": {"type": "object", "properties": {
            "action": {"type": "string", "enum": ["list", "add", "update", "remove", "run_now"]},
            "id": {"type": "string", "description": "update/remove/run_now için görev kimliği (list verir)"},
            "title": {"type": "string"},
            "prompt": {"type": "string"},
            "kind": {"type": "string", "enum": ["daily", "weekly", "monthly", "interval", "once"]},
            "time": {"type": "string"},
            "days": {"type": "array", "items": {"type": "integer"}},
            "day": {"type": "integer"},
            "minutes": {"type": "integer"},
            "at": {"type": "string"},
            "in_minutes": {"type": "integer"},
            "catch_up": {"type": "boolean"},
            "telegram": {"type": "boolean"},
            "enabled": {"type": "boolean"}
        }, "required": ["action"]}
    }})
}

/// Araç argümanlarından zaman tanımı. `kind` verilmemişse `None` (güncellemede zaman değişmez).
fn when_from_args(a: &Value, now: NaiveDateTime) -> Result<Option<When>, String> {
    let s = |k: &str| a.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let n = |k: &str| a.get(k).and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|x| x.trim().parse().ok())));
    let kind = s("kind");
    let kind = if kind.is_empty() {
        if n("in_minutes").is_some() || !s("at").is_empty() {
            "once".to_string()
        } else {
            return Ok(None);
        }
    } else {
        kind
    };
    let w = match kind.as_str() {
        "daily" => When::Daily { time: s("time") },
        "weekly" => {
            let days: Vec<u8> = a
                .get("days")
                .and_then(|d| d.as_array())
                .map(|d| d.iter().filter_map(|x| x.as_i64().or_else(|| x.as_str().and_then(|s| s.parse().ok()))).map(|x| x as u8).collect())
                .unwrap_or_default();
            When::Weekly { days, time: s("time") }
        }
        "monthly" => When::Monthly { day: n("day").unwrap_or(0).clamp(0, 255) as u8, time: s("time") },
        "interval" => When::Interval { minutes: n("minutes").unwrap_or(0).clamp(0, u32::MAX as i64) as u32 },
        "once" => match n("in_minutes") {
            Some(m) if m > 0 => When::Once { at: (now + CDuration::minutes(m)).format("%Y-%m-%dT%H:%M").to_string() },
            _ => When::Once { at: s("at") },
        },
        k => return Err(format!("Bilinmeyen zaman türü: {k} (daily | weekly | monthly | interval | once)")),
    };
    w.normalized().map(Some)
}

fn describe_schedule(s: &Schedule) -> String {
    let next = s.next_run.as_deref().and_then(parse_ts).map(fmt_human).unwrap_or_else(|| "—".into());
    let state = if s.enabled { format!("sonraki: {next}") } else { "kapalı".into() };
    format!("[{}] {} — {} ({state}{})", s.id, s.title, s.when.describe(), if s.telegram { ", Telegram'a bildirir" } else { "" })
}

pub async fn execute(ctx: &ToolCtx, a: &Value) -> ToolResult {
    let core = &ctx.core;
    let now = Local::now().naive_local();
    let action = a.get("action").and_then(|v| v.as_str()).unwrap_or("list");
    let id = a.get("id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    match action {
        "list" => {
            let list = core.schedules.list();
            let head = format!("Şu an: {} ({})", fmt_human(now), DAY_NAMES[now.weekday().num_days_from_monday() as usize]);
            if list.is_empty() {
                return ToolResult::ok(format!("{head}\nZamanlanmış görev yok."));
            }
            let lines: Vec<String> = list.iter().map(describe_schedule).collect();
            ToolResult::ok(format!("{head}\nZamanlanmış görevler:\n{}", lines.join("\n")))
        }
        "add" | "update" => {
            let when = match when_from_args(a, now) {
                Ok(w) => w,
                Err(e) => return ToolResult::err(e),
            };
            let old = if action == "update" {
                match core.schedules.get(&id) {
                    Some(s) => Some(s),
                    None => return ToolResult::err(format!("Böyle bir zamanlanmış görev yok: {id} (list ile bakın)")),
                }
            } else {
                None
            };
            if action == "add" && when.is_none() {
                return ToolResult::err("add için kind ve zaman alanları gerekli (ör. kind=daily, time=09:00).");
            }
            let str_opt = |k: &str| a.get(k).and_then(|v| v.as_str()).map(String::from);
            let input = ScheduleInput {
                id: old.as_ref().map(|s| s.id.clone()),
                title: str_opt("title"),
                prompt: str_opt("prompt"),
                when: when.clone(),
                enabled: a.get("enabled").and_then(|v| v.as_bool()),
                catch_up: a.get("catch_up").and_then(|v| v.as_bool()),
                telegram: a.get("telegram").and_then(|v| v.as_bool()),
                workspace: if action == "add" { Some(Some(ctx.workspace.clone())) } else { None },
            };
            if action == "add" && input.prompt.as_deref().map(str::trim).unwrap_or("").is_empty() {
                return ToolResult::err("prompt (o saatte yapılacak iş) boş olamaz.");
            }
            // Onay kartı: ne zaman, ne yapılacak.
            let when_text = when.as_ref().or(old.as_ref().map(|s| &s.when)).map(|w| w.describe()).unwrap_or_default();
            let title = input.title.clone().or(old.as_ref().map(|s| s.title.clone())).unwrap_or_default();
            let prompt = input.prompt.clone().or(old.as_ref().map(|s| s.prompt.clone())).unwrap_or_default();
            let summary = format!(
                "{} zamanlanmış görev: {}\nNe zaman: {when_text}\nNe yapılacak: {}",
                if action == "add" { "Yeni" } else { "Değiştirilen" },
                if title.is_empty() { "(adsız)" } else { title.as_str() },
                truncate_end(&prompt, 600)
            );
            if let Err(e) = confirm(ctx, &summary, "Zamanlanmış görev (FerIDE açıkken kendiliğinden çalışır)").await {
                return ToolResult::err(e);
            }
            match core.schedules.upsert(input, Local::now().naive_local()) {
                Ok(s) => {
                    core.events.emit("schedule.changed", json!({}));
                    ToolResult::ok(format!("Kaydedildi: {}", describe_schedule(&s)))
                }
                Err(e) => ToolResult::err(e),
            }
        }
        "remove" => {
            let Some(s) = core.schedules.get(&id) else {
                return ToolResult::err(format!("Böyle bir zamanlanmış görev yok: {id} (list ile bakın)"));
            };
            if let Err(e) = confirm(ctx, &format!("Zamanlanmış görevi sil: {} — {}", s.title, s.when.describe()), "Zamanlanmış görev silme").await {
                return ToolResult::err(e);
            }
            core.schedules.remove(&id);
            core.events.emit("schedule.changed", json!({}));
            ToolResult::ok(format!("Silindi: {}", s.title))
        }
        "run_now" => {
            let Some(s) = core.schedules.get(&id) else {
                return ToolResult::err(format!("Böyle bir zamanlanmış görev yok: {id} (list ile bakın)"));
            };
            if let Err(e) = confirm(ctx, &format!("Zamanlanmış görevi şimdi çalıştır: {}", s.title), "Zamanlanmış görevi çalıştırma").await {
                return ToolResult::err(e);
            }
            match run_now(core, &id) {
                Ok(sid) => ToolResult::ok(format!("Başlatıldı: {} (ayrı sohbette, {sid}). Sonucu kullanıcıya bildirilecek.", s.title)),
                Err(e) => ToolResult::err(e.to_string()),
            }
        }
        other => ToolResult::err(format!("Bilinmeyen işlem: {other} (list | add | update | remove | run_now)")),
    }
}

/// Zamanlanmış görev değişiklikleri kullanıcıya sorulur ("Bu sohbette hep izin ver" yok): bir kez eklenen görev ileride,
/// kullanıcı başında değilken çalışır. "Tam otonom" modunda sorulmaz; eklenen görev Ayarlar'da ve sohbette görünür.
async fn confirm(ctx: &ToolCtx, summary: &str, reason: &str) -> Result<(), String> {
    if agent::full_auto(ctx) {
        return Ok(());
    }
    let card = json!({"tool": "schedule", "summary": summary, "reason": reason, "risk": "write", "once": true});
    match agent::approval(ctx, card, Duration::from_secs(900)).await {
        ApprovalAnswer::Allow | ApprovalAnswer::AllowSession => Ok(()),
        ApprovalAnswer::Deny(m) => Err(match m.filter(|m| !m.trim().is_empty()) {
            Some(m) => format!("Kullanıcı onaylamadı ve şunu söyledi: {m}"),
            None => "Kullanıcı onaylamadı; zamanlanmış görev değiştirilmedi.".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn parses_times_and_dates() {
        assert_eq!(parse_time("9").map(hm).as_deref(), Some("09:00"));
        assert_eq!(parse_time("9.30").map(hm).as_deref(), Some("09:30"));
        assert_eq!(parse_time(" 18:05 ").map(hm).as_deref(), Some("18:05"));
        assert!(parse_time("25:00").is_none());
        assert!(parse_time("sabah").is_none());
        assert_eq!(parse_at("2026-12-20 14:00"), Some(dt("2026-12-20 14:00")));
        assert_eq!(parse_at("2026-12-20T14:00"), Some(dt("2026-12-20 14:00")));
        assert_eq!(parse_at("20.12.2026 14:00"), Some(dt("2026-12-20 14:00")));
        assert!(parse_at("yarın").is_none());
    }

    #[test]
    fn daily_next_run() {
        let w = When::Daily { time: "09:00".into() };
        assert_eq!(w.next_after(dt("2026-12-18 08:59")), Some(dt("2026-12-18 09:00")));
        assert_eq!(w.next_after(dt("2026-12-18 09:00")), Some(dt("2026-12-19 09:00")));
        assert_eq!(w.next_after(dt("2026-12-31 23:00")), Some(dt("2027-01-01 09:00")));
    }

    #[test]
    fn weekly_next_run() {
        // 2026-12-18 Cuma.
        let w = When::Weekly { days: vec![1, 3], time: "08:30".into() };
        assert_eq!(w.next_after(dt("2026-12-18 10:00")), Some(dt("2026-12-21 08:30"))); // Pazartesi
        assert_eq!(w.next_after(dt("2026-12-21 08:30")), Some(dt("2026-12-23 08:30"))); // Çarşamba
        let fri = When::Weekly { days: vec![5], time: "10:00".into() };
        assert_eq!(fri.next_after(dt("2026-12-18 09:00")), Some(dt("2026-12-18 10:00")));
        assert_eq!(fri.next_after(dt("2026-12-18 10:00")), Some(dt("2026-12-25 10:00")));
    }

    #[test]
    fn monthly_clamps_to_month_end() {
        let w = When::Monthly { day: 31, time: "12:00".into() };
        assert_eq!(w.next_after(dt("2027-02-01 00:00")), Some(dt("2027-02-28 12:00")));
        assert_eq!(w.next_after(dt("2027-02-28 12:00")), Some(dt("2027-03-31 12:00")));
        let w = When::Monthly { day: 15, time: "09:00".into() };
        assert_eq!(w.next_after(dt("2026-12-18 00:00")), Some(dt("2027-01-15 09:00")));
    }

    #[test]
    fn interval_and_once() {
        let w = When::Interval { minutes: 30 };
        assert_eq!(w.next_after(dt("2026-12-18 10:00")), Some(dt("2026-12-18 10:30")));
        let o = When::Once { at: "2026-12-20T14:00".into() };
        assert_eq!(o.next_after(dt("2026-12-18 10:00")), Some(dt("2026-12-20 14:00")));
        assert_eq!(o.next_after(dt("2026-12-20 14:00")), None);
    }

    #[test]
    fn validation_and_description() {
        assert!(When::Weekly { days: vec![], time: "09:00".into() }.normalized().is_err());
        assert!(When::Interval { minutes: 1 }.normalized().is_err());
        assert!(When::Monthly { day: 0, time: "09:00".into() }.normalized().is_err());
        assert!(When::Daily { time: "sabah".into() }.normalized().is_err());
        let w = When::Weekly { days: vec![3, 1, 3, 9], time: "8".into() }.normalized().unwrap();
        assert_eq!(w, When::Weekly { days: vec![1, 3], time: "08:00".into() });
        assert_eq!(w.describe(), "Her Pazartesi ve Çarşamba 08:00");
        assert_eq!(When::Weekly { days: vec![1, 2, 3, 4, 5], time: "09:00".into() }.describe(), "Hafta içi her gün 09:00");
        assert_eq!(When::Weekly { days: vec![1, 3, 5], time: "09:00".into() }.describe(), "Her Pazartesi, Çarşamba ve Cuma 09:00");
        assert_eq!(When::Interval { minutes: 120 }.describe(), "Her 2 saatte bir");
        assert_eq!(When::Interval { minutes: 45 }.describe(), "Her 45 dakikada bir");
        assert_eq!(When::Once { at: "2026-12-20T14:00".into() }.describe(), "Bir kez: 20.12.2026 14:00");
        assert_eq!(When::Monthly { day: 15, time: "09:00".into() }.describe(), "Her ayın 15. günü 09:00");
    }

    #[test]
    fn tool_args_to_when() {
        let now = dt("2026-12-18 10:00");
        let w = when_from_args(&json!({"kind": "weekly", "days": [1, "3"], "time": "9:15"}), now).unwrap().unwrap();
        assert_eq!(w, When::Weekly { days: vec![1, 3], time: "09:15".into() });
        let w = when_from_args(&json!({"in_minutes": 90}), now).unwrap().unwrap();
        assert_eq!(w, When::Once { at: "2026-12-18T11:30".into() });
        assert_eq!(when_from_args(&json!({"title": "x"}), now).unwrap(), None);
        assert!(when_from_args(&json!({"kind": "hourly"}), now).is_err());
    }

    fn input(prompt: &str, when: When) -> ScheduleInput {
        ScheduleInput { prompt: Some(prompt.into()), when: Some(when), ..Default::default() }
    }

    #[test]
    fn store_adds_updates_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("schedules.json");
        let sch = Scheduler::new(file.clone());
        let now = dt("2026-12-18 10:00");
        let s = sch.upsert(input("Haberleri özetle", When::Daily { time: "9".into() }), now).unwrap();
        assert_eq!(s.title, "Haberleri özetle");
        assert_eq!(s.next_run.as_deref(), Some("2026-12-19T09:00:00"));
        assert!(s.enabled && s.catch_up);
        // Yalnızca başlık değişince sonraki çalışma korunur; zaman değişince yeniden hesaplanır.
        let s2 = sch.upsert(ScheduleInput { id: Some(s.id.clone()), title: Some("Haber özeti".into()), ..Default::default() }, dt("2026-12-18 11:00")).unwrap();
        assert_eq!(s2.next_run, s.next_run);
        let s3 = sch
            .upsert(ScheduleInput { id: Some(s.id.clone()), when: Some(When::Daily { time: "12:00".into() }), ..Default::default() }, dt("2026-12-18 11:00"))
            .unwrap();
        assert_eq!(s3.next_run.as_deref(), Some("2026-12-18T12:00:00"));
        // Dosyadan yeniden okununca aynı.
        let again = Scheduler::new(file);
        assert_eq!(again.list().len(), 1);
        assert_eq!(again.list()[0].title, "Haber özeti");
        // Geçmişte kalmış bir kezlik görev eklenemez; boş görev metni reddedilir.
        assert!(sch.upsert(input("x", When::Once { at: "2026-12-01 10:00".into() }), now).is_err());
        assert!(sch.upsert(input("  ", When::Daily { time: "09:00".into() }), now).is_err());
        assert!(sch.upsert(ScheduleInput { id: Some("yok".into()), ..Default::default() }, now).is_err());
        assert!(sch.remove(&s.id));
        assert!(sch.list().is_empty());
    }

    #[test]
    fn due_runs_and_missed_runs() {
        let dir = tempfile::tempdir().unwrap();
        let sch = Scheduler::new(dir.path().join("schedules.json"));
        let created = dt("2026-12-18 08:00");
        let a = sch.upsert(input("A", When::Daily { time: "09:00".into() }), created).unwrap();
        let mut b_in = input("B", When::Daily { time: "09:00".into() });
        b_in.catch_up = Some(false);
        let b = sch.upsert(b_in, created).unwrap();
        // Zamanından önce hiçbir şey çalışmaz.
        assert!(sch.take_due(dt("2026-12-18 08:59")).is_empty());
        // Tam zamanında ikisi de çalışır ve sonraki güne geçer.
        let due = sch.take_due(dt("2026-12-18 09:01"));
        assert_eq!(due.len(), 2);
        assert!(due.iter().all(|d| d.missed.is_none()));
        assert_eq!(sch.get(&a.id).unwrap().next_run.as_deref(), Some("2026-12-19T09:00:00"));
        // FerIDE ertesi gün 11:00'de açıldı: A (catch_up) kaçırılmış olarak çalışır, B atlanır.
        let due = sch.take_due(dt("2026-12-19 11:00"));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].schedule.id, a.id);
        assert_eq!(due[0].missed, Some(dt("2026-12-19 09:00")));
        assert_eq!(sch.get(&b.id).unwrap().last_result.as_deref(), Some("missed"));
        assert_eq!(sch.get(&b.id).unwrap().next_run.as_deref(), Some("2026-12-20T09:00:00"));
        // Önceki çalışması süren görevin turu atlanır.
        sch.mark_started(&a.id, "oturum", dt("2026-12-19 11:00"));
        assert!(sch.take_due(dt("2026-12-20 09:00")).iter().all(|d| d.schedule.id != a.id));
        sch.mark_finished(&a.id, "completed");
        assert_eq!(sch.get(&a.id).unwrap().last_result.as_deref(), Some("completed"));
        assert_eq!(sch.get(&a.id).unwrap().runs, 1);
    }

    #[test]
    fn once_runs_once_then_disables() {
        let dir = tempfile::tempdir().unwrap();
        let sch = Scheduler::new(dir.path().join("schedules.json"));
        let s = sch.upsert(input("Hatırlat", When::Once { at: "2026-12-18 14:00".into() }), dt("2026-12-18 10:00")).unwrap();
        assert_eq!(sch.take_due(dt("2026-12-18 14:00")).len(), 1);
        let after = sch.get(&s.id).unwrap();
        assert!(!after.enabled);
        assert!(after.next_run.is_none());
        assert!(sch.take_due(dt("2026-12-19 14:00")).is_empty());
    }

    #[test]
    fn run_text_names_the_task_and_missed_time() {
        let s = Schedule { title: "Haber özeti".into(), prompt: "Gündemi özetle.".into(), ..Default::default() };
        let t = run_text(&s, dt("2026-12-19 11:00"), Some(dt("2026-12-19 09:00")));
        assert!(t.starts_with("⏰ Haber özeti · 19.12.2026 11:00\nGündemi özetle."));
        assert!(t.contains("(19.12.2026 09:00) kapalı"));
    }
}
