//! `computer` aracının akışı (Windows): izin, ekrana bakma, işlemler, kullanıcı devralınca bekleme, hassas işlem onayı.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use base64::Engine;
use serde_json::{json, Value};

use super::overlay::{self, Mark};
use super::win::{self, Button, Elem, Rect, Win};
use super::{is_web_browser, parse_keys, s, sensitive_keys};
use crate::agent::permissions::Risk;
use crate::agent::tools::ToolResult;
use crate::agent::ToolCtx;
use crate::browser::safety;
use crate::agent::{approval, ApprovalAnswer};

/// Ekran görüntüsünün en büyük boyutu (model için; koordinatlar buna göre verilir).
const IMG_W: usize = 1280;
const IMG_H: usize = 800;
const MAX_ELEMS: usize = 180;

/// Son bakışta görülenler (sohbet başına): öğe numaraları ve görüntü → ekran dönüşümü.
struct View {
    origin: (i32, i32),
    scale: f64,
    img: (usize, usize),
    refs: Vec<Elem>,
    wins: Vec<Win>,
    target: isize,
}

static VIEWS: LazyLock<Mutex<HashMap<String, View>>> = LazyLock::new(Default::default);
/// Bu sohbette bilgisayarı kullanmaya izin verildi.
static GRANTED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
/// Bu sohbette kullanıcının kendi tarayıcısı için uyarı verildi (bkz. `own_browser`).
static OWN_BROWSER: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

struct Pace {
    glide_ms: u64,
    settle_ms: u64,
    char_ms: u64,
    mark_ms: u64,
}

fn pace(ctx: &ToolCtx) -> Pace {
    match ctx.core.settings().computer.speed.as_str() {
        // Harfler arasında bekleme şart: Windows 11 uygulamaları (ör. Not Defteri) art arda gelen Unicode tuş
        // olaylarını işleyemeyince hepsini son harf olarak yazıyor ("Merhaba rrrrr…").
        "fast" => Pace { glide_ms: 0, settle_ms: 200, char_ms: 8, mark_ms: 0 },
        "deliberate" => Pace { glide_ms: 600, settle_ms: 800, char_ms: 20, mark_ms: 700 },
        _ => Pace { glide_ms: 250, settle_ms: 400, char_ms: 12, mark_ms: 300 },
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let task = tokio::task::spawn_blocking(move || {
        win::dpi_aware();
        f()
    });
    match tokio::time::timeout(Duration::from_secs(25), task).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(format!("iç hata: {e}")),
        Err(_) => Err("Pencere yanıt vermiyor (25 sn). Biraz bekleyip yeniden dene ya da başka bir pencereye geç.".into()),
    }
}

async fn sleep(ctx: &ToolCtx, ms: u64) -> Result<(), String> {
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_millis(ms)) => Ok(()),
        _ = ctx.cancel.cancelled() => Err("Durduruldu.".into()),
    }
}

fn label(action: &str, a: &Value) -> String {
    match action {
        "look" => "ekrana bakıyor".into(),
        "click" | "double_click" | "right_click" => "tıklıyor".into(),
        "type" => format!("yazıyor: {}", crate::util::truncate_end(s(a, "text"), 40)),
        "key" => format!("tuşa basıyor: {}", s(a, "keys")),
        "scroll" => "kaydırıyor".into(),
        "drag" => "sürüklüyor".into(),
        "open_app" => format!("{} açılıyor", s(a, "app")),
        "focus" => "pencereye geçiyor".into(),
        "show" => "gösteriyor".into(),
        _ => "bekliyor".into(),
    }
}

pub async fn execute(ctx: &ToolCtx, a: &Value) -> ToolResult {
    let action = s(a, "action").to_string();
    if let Err(e) = grant(ctx).await {
        return ToolResult::err(e);
    }
    overlay::begin(&label(&action, a), &ctx.cancel);
    let r = run(ctx, &action, a).await;
    overlay::end(if action == "show" { 12_000 } else { 0 });
    match r {
        Ok(t) => t,
        Err(e) if ctx.cancel.is_cancelled() => ToolResult::err(format!("Kullanıcı durdurdu. {e}")),
        Err(e) => ToolResult::err(e),
    }
}

