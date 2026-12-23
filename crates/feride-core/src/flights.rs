//! Yerel model sunucusu (llama-server) tek yuvalıdır: istekler sırayla işlenir ve bir sohbetin isteği öbürünün
//! önbelleğini (KV) siler. Burada modele giden, süren istekler izlenir. Böylece:
//! - sesli soru başka bir sohbetin uzun işinin arkasında sessizce beklemez: kullanıcıya hangi işin beklendiği ve kalan
//!   süre söylenir, "diğer işi durdur" denebilir;
//! - sesli sohbet sürerken öbür görevler modele yeni istek göndermez (sesli yanıt bir görev adımının arkasında kalmaz,
//!   sesli sohbetin önbelleği silinmez);
//! - model, süren bir isteği (ör. ön ısıtma) kesecek şekilde yeniden başlatılmaz.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Sesli tur bittikten (ya da canlı sohbet açılıp ön ısıtma başladıktan) sonra model bu süre daha sesli sohbete
/// ayrılır: kullanıcı yanıtı dinleyip yeni sorusunu sorarken öbür görevler araya girmez. Canlı sohbet kapanınca hemen
/// biter; kullanıcının sesli sohbetten sonra kendi yazdığı mesaj da beklemez.
pub const VOICE_HOLD: Duration = Duration::from_secs(45);
/// Sohbete bağlı olmayan `feride_sor` isteklerinin (Claude Code'dan gelen sorular) kayıt adı.
pub const ASK: &str = "feride_sor";

/// Modele giden süren bir istek.
#[derive(Clone, Debug)]
pub struct Flight {
    pub session: String,
    /// Ön ısıtma (sohbetin önceden işlenmesi; görev değil).
    pub prewarm: bool,
    /// Uzun istem işlenirken ilerleme yüzdesi ve kalan saniye (sunucu bildirdiyse).
    pub pct: Option<i64>,
    pub eta: Option<u64>,
    /// Son ilerleme bildiriminin geldiği an (sunucu istemi okurken ~2 sn'de bir bildirir).
    seen: Option<Instant>,
    cancel: Option<CancellationToken>,
}

impl Flight {
    /// Sunucu şu an uzun bir istem okuyor: ekran kartı en az birkaç saniye daha dolu.
    fn reading(&self) -> bool {
        self.seen.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) && (self.eta.unwrap_or(0) >= 3 || self.pct.unwrap_or(100) < 20)
    }
    fn is_other(&self, session: &str) -> bool {
        self.session != session && !self.session.is_empty()
    }
}

#[derive(Default)]
pub struct Flights {
    map: Mutex<HashMap<u64, Flight>>,
    seq: AtomicU64,
    /// Son sesli etkinlik: oturum ve an.
    voice_seen: Mutex<Option<(String, Instant)>>,
    /// Canlı sohbet ekranı kapandı (bir sonraki sesli etkinliğe kadar).
    voice_closed: AtomicBool,
    /// Oturumların son turunun bittiği an.
    ended: Mutex<HashMap<String, Instant>>,
}

/// Düşünce (istek bitince, hata verince ya da iptal edilince) kaydı siler.
pub struct FlightGuard {
    flights: Arc<Flights>,
    id: u64,
}

impl FlightGuard {
    pub fn progress(&self, pct: i64, eta: u64) {
        if let Some(f) = self.flights.map.lock().unwrap().get_mut(&self.id) {
            f.pct = Some(pct);
            f.eta = Some(eta);
            f.seen = Some(Instant::now());
        }
    }
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        self.flights.map.lock().unwrap().remove(&self.id);
    }
}

impl Flights {
    /// Modele istek gönderilirken çağrılır. `cancel`: istek durdurulabiliyorsa (ön ısıtma) "diğer işi durdur" onu da keser.
    pub fn begin(self: &Arc<Self>, session: &str, prewarm: bool, cancel: Option<CancellationToken>) -> FlightGuard {
        let id = self.seq.fetch_add(1, Ordering::Relaxed);
        let f = Flight { session: session.to_string(), prewarm, pct: None, eta: None, seen: None, cancel };
        self.map.lock().unwrap().insert(id, f);
        FlightGuard { flights: Arc::clone(self), id }
    }

