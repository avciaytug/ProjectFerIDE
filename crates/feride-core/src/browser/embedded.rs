//! FerIDE penceresinin içindeki tarayıcı (Windows: WebView2).
//!
//! Sekmeler masaüstü penceresinde (`feride-app`) birer gömülü görünüm olarak açılır ve Tarayıcı panelinin yerine
//! yerleştirilir: kullanıcı sayfayı FerIDE'nin içinde doğrudan görür ve kullanır; ayrı bir pencere, yansıtılan görüntü
//! ya da iletilen tıklama yoktur. Ajan aynı sekmeleri tarayıcı yöneticisinin her zamanki CDP diliyle yönetir: tarayıcı
//! düzeyindeki `Target.*` komutları burada taklit edilir, sekme komutları WebView2'nin kendi DevTools kanalına
//! (`CallDevToolsProtocolMethod`) gider. Uzaktan hata ayıklama portu açılmaz, tarayıcı otomasyon kipinde başlatılmaz.
//!
//! Pencere tarafı (`Host`) yalnızca arayüz iş parçacığında çalışabildiği için komutlar ona kuyrukla gönderilir,
//! yanıtlar tek seferlik kanallarla döner.

use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, oneshot};

use super::cdp::{CdpEvent, CLOSED};

/// Tarayıcı panelinin pencere içindeki yeri (mantıksal/CSS piksel, pencerenin içerik alanına göre).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Pencereye (arayüz iş parçacığına) giden komutlar.
pub enum HostCmd {
    /// Yeni sekme: gömülü bir görünüm oluştur ve `url`'yi aç.
    Create { id: String, url: String, reply: oneshot::Sender<Result<(), String>> },
    Close { id: String },
    /// Bu sekmeyi panelde göster (diğerleri gizlenir).
    Show { id: String },
    /// Panelin yeri; `None`: panel görünmüyor (başka sayfa açık, ya da üstünde bir pencere var).
    Layout { rect: Option<Rect> },
    /// Sekmede bir DevTools komutu çalıştır; yanıt JSON metni.
    Call { id: String, method: String, params: String, reply: oneshot::Sender<Result<String, String>> },
}

/// Pencereden gelen olaylar.
#[derive(Debug)]
pub enum HostEvent {
    /// Sekmenin DevTools olayı (bkz. `EVENTS`).
    Cdp { id: String, method: String, params: Value },
    Title { id: String, title: String },
    Url { id: String, url: String },
    /// Sayfa yeni pencere açmak istedi: yeni sekme olarak açılır.
    NewWindow { opener: String, url: String },
    /// Bir indirme başladı (izin verilip verilmediği).
    Download { url: String, allowed: bool },
    /// Sekmenin görünümü kapandı ya da oluşturulamadı.
    Gone { id: String },
}

/// Masaüstü penceresi. `send` her iş parçacığından çağrılabilir; işi arayüz iş parçacığında yapar.
pub trait Host: Send + Sync {
    fn send(&self, cmd: HostCmd);
}

/// Pencere tarafının her sekme için dinlediği DevTools olayları.
pub const EVENTS: &[&str] = &["Page.frameNavigated", "Page.frameStartedLoading", "Page.frameStoppedLoading", "Page.javascriptDialogOpening"];

/// Gömülü tarayıcının sürüm bilgisi (`Browser.getVersion`).
pub const PRODUCT: &str = "FerIDE tarayıcısı (WebView2)";

struct TabRec {
    id: String,
    title: String,
    url: String,
}

/// Gömülü tarayıcıya bağlantı: `Cdp` bunu bir taşıyıcı olarak kullanır.
pub struct Embedded {
    host: Arc<dyn Host>,
    events: broadcast::Sender<CdpEvent>,
    closed: AtomicBool,
    tabs: Mutex<Vec<TabRec>>,
    next: AtomicU64,
}

