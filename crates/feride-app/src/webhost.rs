//! FerIDE penceresinin içindeki tarayıcı sekmeleri (Windows: WebView2). Bkz. `feride_core::browser::embedded`.
//!
//! Her sekme pencerenin içinde ayrı bir gömülü görünümdür ve arayüzün bildirdiği Tarayıcı paneli alanına yerleştirilir.
//! WebView2 nesneleri yalnızca pencerenin (arayüzün) iş parçacığında kullanılabildiği için çekirdek komutlarını olay
//! döngüsüne kuyrukla gönderir (`BrowserHost`), işler burada (`Tabs`) yapılır. Ajanın komutları WebView2'nin kendi
//! DevTools kanalına (`CallDevToolsProtocolMethod`) gider; uzaktan hata ayıklama portu açılmaz.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use feride_core::browser::embedded::{self, Host, HostCmd, HostEvent, Rect};
use feride_core::browser::BrowserManager;
use serde_json::Value;
use tao::event_loop::EventLoopProxy;
use tao::window::Window;
use webview2_com::{take_pwstr, CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler, SourceChangedEventHandler};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{NewWindowResponse, PageLoadEvent, WebContext, WebView, WebViewBuilder, WebViewExtWindows};

use crate::desktop::UserEvent;

/// Çekirdeğin komutlarını pencerenin olay döngüsüne iletir.
pub struct BrowserHost(Mutex<EventLoopProxy<UserEvent>>);

impl BrowserHost {
    pub fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self(Mutex::new(proxy))
    }
}

impl Host for BrowserHost {
    fn send(&self, cmd: HostCmd) {
        let _ = self.0.lock().unwrap().send_event(UserEvent::Browser(cmd));
    }
}

/// Panel görünmüyorken etkin sekmenin konduğu yer: pencerenin görünür alanının dışı. Sekme gizlenmez, çizilmeye devam
/// eder; ajan panel kapalıyken de sayfayı okuyup ekran görüntüsü alabilir.
const AWAY: f64 = -30000.0;

pub struct Tabs {
    mgr: Arc<BrowserManager>,
    ctx: WebContext,
    views: HashMap<String, WebView>,
    active: Option<String>,
    layout: Option<Rect>,
    /// Panelin son boyu (panel gizliyken sayfa aynı genişlikte kalsın).
    size: (f64, f64),
}

fn wry_rect(x: f64, y: f64, w: f64, h: f64) -> wry::Rect {
    wry::Rect { position: LogicalPosition::new(x, y).into(), size: LogicalSize::new(w.max(1.0), h.max(1.0)).into() }
}

impl Tabs {
    pub fn new(mgr: Arc<BrowserManager>) -> Self {
        let dir = mgr.webview_dir();
        let _ = std::fs::create_dir_all(&dir);
        Self { ctx: WebContext::new(Some(dir)), mgr, views: HashMap::new(), active: None, layout: None, size: (1280.0, 800.0) }
    }

    pub fn handle(&mut self, window: &Window, cmd: HostCmd) {
        match cmd {
            HostCmd::Create { id, url, reply } => {
                let r = self.create(window, &id, &url);
                if let Err(e) = &r {
                    tracing::warn!("tarayıcı sekmesi açılamadı: {e}");
                }
                let _ = reply.send(r);
            }
            HostCmd::Close { id } => {
                self.views.remove(&id);
                if self.active.as_deref() == Some(id.as_str()) {
                    self.active = None;
                }
            }
            HostCmd::Show { id } => {
                if self.views.contains_key(&id) {
                    self.active = Some(id);
                    self.place();
                }
            }
            HostCmd::Layout { rect } => {
                if let Some(r) = rect {
                    self.size = (r.w, r.h);
                }
                self.layout = rect;
                self.place();
            }
            HostCmd::Call { id, method, params, reply } => self.call(&id, method, params, reply),
        }
    }

    /// Etkin sekmeyi panelin yerine (panel görünmüyorsa görünür alanın dışına) koyar, diğerlerini gizler.
    fn place(&self) {
        for (id, wv) in &self.views {
            if Some(id) != self.active.as_ref() {
                let _ = wv.set_visible(false);
                continue;
            }
            let r = match self.layout {
                Some(r) => wry_rect(r.x, r.y, r.w, r.h),
                None => wry_rect(AWAY, AWAY, self.size.0, self.size.1),
            };
            let _ = wv.set_bounds(r);
            let _ = wv.set_visible(true);
        }
    }