    /// Modele giden herhangi bir istek sürüyor mu?
    pub fn any(&self) -> bool {
        !self.map.lock().unwrap().is_empty()
    }

    /// Ekran kartı uzun bir istemle mi dolu? O sırada konuşma tanıma işlemcide de başlatılır (bkz. `Voice`).
    pub fn reading_long(&self) -> bool {
        self.map.lock().unwrap().values().any(Flight::reading)
    }

    /// Bu oturum dışındaki süren isteklerin en eskisi. Oturumsuz ön ısıtma (canlı sohbetin yeni sohbet için hazırlığı)
    /// sayılmaz: o, birazdan açılacak bu sohbetin kendisi içindir.
    pub fn other(&self, session: &str) -> Option<Flight> {
        let map = self.map.lock().unwrap();
        map.iter().filter(|(_, f)| f.is_other(session)).min_by_key(|(id, _)| **id).map(|(_, f)| f.clone())
    }

    /// Bu oturum dışındaki durdurulabilir istekleri (ön ısıtmalar) keser; sayısını döner.
    /// Kesilen isteklerin kayıt adlarını döndürür.
    pub fn cancel_others(&self, session: &str) -> Vec<String> {
        let map = self.map.lock().unwrap();
        let mut out = vec![];
        for f in map.values().filter(|f| f.is_other(session)) {
            if let Some(c) = &f.cancel {
                c.cancel();
                out.push(f.session.clone());
            }
        }
        out
    }

    /// Bir sohbetin gerçek isteği geldi: süren ön hazırlıklar yerini bırakır. Sunucunun o ana kadar okuduğu kısım yuvada
    /// kalır; hazırlık bu sohbet içinse istek oradan sürer. Açık canlı sohbetin hazırlığı başka bir sohbet için kesilmez.
    pub fn end_prewarm(&self, session: &str) {
        let live = self.voice_recent(session);
        for f in self.map.lock().unwrap().values().filter(|f| f.prewarm && !(live && f.is_other(session))) {
            if let Some(c) = &f.cancel {
                c.cancel();
            }
        }
    }

    /// Sesli etkinlik (sesli tur başladı ya da bitti, canlı sohbet açılıp ön ısıtma başladı).
    pub fn mark_voice(&self, session: &str) {
        self.voice_closed.store(false, Ordering::Relaxed);
        *self.voice_seen.lock().unwrap() = Some((session.to_string(), Instant::now()));
    }

    /// Sesli tur bitti: canlı sohbet hâlâ açıksa model bir süre daha ona ayrılır.
    pub fn voice_run_ended(&self, session: &str) {
        if !self.voice_closed.load(Ordering::Relaxed) {
            self.mark_voice(session);
        }
    }

    /// Canlı sohbet kapandı: model artık sesli sohbete ayrılmaz.
    pub fn release_voice(&self) {
        self.voice_closed.store(true, Ordering::Relaxed);
        *self.voice_seen.lock().unwrap() = None;
    }

    /// Başka bir oturumda az önce sesli etkinlik oldu mu (`VOICE_HOLD` içinde)?
    pub fn voice_recent(&self, except: &str) -> bool {
        self.voice_after(except, None)
    }

    /// `voice_recent` gibi; `since` verilirse yalnızca ondan sonraki sesli etkinlik sayılır.
    pub fn voice_after(&self, except: &str, since: Option<Instant>) -> bool {
        let seen = self.voice_seen.lock().unwrap();
        seen.as_ref().is_some_and(|(s, at)| s != except && at.elapsed() < VOICE_HOLD && since.is_none_or(|t| *at > t))
    }