impl Embedded {
    pub fn new(host: Arc<dyn Host>) -> Arc<Self> {
        let (events, _) = broadcast::channel(2048);
        Arc::new(Self { host, events, closed: AtomicBool::new(false), tabs: Mutex::new(vec![]), next: AtomicU64::new(1) })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CdpEvent> {
        self.events.subscribe()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn emit(&self, method: &str, params: Value, session: Option<String>) {
        let _ = self.events.send(CdpEvent { method: method.to_string(), params, session });
    }

    fn info(t: &TabRec, opener: Option<&str>) -> Value {
        let mut v = json!({"targetId": t.id, "type": "page", "title": t.title, "url": t.url, "attached": true});
        if let Some(o) = opener {
            v["openerId"] = json!(o);
        }
        v
    }

    fn has_tab(&self, id: &str) -> bool {
        self.tabs.lock().unwrap().iter().any(|t| t.id == id)
    }

    /// Yeni sekme kaydı açar ve pencereye oluşturma komutunu gönderir (yanıtı beklemeden).
    fn open(&self, url: &str, opener: Option<&str>) -> (String, oneshot::Receiver<Result<(), String>>) {
        let id = format!("ftab{}", self.next.fetch_add(1, Ordering::SeqCst));
        let rec = TabRec { id: id.clone(), title: String::new(), url: url.to_string() };
        let info = Self::info(&rec, opener);
        self.tabs.lock().unwrap().push(rec);
        let (tx, rx) = oneshot::channel();
        self.host.send(HostCmd::Create { id: id.clone(), url: url.to_string(), reply: tx });
        self.emit("Target.targetCreated", json!({"targetInfo": info}), None);
        (id, rx)
    }

    fn forget(&self, id: &str) -> bool {
        let mut tabs = self.tabs.lock().unwrap();
        let before = tabs.len();
        tabs.retain(|t| t.id != id);
        before != tabs.len()
    }

    fn close_tab(&self, id: &str) {
        if self.forget(id) {
            self.host.send(HostCmd::Close { id: id.to_string() });
            self.emit("Target.targetDestroyed", json!({"targetId": id}), None);
        }
    }

    /// Bütün sekmeleri kapatır; bağlantı kapanmış sayılır (yeniden kullanmak için yenisi oluşturulur).
    pub fn close_all(&self) {
        let ids: Vec<String> = self.tabs.lock().unwrap().iter().map(|t| t.id.clone()).collect();
        for id in ids {
            self.close_tab(&id);
        }
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.emit(CLOSED, Value::Null, None);
        }
    }

    /// Pencereden gelen olay.
    pub fn on_event(&self, ev: HostEvent) {
        if self.is_closed() {
            return;
        }
        match ev {
            HostEvent::Cdp { id, method, params } => {
                if self.has_tab(&id) {
                    self.emit(&method, params, Some(id));
                }
            }
            HostEvent::Title { id, title } => self.update(&id, |t| t.title = title),
            HostEvent::Url { id, url } => self.update(&id, |t| t.url = url),
            HostEvent::NewWindow { opener, url } => {
                if self.has_tab(&opener) && (url.starts_with("http://") || url.starts_with("https://") || url == "about:blank") {
                    let _ = self.open(&url, Some(&opener));
                }
            }
            HostEvent::Gone { id } => {
                if self.forget(&id) {
                    self.emit("Target.targetDestroyed", json!({"targetId": id}), None);
                }
            }
            HostEvent::Download { .. } => {}
        }
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut TabRec)) {
        let info = {
            let mut tabs = self.tabs.lock().unwrap();
            let Some(t) = tabs.iter_mut().find(|t| t.id == id) else { return };
            f(t);
            Self::info(t, None)
        };
        self.emit("Target.targetInfoChanged", json!({"targetInfo": info}), None);
    }