    fn create(&mut self, window: &Window, id: &str, url: &str) -> Result<(), String> {
        let url = if url.is_empty() { "about:blank" } else { url };
        let (m1, m2, m3, m4) = (self.mgr.clone(), self.mgr.clone(), self.mgr.clone(), self.mgr.clone());
        let (i1, i2, i3) = (id.to_string(), id.to_string(), id.to_string());
        let wv = WebViewBuilder::new_with_web_context(&mut self.ctx)
            .with_url(url)
            .with_bounds(wry_rect(AWAY, AWAY, self.size.0, self.size.1))
            .with_visible(false)
            .with_focused(false)
            .with_devtools(cfg!(debug_assertions))
            // Sayfanın açtığı pencere (target=_blank, window.open) FerIDE'de yeni sekme olur.
            .with_new_window_req_handler(move |u: String, _features| {
                m1.host_event(HostEvent::NewWindow { opener: i1.clone(), url: u });
                NewWindowResponse::Deny
            })
            .with_document_title_changed_handler(move |t: String| m2.host_event(HostEvent::Title { id: i2.clone(), title: t }))
            .with_on_page_load_handler(move |_ev: PageLoadEvent, u: String| m3.host_event(HostEvent::Url { id: i3.clone(), url: u }))
            .with_download_started_handler(move |u: String, _path| {
                let allowed = m4.download_allowed();
                m4.host_event(HostEvent::Download { url: u, allowed });
                allowed
            })
            .build_as_child(window)
            .map_err(|e| format!("WebView2 görünümü oluşturulamadı: {e}"))?;
        self.subscribe(&wv, id).map_err(|e| format!("tarayıcı olaylarına bağlanılamadı: {e}"))?;
        self.views.insert(id.to_string(), wv);
        if self.active.is_none() {
            self.active = Some(id.to_string());
        }
        self.place();
        Ok(())
    }

    /// Sekmenin DevTools olaylarını çekirdeğe iletir (bkz. `embedded::EVENTS`).
    fn subscribe(&self, wv: &WebView, id: &str) -> windows::core::Result<()> {
        // SAFETY: WebView2 nesneleri yalnızca bu (arayüz) iş parçacığında kullanılır.
        let core = unsafe { wv.controller().CoreWebView2()? };
        for name in embedded::EVENTS {
            let h = HSTRING::from(*name);
            let recv = unsafe { core.GetDevToolsProtocolEventReceiver(PCWSTR::from_raw(h.as_ptr()))? };
            let (mgr, id, method) = (self.mgr.clone(), id.to_string(), name.to_string());
            let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_sender, args| {
                if let Some(args) = args {
                    let mut p = PWSTR::null();
                    unsafe { args.ParameterObjectAsJson(&mut p)? };
                    let params = serde_json::from_str(&take_pwstr(p)).unwrap_or(Value::Null);
                    mgr.host_event(HostEvent::Cdp { id: id.clone(), method: method.clone(), params });
                }
                Ok(())
            }));
            let mut token = 0i64;
            unsafe { recv.add_DevToolsProtocolEventReceived(&handler, &mut token)? };
        }
        // Adres, sayfa yeniden yüklenmeden de değişir (ör. YouTube'da bir videoya tıklamak); sayfa yükleme olayı bunu
        // bildirmez ve panelde eski adres kalırdı.
        let (mgr, id) = (self.mgr.clone(), id.to_string());
        let handler = SourceChangedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(core) = sender {
                let mut p = PWSTR::null();
                unsafe { core.Source(&mut p)? };
                mgr.host_event(HostEvent::Url { id: id.clone(), url: take_pwstr(p) });
            }
            Ok(())
        }));
        let mut token = 0i64;
        unsafe { core.add_SourceChanged(&handler, &mut token)? };
        Ok(())
    }

    fn call(&self, id: &str, method: String, params: String, reply: tokio::sync::oneshot::Sender<Result<String, String>>) {
        let Some(wv) = self.views.get(id) else {
            let _ = reply.send(Err("sekme kapandı".into()));
            return;
        };
        // Yanıt ya tamamlanma işleyicisinden ya da çağrı hemen başarısız olursa buradan gider.
        let reply = Arc::new(Mutex::new(Some(reply)));
        let r2 = reply.clone();
        let m2 = method.clone();
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |res: windows::core::Result<()>, json: String| {
            if let Some(tx) = r2.lock().unwrap().take() {
                let _ = tx.send(match res {
                    Ok(()) => Ok(json),
                    Err(e) => Err(embedded::error_text(&json, &format!("{m2}: {e}"))),
                });
            }
            Ok(())
        }));
        let (hm, hp) = (HSTRING::from(method.as_str()), HSTRING::from(params.as_str()));
        // SAFETY: arayüz iş parçacığı; dizgiler çağrı süresince yaşar (WebView2 onları kopyalar).
        let res = unsafe {
            wv.controller()
                .CoreWebView2()
                .and_then(|core| core.CallDevToolsProtocolMethod(PCWSTR::from_raw(hm.as_ptr()), PCWSTR::from_raw(hp.as_ptr()), &handler))
        };
        if let Err(e) = res {
            if let Some(tx) = reply.lock().unwrap().take() {
                let _ = tx.send(Err(format!("{method}: {e}")));
            }
        }
    }
}