    pub fn run_ended(&self, session: &str) {
        self.ended.lock().unwrap().insert(session.to_string(), Instant::now());
    }

    /// Oturumun son turu `within` içinde mi bitti?
    pub fn ended_within(&self, session: &str, within: Duration) -> bool {
        self.ended.lock().unwrap().get(session).is_some_and(|t| t.elapsed() < within)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_requests_until_they_end() {
        let f = Arc::new(Flights::default());
        assert!(!f.any());
        let a = f.begin("a", false, None);
        let c = CancellationToken::new();
        let b = f.begin("b", true, Some(c.clone()));
        assert!(f.any());
        // Başka oturumun en eski isteği.
        assert_eq!(f.other("b").map(|x| x.session), Some("a".into()));
        assert_eq!(f.other("a").map(|x| (x.session, x.prewarm)), Some(("b".into(), true)));
        a.progress(40, 90);
        let o = f.other("b").unwrap();
        assert_eq!((o.pct, o.eta), (Some(40), Some(90)));
        assert!(f.reading_long());
        a.progress(97, 1);
        assert!(!f.reading_long());
        drop(a);
        assert!(f.other("b").is_none());
        // Yalnızca durdurulabilir (ön ısıtma) istekler kesilir; kendi oturumununki kesilmez.
        assert!(f.cancel_others("b").is_empty());
        assert!(!c.is_cancelled());
        assert_eq!(f.cancel_others("x"), vec!["b".to_string()]);
        assert!(c.is_cancelled());
        drop(b);
        assert!(!f.any());
        // Oturumsuz ön ısıtma (yeni sohbetin hazırlığı) başkasının işi sayılmaz; ama süren istektir.
        let n = f.begin("", true, Some(CancellationToken::new()));
        assert!(f.any());
        assert!(f.other("yeni").is_none());
        assert!(f.cancel_others("yeni").is_empty());
        drop(n);
    }

    #[test]
    fn a_real_request_ends_the_preparation() {
        let f = Arc::new(Flights::default());
        let start = |s: &str| {
            let c = CancellationToken::new();
            (f.begin(s, true, Some(c.clone())), c)
        };
        for prepared in ["", "a", "b"] {
            let (_g, c) = start(prepared);
            f.end_prewarm("a");
            assert!(c.is_cancelled(), "{prepared}");
        }
        // Canlı sohbet açık: onun hazırlığı başka bir sohbetin (ör. Telegram) isteğine yerini bırakmaz.
        f.mark_voice("canlı");
        let (_g, c) = start("canlı");
        f.end_prewarm("a");
        assert!(!c.is_cancelled());
        f.end_prewarm("canlı");
        assert!(c.is_cancelled());
    }

    #[test]
    fn voice_hold_ignores_its_own_session() {
        let f = Flights::default();
        assert!(!f.voice_recent("a"));
        f.mark_voice("ses");
        assert!(f.voice_recent("a"));
        assert!(!f.voice_recent("ses"));
        // Kullanıcının sesli sohbetten sonra yazdığı mesaj beklemez, ondan önce başlamış iş bekler.
        assert!(!f.voice_after("a", Some(Instant::now())));
        assert!(f.voice_after("a", Some(Instant::now() - Duration::from_secs(60))));
        // Canlı sohbet kapandı: hiçbir iş beklemez; o sırada biten sesli tur da modeli yeniden ayırmaz.
        f.release_voice();
        f.voice_run_ended("ses");
        assert!(!f.voice_recent("a"));
        f.mark_voice("ses");
        f.voice_run_ended("ses");
        assert!(f.voice_recent("a"));
        *f.voice_seen.lock().unwrap() = Some(("ses".into(), Instant::now() - VOICE_HOLD - Duration::from_secs(1)));
        assert!(!f.voice_recent("a"));
        f.run_ended("b");
        assert!(f.ended_within("b", Duration::from_secs(60)));
        assert!(!f.ended_within("c", Duration::from_secs(60)));
    }
}