    /// CDP komutu. `session`: sekme (attachToTarget'ın döndürdüğü kimlik = sekme kimliği); yoksa tarayıcı düzeyi.
    pub async fn call(&self, session: Option<&str>, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        if self.is_closed() {
            return Err("tarayıcı kapalı".into());
        }
        let target = || params["targetId"].as_str().unwrap_or("").to_string();
        match (session, method) {
            (None, "Browser.getVersion") => Ok(json!({"product": PRODUCT, "userAgent": "WebView2"})),
            (None, "Target.setDiscoverTargets") => Ok(json!({})),
            (None, "Target.getTargets") => {
                let infos: Vec<Value> = self.tabs.lock().unwrap().iter().map(|t| Self::info(t, None)).collect();
                Ok(json!({"targetInfos": infos}))
            }
            (None, "Target.createTarget") => {
                let url = params["url"].as_str().filter(|u| !u.is_empty()).unwrap_or("about:blank").to_string();
                let (id, rx) = self.open(&url, None);
                match tokio::time::timeout(timeout, rx).await {
                    Ok(Ok(Ok(()))) => Ok(json!({"targetId": id})),
                    Ok(Ok(Err(e))) => {
                        self.forget(&id);
                        self.emit("Target.targetDestroyed", json!({"targetId": id}), None);
                        Err(format!("sekme açılamadı: {e}"))
                    }
                    _ => {
                        self.close_tab(&id);
                        Err("sekme açılamadı (pencere yanıt vermedi)".into())
                    }
                }
            }
            (None, "Target.attachToTarget") => {
                let id = target();
                if self.has_tab(&id) {
                    Ok(json!({"sessionId": id}))
                } else {
                    Err(format!("sekme bulunamadı: {id}"))
                }
            }
            (None, "Target.activateTarget") => {
                let id = target();
                if self.has_tab(&id) {
                    self.host.send(HostCmd::Show { id });
                }
                Ok(json!({}))
            }
            (None, "Target.closeTarget") => {
                self.close_tab(&target());
                Ok(json!({"success": true}))
            }
            (None, "Browser.close") => {
                self.close_all();
                Ok(json!({}))
            }
            (None, other) => Err(format!("FerIDE'nin iç tarayıcısında desteklenmiyor: {other}")),
            (Some(id), "Page.bringToFront") => {
                self.host.send(HostCmd::Show { id: id.to_string() });
                Ok(json!({}))
            }
            // Canlı görüntü akışı yalnızca ayrı pencerede çalışan tarayıcı için; burada sayfa zaten panelde.
            (Some(_), "Page.startScreencast" | "Page.stopScreencast" | "Page.screencastFrameAck") => Ok(json!({})),
            (Some(id), m) => {
                if !self.has_tab(id) {
                    return Err(format!("sekme kapandı ({m})"));
                }
                let (tx, rx) = oneshot::channel();
                self.host.send(HostCmd::Call { id: id.to_string(), method: m.to_string(), params: params.to_string(), reply: tx });
                match tokio::time::timeout(timeout, rx).await {
                    Ok(Ok(Ok(text))) => Ok(serde_json::from_str(&text).unwrap_or(Value::Null)),
                    Ok(Ok(Err(e))) => Err(e),
                    Ok(Err(_)) => Err("tarayıcı penceresi kapandı".into()),
                    Err(_) => Err(format!("tarayıcı yanıt vermedi ({m})")),
                }
            }
        }
    }

    /// Yanıtı beklenmeyen komut.
    pub fn send(&self, session: Option<&str>, method: &str, params: Value) {
        match session {
            Some(id) if !self.is_closed() && self.has_tab(id) => {
                if matches!(method, "Page.startScreencast" | "Page.stopScreencast" | "Page.screencastFrameAck") {
                    return;
                }
                let (tx, _rx) = oneshot::channel();
                self.host.send(HostCmd::Call { id: id.to_string(), method: method.to_string(), params: params.to_string(), reply: tx });
            }
            None if method == "Browser.close" => self.close_all(),
            _ => {}
        }
    }
}