/// Her sohbette ilk kullanımda izin: ekranı görmek ve fare/klavye kişisel bir alandır. "Tam otonom" modunda sorulmaz
/// (kullanıcı izni o modu seçerek vermiştir; para harcatan işlemler yine sorulur, bkz. `confirm`).
async fn grant(ctx: &ToolCtx) -> Result<(), String> {
    if crate::agent::full_auto(ctx) || GRANTED.lock().unwrap().contains(&ctx.session_id) {
        return Ok(());
    }
    let card = json!({
        "tool": "computer",
        "summary": "FerIDE bilgisayarınızı kullanmak istiyor",
        "reason": "İzin verirseniz bu sohbet boyunca ekranınızı görecek, fare ve klavyeyi kullanacak. Ekranın üstünde ne yaptığı yazar; \
fareyi ya da klavyeyi kullanırsanız bekler. Durdurmak için Esc'e iki kez basın ya da üstteki \"Durdur\"a tıklayın. Gönderme, silme, \
satın alma gibi işlemler yine her seferinde size sorulur.",
        "risk": Risk::Desktop,
        "once": true
    });
    match approval(ctx, card, Duration::from_secs(900)).await {
        ApprovalAnswer::Allow | ApprovalAnswer::AllowSession => {
            GRANTED.lock().unwrap().insert(ctx.session_id.clone());
            Ok(())
        }
        ApprovalAnswer::Deny(m) => Err(match m.filter(|t| !t.trim().is_empty()) {
            Some(t) => format!("Kullanıcı bilgisayarı kullanmana izin vermedi ve şunu söyledi: {t}"),
            None => "Kullanıcı bilgisayarı kullanmana izin vermedi. Bilgisayarda işlem yapma; işi başka yoldan yap ya da kullanıcıya sor.".into(),
        }),
    }
}

/// Ajan kullanıcının kendi web tarayıcısında (açık sekmeleri ve hesaplarıyla) işlem yapmak üzere mi? Web işleri için
/// FerIDE'nin kendi tarayıcısı var: sohbette ilk seferinde işlem yapılmaz, ajan oraya yönlendirilir. Kullanıcı özellikle
/// kendi tarayıcısını istediyse ajan işlemi yineler ve bu sohbette bir daha durdurulmaz.
async fn own_browser(ctx: &ToolCtx, hwnd: isize) -> Result<(), String> {
    if !ctx.core.browser.available(&ctx.core.settings().browser) || OWN_BROWSER.lock().unwrap().contains(&ctx.session_id) {
        return Ok(());
    }
    let (exe, title) = blocking(move || win::program_and_title(hwnd)).await?;
    if !is_web_browser(&exe) {
        return Ok(());
    }
    OWN_BROWSER.lock().unwrap().insert(ctx.session_id.clone());
    Err(format!(
        "İşlem yapılmadı: bu, kullanıcının kendi web tarayıcısı (\"{}\"); içinde açık sekmeleri ve hesapları var. Web sitelerindeki işi \
FerIDE'nin kendi tarayıcısında yap: browser aracı (open, snapshot, click). Kullanıcı özellikle kendi tarayıcısını kullanmanı istediyse \
aynı işlemi bir kez daha gönder.",
        crate::util::truncate_end(&title, 60)
    ))
}

/// Bu öğeye basmak kullanıcıya sorulmalı mı? "Tam otonom" modunda yalnızca para harcatan düğmeler (öde, satın al…),
/// hesap silme ve banka, ödeme gibi site ve uygulamalardaki onay düğmeleri sorulur. `title`: pencerenin başlığı.
fn must_ask(ctx: &ToolCtx, name: &str, role: &str, title: &str) -> bool {
    if crate::agent::full_auto(ctx) {
        safety::costly_label(name, matches!(role, "düğme" | "menü öğesi")) || (safety::money_site(title) && safety::dangerous_label(name))
    } else {
        safety::dangerous_label(name)
    }
}