/// Pencerenin DevTools hata yanıtını ("{"code":…,"message":…}") okunur metne çevirir.
pub fn error_text(raw: &str, fallback: &str) -> String {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v["message"].as_str().map(String::from))
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pencere yerine: komutları kaydeder, oluşturma ve DevTools çağrılarını hemen yanıtlar.
    #[derive(Default)]
    struct FakeHost {
        log: Mutex<Vec<String>>,
    }

    impl Host for FakeHost {
        fn send(&self, cmd: HostCmd) {
            let mut log = self.log.lock().unwrap();
            match cmd {
                HostCmd::Create { id, url, reply } => {
                    log.push(format!("create {id} {url}"));
                    let _ = reply.send(if url.contains("bozuk") { Err("WebView2 yok".into()) } else { Ok(()) });
                }
                HostCmd::Close { id } => log.push(format!("close {id}")),
                HostCmd::Show { id } => log.push(format!("show {id}")),
                HostCmd::Layout { rect } => log.push(format!("layout {rect:?}")),
                HostCmd::Call { id, method, params, reply } => {
                    log.push(format!("call {id} {method} {params}"));
                    let _ = reply.send(match method.as_str() {
                        "Runtime.evaluate" => Ok(r#"{"result":{"type":"number","value":2}}"#.into()),
                        _ => Err(error_text(r#"{"code":-32601,"message":"'Yok.method' wasn't found"}"#, "hata")),
                    });
                }
            }
        }
    }

    #[tokio::test]
    async fn tabs_and_calls_go_to_the_window() {
        let host = Arc::new(FakeHost::default());
        let e = Embedded::new(host.clone());
        let mut rx = e.subscribe();
        let t = Duration::from_secs(2);
        assert_eq!(e.call(None, "Target.getTargets", json!({}), t).await.unwrap()["targetInfos"], json!([]));
        let id = e.call(None, "Target.createTarget", json!({"url": "https://ornek.com"}), t).await.unwrap()["targetId"].as_str().unwrap().to_string();
        let created = rx.recv().await.unwrap();
        assert_eq!(created.method, "Target.targetCreated");
        assert_eq!(created.params["targetInfo"]["url"], "https://ornek.com");
        assert_eq!(e.call(None, "Target.attachToTarget", json!({"targetId": id}), t).await.unwrap()["sessionId"], json!(id));
        let r = e.call(Some(&id), "Runtime.evaluate", json!({"expression": "1+1"}), t).await.unwrap();
        assert_eq!(r["result"]["value"], 2);
        let err = e.call(Some(&id), "Yok.method", json!({}), t).await.unwrap_err();
        assert!(err.contains("wasn't found"), "{err}");
        // Ekran akışı komutları pencereye gitmez.
        e.call(Some(&id), "Page.startScreencast", json!({}), t).await.unwrap();
        // Başlık değişince sekme bilgisi güncellenir.
        e.on_event(HostEvent::Title { id: id.clone(), title: "Örnek".into() });
        let changed = rx.recv().await.unwrap();
        assert_eq!((changed.method.as_str(), changed.params["targetInfo"]["title"].as_str()), ("Target.targetInfoChanged", Some("Örnek")));
        // Sayfanın açtığı pencere, açan sekmeyle ilişkili yeni bir sekme olur.
        e.on_event(HostEvent::NewWindow { opener: id.clone(), url: "https://ornek.com/yeni".into() });
        let popup = rx.recv().await.unwrap();
        assert_eq!(popup.params["targetInfo"]["openerId"], json!(id));
        // Sekme olayı, sekme oturumuyla yayınlanır.
        e.on_event(HostEvent::Cdp { id: id.clone(), method: "Page.frameStoppedLoading".into(), params: json!({"frameId": id}) });
        let ev = rx.recv().await.unwrap();
        assert_eq!((ev.method.as_str(), ev.session.as_deref()), ("Page.frameStoppedLoading", Some(id.as_str())));
        // Oluşturulamayan sekme listeden düşer.
        assert!(e.call(None, "Target.createTarget", json!({"url": "https://bozuk"}), t).await.unwrap_err().contains("WebView2 yok"));
        assert_eq!(e.call(None, "Target.getTargets", json!({}), t).await.unwrap()["targetInfos"].as_array().unwrap().len(), 2);
        e.close_all();
        assert!(e.is_closed());
        assert!(e.call(Some(&id), "Runtime.evaluate", json!({}), t).await.is_err());
        let log = host.log.lock().unwrap().join("\n");
        assert!(log.contains(&format!("call {id} Runtime.evaluate")), "{log}");
        assert!(!log.contains("startScreencast"), "{log}");
        assert!(log.contains(&format!("close {id}")), "{log}");
    }
}