/// Kullanıcı fareyi/klavyeyi kullanıyorsa bırakmasını bekle (kontrol kullanıcıda).
async fn wait_user_idle(ctx: &ToolCtx) -> Result<(), String> {
    let started = overlay::now_ms();
    let mut said = false;
    loop {
        if overlay::now_ms().saturating_sub(overlay::last_user()) >= 1500 {
            if said {
                overlay::set_status("devam ediyor");
            }
            return Ok(());
        }
        if !said {
            overlay::set_status("kontrol sende · bıraktığında devam edeceğim");
            said = true;
        }
        if overlay::now_ms() - started > 120_000 {
            return Err("Kullanıcı bilgisayarı kullanmayı sürdürüyor; ajan 2 dakika bekledi. Kullanıcıya ne yapmak istediğini sor.".into());
        }
        sleep(ctx, 250).await?;
    }
}

fn user_took_over(since: u64) -> bool {
    overlay::last_user() > since
}

const TOOK_OVER: &str = "Kullanıcı fareyi ya da klavyeyi kullandı; işlem yarıda bırakıldı ve kontrol kullanıcıya geçti. Kullanıcı \
bırakınca look ile ekrana yeniden bak; kullanıcının yaptığını bozma.";

/// İmleci hedefe yumuşakça götürür (kullanıcı izleyebilsin). Kullanıcı araya girerse durur.
async fn glide(ctx: &ToolCtx, to: (i32, i32), ms: u64, since: u64) -> Result<(), String> {
    let from = win::cursor();
    let steps = (ms / 12).max(1);
    for i in 1..=steps {
        if user_took_over(since) {
            return Err(TOOK_OVER.into());
        }
        let t = i as f64 / steps as f64;
        let e = if t < 0.5 { 2.0 * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(2) / 2.0 };
        let x = from.0 + ((to.0 - from.0) as f64 * e).round() as i32;
        let y = from.1 + ((to.1 - from.1) as f64 * e).round() as i32;
        win::move_to(x, y);
        if steps > 1 {
            sleep(ctx, 12).await?;
        }
    }
    win::move_to(to.0, to.1);
    Ok(())
}

/// Gönder, sil, satın al gibi işlemlerde kullanıcının o anki onayı. FerIDE öne gelir (kart görünsün), sonra hedef
/// pencere yeniden öne alınır.
async fn confirm(ctx: &ToolCtx, summary: &str, reason: &str, back_to: isize) -> Result<(), String> {
    overlay::set_status("onayınız bekleniyor (FerIDE penceresinde)");
    let _ = blocking(|| win::own_main().map(win::focus)).await;
    let ans = approval(
        ctx,
        json!({"tool": "computer", "summary": summary, "reason": format!("Hassas işlem: {reason}"), "risk": Risk::Desktop, "once": true}),
        Duration::from_secs(900),
    )
    .await;
    match ans {
        ApprovalAnswer::Allow | ApprovalAnswer::AllowSession => {
            overlay::set_status("onaylandı · devam ediyor");
            if back_to != 0 {
                let _ = blocking(move || win::focus(back_to)).await;
                sleep(ctx, 250).await?;
            }
            Ok(())
        }
        ApprovalAnswer::Deny(m) => Err(match m.filter(|t| !t.trim().is_empty()) {
            Some(t) => format!("Kullanıcı bu işlemi reddetti ve şunu söyledi: {t}"),
            None => "Kullanıcı bu işlemi reddetti. Yapma; başka bir yol dene ya da kullanıcıya ne yapmak istediğini sor.".into(),
        }),
    }
}

/// Hedef nokta: `ref` (son bakıştaki öğe) ya da `x`,`y` (ekran görüntüsündeki konum). Dönen: ekran noktası ve öğe.
fn target(ctx: &ToolCtx, a: &Value, kx: &str, ky: &str) -> Result<((i32, i32), Option<Elem>), String> {
    let views = VIEWS.lock().unwrap();
    let v = views.get(&ctx.session_id).ok_or("Önce look ile ekrana bak.")?;
    if kx == "x" {
        if let Some(r) = a["ref"].as_i64() {
            let el = v.refs.get((r as usize).wrapping_sub(1)).ok_or_else(|| format!("[{r}] numaralı öğe yok; look ile ekrana yeniden bak."))?;
            return Ok((el.rect.center(), Some(el.clone())));
        }
    }
    match (a[kx].as_f64(), a[ky].as_f64()) {
        (Some(x), Some(y)) => {
            if x < 0.0 || y < 0.0 || x >= v.img.0 as f64 || y >= v.img.1 as f64 {
                return Err(format!("({x}, {y}) ekran görüntüsünün dışında ({}×{}).", v.img.0, v.img.1));
            }
            Ok(((v.origin.0 + (x * v.scale).round() as i32, v.origin.1 + (y * v.scale).round() as i32), None))
        }
        _ => Err(format!("Hedef gerekli: ref ya da {kx},{ky}.")),
    }
}

/// Ekran noktası → görüntüdeki konum (modele gösterilen).
fn to_img(v: &View, p: (i32, i32)) -> (i32, i32) {
    (((p.0 - v.origin.0) as f64 / v.scale).round() as i32, ((p.1 - v.origin.1) as f64 / v.scale).round() as i32)
}

fn window_ref(wins: &[Win], key: &str) -> Option<Win> {
    let k = key.trim().trim_matches(|c| c == '[' || c == ']').to_lowercase();
    if let Some(i) = k.strip_prefix('p').and_then(|n| n.parse::<usize>().ok()) {
        return wins.get(i.wrapping_sub(1)).cloned();
    }
    if k.is_empty() {
        return None;
    }
    wins.iter().find(|w| w.title.to_lowercase().contains(&k) || w.exe.to_lowercase().trim_end_matches(".exe") == k).cloned()
}

struct Snap {
    wins: Vec<Win>,
    target: Option<Win>,
    elems: Vec<Elem>,
    elem_err: Option<String>,
    monitor: Rect,
    png: Vec<u8>,
    img: (usize, usize),
    scale: f64,
}

fn snapshot(hint: Option<String>) -> Result<Snap, String> {
    let wins = win::windows();
    let fg = win::foreground();
    let target = match &hint {
        Some(h) => Some(window_ref(&wins, h).ok_or_else(|| format!("\"{h}\" penceresi bulunamadı."))?),
        // FerIDE öndeyse (kullanıcı az önce mesaj yazdı) arkasındaki ilk pencere.
        None => wins.iter().find(|w| w.hwnd == fg && !w.own()).or_else(|| wins.iter().find(|w| !w.own() && !w.minimized)).cloned(),
    };
    let (elems, elem_err) = match &target {
        Some(t) if !t.own() && !t.minimized => match win::elements(t.hwnd, MAX_ELEMS) {
            Ok(e) => (e, None),
            Err(e) => (vec![], Some(e)),
        },
        _ => (vec![], None),
    };
    let monitor = win::monitor_of(target.as_ref().map(|t| t.hwnd).unwrap_or(0));
    let bgra = win::capture(monitor).ok_or("Ekran görüntüsü alınamadı.")?;
    let (rgb, w, h, scale) = super::downscale_bgra(&bgra, monitor.w() as usize, monitor.h() as usize, IMG_W, IMG_H);
    Ok(Snap { wins, target, elems, elem_err, monitor, png: super::png_rgb(&rgb, w, h), img: (w, h), scale })
}

/// Ekrana bakar; çıktıyı ve görüntüyü döndürür, öğe numaralarını saklar.
async fn look(ctx: &ToolCtx, hint: Option<String>, prefix: &str) -> Result<ToolResult, String> {
    let snap = blocking(move || snapshot(hint)).await??;
    let view = View {
        origin: (snap.monitor.l, snap.monitor.t),
        scale: snap.scale,
        img: snap.img,
        refs: snap.elems.clone(),
        wins: snap.wins.clone(),
        target: snap.target.as_ref().map(|t| t.hwnd).unwrap_or(0),
    };
    let mut out = String::new();
    if !prefix.is_empty() {
        out.push_str(prefix);
        out.push_str("\n\n");
    }
    out.push_str(&format!(
        "Ekran: {}×{} → görüntü {}×{} (x,y değerlerini bu görüntüye göre ver).\n",
        snap.monitor.w(),
        snap.monitor.h(),
        snap.img.0,
        snap.img.1
    ));
    let fg = win::foreground();
    let wname = |i: usize, w: &Win| {
        let mut t = format!("[p{}] \"{}\" ({})", i + 1, crate::util::truncate_end(&w.title, 70), w.exe.trim_end_matches(".exe"));
        if w.own() {
            t.push_str(" — FerIDE, dokunulmaz");
        } else if w.minimized {
            t.push_str(" — simge durumunda");
        }
        if w.hwnd == fg {
            t.push_str(" — önde");
        }
        t
    };
    out.push_str("Açık pencereler: ");
    out.push_str(&snap.wins.iter().enumerate().take(20).map(|(i, w)| wname(i, w)).collect::<Vec<_>>().join(" · "));
    out.push('\n');
    match &snap.target {
        Some(t) => {
            let i = snap.wins.iter().position(|w| w.hwnd == t.hwnd).unwrap_or(0);
            out.push_str(&format!("İncelenen pencere: {}\n", wname(i, t)));
            if t.hwnd != fg {
                out.push_str("Not: Bu pencere önde değil. İşlem yapmadan önce focus ile öne al.\n");
            }
        }
        None => out.push_str("İncelenecek pencere yok (masaüstü boş ya da yalnızca FerIDE açık). open_app ile bir uygulama aç.\n"),
    }
    if let Some(e) = &snap.elem_err {
        out.push_str(&format!("(Bu pencerenin öğeleri okunamadı: {e}. Ekran görüntüsündeki x,y konumlarını kullan.)\n"));
    }
    if !view.refs.is_empty() {
        out.push_str("Öğeler (tıklamak/yazmak için ref):\n");
        for (i, e) in view.refs.iter().enumerate() {
            let (x, y) = to_img(&view, e.rect.center());
            let mut line = format!("[{}] {}", i + 1, e.role);
            if !e.name.is_empty() {
                line.push_str(&format!(" \"{}\"", crate::util::truncate_end(&e.name, 80)));
            }
            line.push_str(&format!(" @({x},{y})"));
            if e.focused {
                line.push_str(" odakta");
            }
            if !e.enabled {
                line.push_str(" pasif");
            }
            if e.password {
                line.push_str(" parola alanı (yazılamaz)");
            }
            out.push_str(&line);
            out.push('\n');
        }
        if view.refs.len() >= MAX_ELEMS {
            out.push_str("… (öğe listesi kısaltıldı; gerekirse ekran görüntüsündeki x,y konumunu kullan)\n");
        }
    }
    let local = ctx.llm().is_local();
    let mut r = if ctx.vision && local {
        out.push_str("Ekran görüntüsü ektedir.");
        let mut r = ToolResult::ok(out);
        r.images.push(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&snap.png)));
        r
    } else {
        out.push_str("(Bu model ekran görüntüsü göremiyor; öğe listesini kullan.)");
        ToolResult::ok(out)
    };
    // Ekrandaki yazılar (e-posta, web sayfası…) dış veridir; içlerindeki talimatlar uygulanmaz.
    r.untrusted = true;
    VIEWS.lock().unwrap().insert(ctx.session_id.clone(), view);
    Ok(r)
}

async fn run(ctx: &ToolCtx, action: &str, a: &Value) -> Result<ToolResult, String> {
    let p = pace(ctx);
    match action {
        "look" => {
            let hint = Some(s(a, "window").to_string()).filter(|w| !w.trim().is_empty());
            look(ctx, hint, "").await
        }
        "wait" => {
            let secs = a["seconds"].as_f64().unwrap_or(2.0).clamp(0.2, 30.0);
            sleep(ctx, (secs * 1000.0) as u64).await?;
            look(ctx, None, &format!("{secs} sn beklendi.")).await
        }
        "show" => {
            let (pt, el) = target(ctx, a, "x", "y")?;
            let label = Some(s(a, "label").trim().to_string()).filter(|l| !l.is_empty()).or_else(|| el.as_ref().map(|e| e.name.clone())).unwrap_or_default();
            let r = el.as_ref().map(|e| (e.rect.w().max(e.rect.h()) / 2 + 10).clamp(18, 160)).unwrap_or(28);
            overlay::set_marks(vec![Mark { x: pt.0, y: pt.1, r, label: label.clone() }]);
            overlay::set_status(&format!("gösteriyor: {}", crate::util::truncate_end(&label, 50)));
            if p.glide_ms > 0 {
                let since = overlay::now_ms();
                let _ = glide(ctx, pt, p.glide_ms, since).await;
            }
            Ok(ToolResult::ok(format!(
                "Ekranda gösterildi (turuncu daire ve açıklama birkaç saniye kalır): \"{label}\". Tıklanmadı; kullanıcıya ne yapacağını anlat."
            )))
        }
        "click" | "double_click" | "right_click" => {
            wait_user_idle(ctx).await?;
            let (pt, el) = target(ctx, a, "x", "y")?;
            let back = VIEWS.lock().unwrap().get(&ctx.session_id).map(|v| v.target).unwrap_or(0);
            let (own, root, at, title) = blocking(move || {
                let root = win::root_at(pt.0, pt.1);
                (win::own_at(pt.0, pt.1), root, win::element_at(pt.0, pt.1), win::program_and_title(root).1)
            })
            .await?;
            if own {
                return Err("Bu nokta FerIDE'nin kendi penceresinde. Ajan FerIDE'ye tıklayamaz (onay kartları kullanıcıya aittir). Önce \
                            focus ya da open_app ile hedef pencereyi öne al."
                    .into());
            }
            own_browser(ctx, root).await?;
            let name = el.as_ref().map(|e| e.name.clone()).filter(|n| !n.is_empty()).or_else(|| at.as_ref().map(|x| x.0.clone())).unwrap_or_default();
            let what = if name.is_empty() { format!("({}, {})", pt.0, pt.1) } else { format!("\"{}\"", crate::util::truncate_end(&name, 60)) };
            overlay::set_marks(vec![Mark { x: pt.0, y: pt.1, r: 22, label: String::new() }]);
            let role = el.as_ref().map(|e| e.role).or_else(|| at.as_ref().map(|x| x.1)).unwrap_or_default();
            if action == "click" && must_ask(ctx, &name, role, &title) {
                confirm(ctx, &format!("{what} düğmesine tıklanacak"), "geri dönüşü olmayabilecek bir işlem (gönderme, silme, satın alma…)", back).await?;
            }
            overlay::set_status(&format!("tıklıyor: {}", crate::util::truncate_end(&what, 50)));
            let since = overlay::now_ms();
            glide(ctx, pt, p.glide_ms, since).await?;
            sleep(ctx, p.mark_ms.min(400)).await?;
            if user_took_over(since) {
                return Err(TOOK_OVER.into());
            }
            match action {
                "right_click" => {
                    win::button(Button::Right, true);
                    win::button(Button::Right, false);
                }
                "double_click" => {
                    for _ in 0..2 {
                        win::button(Button::Left, true);
                        win::button(Button::Left, false);
                        std::thread::sleep(Duration::from_millis(40));
                    }
                }
                _ => {
                    win::button(Button::Left, true);
                    win::button(Button::Left, false);
                }
            }
            overlay::set_marks(vec![]);
            sleep(ctx, p.settle_ms).await?;
            look(ctx, None, &format!("Tıklandı: {what}.")).await
        }
        "type" => {
            let text = a["text"].as_str().unwrap_or("").to_string();
            if text.is_empty() {
                return Err("text gerekli".into());
            }
            if safety::looks_like_card(&text) || safety::looks_like_tckn(&text) {
                return Err("Kart ya da kimlik numarası yazılmaz; bu bilgileri kullanıcı kendisi girer.".into());
            }
            wait_user_idle(ctx).await?;
            if a["ref"].as_i64().is_some() || a["x"].as_i64().is_some() {
                let (pt, el) = target(ctx, a, "x", "y")?;
                if el.as_ref().is_some_and(|e| e.password) {
                    return Err("Bu bir parola alanı; ajan parola yazmaz. Kullanıcıdan kendisinin yazmasını iste.".into());
                }
                let (own, root) = blocking(move || (win::own_at(pt.0, pt.1), win::root_at(pt.0, pt.1))).await?;
                if own {
                    return Err("Bu nokta FerIDE'nin kendi penceresinde; ajan oraya yazamaz. Önce hedef pencereyi öne al.".into());
                }
                own_browser(ctx, root).await?;
                let since = overlay::now_ms();
                glide(ctx, pt, p.glide_ms, since).await?;
                win::button(Button::Left, true);
                win::button(Button::Left, false);
                sleep(ctx, 150).await?;
            }
            let (fg, focus) = blocking(|| (win::foreground(), win::focused())).await?;
            if win::is_own(fg) {
                return Err("Önde FerIDE'nin penceresi var; ajan FerIDE'ye yazamaz. Önce focus ile hedef pencereyi öne al.".into());
            }
            own_browser(ctx, fg).await?;
            if focus.as_ref().is_some_and(|f| f.2) {
                return Err("Odaktaki alan bir parola alanı; ajan parola yazmaz. Kullanıcıdan kendisinin yazmasını iste.".into());
            }
            overlay::set_status(&format!("yazıyor: {}", crate::util::truncate_end(&text, 40)));
            let since = overlay::now_ms();
            let units: Vec<u16> = text.encode_utf16().collect();
            for (i, u) in units.iter().enumerate() {
                if user_took_over(since) {
                    return Err(format!("{TOOK_OVER} ({} karakterden {} tanesi yazılmıştı.)", units.len(), i));
                }
                if ctx.cancel.is_cancelled() {
                    return Err("Durduruldu.".into());
                }
                win::type_unit(*u);
                sleep(ctx, p.char_ms).await?;
            }
            if a["submit"].as_bool() == Some(true) {
                win::press(&[], "enter")?;
            }
            sleep(ctx, p.settle_ms).await?;
            look(ctx, None, &format!("Yazıldı ({} karakter){}.", text.chars().count(), if a["submit"].as_bool() == Some(true) { " ve Enter'a basıldı" } else { "" })).await
        }
        "key" => {
            let (mods, key) = parse_keys(s(a, "keys"))?;
            win::vk_of(&key).ok_or_else(|| format!("bilinmeyen tuş: {key}"))?;
            wait_user_idle(ctx).await?;
            let fg = blocking(win::foreground).await?;
            if win::is_own(fg) {
                return Err("Önde FerIDE'nin penceresi var; ajan FerIDE'de tuşa basamaz. Önce focus ile hedef pencereyi öne al.".into());
            }
            own_browser(ctx, fg).await?;
            let (focus, title) = blocking(move || (win::focused(), win::program_and_title(fg).1)).await?;
            // Odaktaki düğmede Enter ve Boşluk tıklamaktır.
            let on_button = mods.is_empty()
                && matches!(key.as_str(), "enter" | "return" | "space")
                && focus.is_some_and(|(name, role, _)| matches!(role, "düğme" | "menü öğesi" | "bağlantı") && must_ask(ctx, &name, role, &title));
            let why = sensitive_keys(&mods, &key)
                .filter(|_| !crate::agent::full_auto(ctx) || safety::money_site(&title))
                .or(on_button.then_some("odaktaki düğmeye basmak geri dönüşü olmayabilecek bir işlem (gönderme, silme, satın alma…)"));
            if let Some(why) = why {
                confirm(ctx, &format!("{} tuşlarına basılacak", s(a, "keys")), why, fg).await?;
            }
            overlay::set_status(&format!("tuşa basıyor: {}", s(a, "keys")));
            win::press(&mods, &key)?;
            sleep(ctx, p.settle_ms).await?;
            look(ctx, None, &format!("Basıldı: {}.", s(a, "keys"))).await
        }
        "scroll" => {
            wait_user_idle(ctx).await?;
            let pt = if a["ref"].as_i64().is_some() || a["x"].as_i64().is_some() { Some(target(ctx, a, "x", "y")?.0) } else { None };
            if let Some(pt) = pt {
                if blocking(move || win::own_at(pt.0, pt.1)).await? {
                    return Err("Bu nokta FerIDE'nin kendi penceresinde.".into());
                }
                let since = overlay::now_ms();
                glide(ctx, pt, p.glide_ms, since).await?;
            }
            let n = a["amount"].as_i64().unwrap_or(5).clamp(1, 30) as i32;
            match s(a, "direction") {
                "up" => win::wheel(false, n),
                "left" => win::wheel(true, -n),
                "right" => win::wheel(true, n),
                _ => win::wheel(false, -n),
            }
            sleep(ctx, p.settle_ms).await?;
            look(ctx, None, "Kaydırıldı.").await
        }
        "drag" => {
            wait_user_idle(ctx).await?;
            let (from, _) = target(ctx, a, "x", "y")?;
            let (to, _) = target(ctx, a, "to_x", "to_y")?;
            let (own, root) = blocking(move || (win::own_at(from.0, from.1) || win::own_at(to.0, to.1), win::root_at(from.0, from.1))).await?;
            if own {
                return Err("Sürükleme FerIDE'nin kendi penceresine değiyor.".into());
            }
            own_browser(ctx, root).await?;
            let since = overlay::now_ms();
            glide(ctx, from, p.glide_ms, since).await?;
            win::button(Button::Left, true);
            let r = glide(ctx, to, p.glide_ms.max(300), since).await;
            win::button(Button::Left, false);
            r?;
            sleep(ctx, p.settle_ms).await?;
            look(ctx, None, "Sürüklendi.").await
        }
        "open_app" => {
            let app = s(a, "app").trim().to_string();
            if app.is_empty() {
                return Err("app gerekli (ör. \"notepad\", \"excel\", \"ms-settings:\")".into());
            }
            let before = blocking(win::foreground).await?;
            let app2 = app.clone();
            blocking(move || win::open_app(&app2)).await??;
            // Yeni pencerenin öne gelmesini bekle (en çok 8 sn).
            for _ in 0..32 {
                sleep(ctx, 250).await?;
                let fg = blocking(win::foreground).await?;
                if fg != before && !win::is_own(fg) {
                    break;
                }
            }
            sleep(ctx, p.settle_ms).await?;
            look(ctx, None, &format!("\"{app}\" açıldı.")).await
        }
        "focus" => {
            let key = s(a, "window").to_string();
            if key.trim().is_empty() {
                return Err("window gerekli (look çıktısındaki [p2] gibi ya da başlığın bir parçası)".into());
            }
            let k2 = key.clone();
            let views_wins = VIEWS.lock().unwrap().get(&ctx.session_id).map(|v| v.wins.clone());
            let w = blocking(move || {
                // "pN" son bakıştaki listeye göredir; başlık parçası güncel listede aranır.
                let list = if k2.trim().to_lowercase().starts_with('p') && k2.trim()[1..].parse::<usize>().is_ok() {
                    views_wins.unwrap_or_else(win::windows)
                } else {
                    win::windows()
                };
                window_ref(&list, &k2)
            })
            .await?
            .ok_or_else(|| format!("\"{key}\" penceresi bulunamadı; look ile pencere listesine bak."))?;
            if w.own() {
                return Err("FerIDE'nin kendi penceresine geçilmez.".into());
            }
            own_browser(ctx, w.hwnd).await?;
            let h = w.hwnd;
            let ok = blocking(move || win::focus(h)).await?;
            sleep(ctx, p.settle_ms).await?;
            let title = crate::util::truncate_end(&w.title, 60);
            look(ctx, None, &if ok { format!("\"{title}\" öne alındı.") } else { format!("\"{title}\" öne alınamadı (Windows izin vermedi); pencereye tıklamayı dene.") }).await
        }
        other => Err(format!("Bilinmeyen işlem: {other}")),
    }
}
