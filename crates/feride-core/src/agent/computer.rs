//! `computer` aracı: ajan bilgisayarı kullanıcı gibi kullanır. Ekrana bakar (ekran görüntüsü + etkin pencerenin
//! düğme, alan, menü gibi öğeleri), gerçek fare imleciyle tıklar, yazar, kısayol tuşlarına basar, kaydırır, sürükler,
//! uygulama açar ve pencere değiştirir. `show` ile tıklamadan ekranda bir yeri daire içine alıp açıklar (öğretme).
//!
//! Ajan çalışırken ekranın üstünde ne yaptığını söyleyen küçük bir panel ve hedefi gösteren işaretler belirir.
//! Kullanıcı Esc'e iki kez basarak ya da paneldeki "Durdur"a tıklayarak ajanı durdurur; fareyi ya da klavyeyi
//! kullanınca ajan bekler (kontrol kullanıcıya geçer), bırakınca devam eder.
//!
//! Güvenlik: her sohbette ilk kullanımda izin istenir ("Tam otonom" modunda sorulmaz); plan modunda yalnızca ekrana
//! bakılır; gönder, sil, satın al gibi düğmeler ve Ctrl+Enter / Shift+Delete her seferinde onaya gelir ("Tam otonom"da
//! yalnızca para harcatan düğmeler ve hesap silme); parola alanlarına ve kart numarası yazılmaz; FerIDE'nin kendi
//! penceresine (onay kartları) dokunulmaz. Ekran görüntüleri diske yazılmaz.
//!
//! Şimdilik Windows'ta (`imp`, `win`, `overlay`); diğer sistemlerde araç listelenmez.

use serde_json::{json, Value};

use super::permissions::Risk;
use super::tools::{Assessment, ToolResult};
use super::ToolCtx;

#[cfg(windows)]
mod imp;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
mod win;

fn s<'a>(a: &'a Value, k: &str) -> &'a str {
    a.get(k).and_then(|v| v.as_str()).unwrap_or("")
}

/// Ajan bilgisayarı kullanırken ekranın üstünde beliren panel görünüyor mu?
pub fn panel_visible() -> bool {
    #[cfg(windows)]
    return overlay::visible();
    #[cfg(not(windows))]
    false
}

/// Araç bu sistemde ve ayarlarda açık mı?
pub fn available(core: &crate::core::Core) -> bool {
    cfg!(windows) && core.settings().computer.enabled
}

pub fn spec() -> Value {
    json!({"type": "function", "function": {
        "name": "computer",
        "description": "Bilgisayarı kullanıcı gibi kullanır: masaüstü uygulamaları (Not Defteri, Excel, Word, Paint, Dosya Gezgini, \
Ayarlar…) ve pencereler arası işler. Önce look ile ekrana bak: ekran görüntüsü ve etkin pencerenin [numaralı] öğeleri gelir; tıklama ve \
yazmada öğeye ref ile başvur (en güvenilir yol), öğe listede yoksa ekran görüntüsündeki x,y konumunu ver. Her işlemden sonra ekranın \
yeni hali döner. FerIDE'nin kendi penceresi öndeyse önce focus ya da open_app ile hedef pencereye geç. Kullanıcıya bir şeyin nerede \
olduğunu göstermek ya da öğretmek için show kullan (tıklamaz). Web sitelerindeki işler (arama, video açma, form…) için browser aracını \
kullan; kullanıcının kendi tarayıcı penceresine (Chrome, Edge…) yalnızca kullanıcı özellikle isterse dokun. Parola alanlarına ve kart \
numarası yazamazsın; giriş ve ödeme kullanıcıdadır.",
        "parameters": {"type": "object", "properties": {
            "action": {"type": "string",
                "enum": ["look", "click", "double_click", "right_click", "type", "key", "scroll", "drag", "open_app", "focus", "show", "wait"],
                "description": "look: ekrana bak · click/double_click/right_click: tıkla · type: yazı yaz (ref verilirse önce o alana tıklar) · \
key: tuş ya da kısayol (keys: \"ctrl+s\", \"enter\", \"alt+tab\", \"win+r\") · scroll: kaydır · drag: x,y'den to_x,to_y'ye sürükle · \
open_app: uygulama aç (app: \"notepad\", \"calc\", \"mspaint\", \"excel\", \"ms-settings:\", tam yol) · focus: pencereye geç (window) · \
show: bir yeri daire içine alıp label ile açıkla (tıklamaz) · wait: seconds kadar bekle"},
            "ref": {"type": "integer", "description": "look çıktısındaki öğe numarası ([12] → 12)"},
            "x": {"type": "integer", "description": "Ekran görüntüsündeki yatay konum (piksel)"},
            "y": {"type": "integer", "description": "Ekran görüntüsündeki dikey konum (piksel)"},
            "to_x": {"type": "integer"},
            "to_y": {"type": "integer"},
            "text": {"type": "string", "description": "type: yazılacak metin (\\n yeni satır)"},
            "keys": {"type": "string"},
            "submit": {"type": "boolean", "description": "type: yazdıktan sonra Enter'a bas"},
            "direction": {"type": "string", "enum": ["down", "up", "left", "right"]},
            "amount": {"type": "integer", "description": "scroll: kaç adım (varsayılan 5)"},
            "app": {"type": "string"},
            "window": {"type": "string", "description": "look/focus: pencere numarası (look çıktısındaki [p2] → \"p2\") ya da başlığının bir parçası"},
            "label": {"type": "string", "description": "show: ekranda dairenin yanında görünecek kısa açıklama"},
            "seconds": {"type": "number"}
        }, "required": ["action"]}
    }})
}

/// İzin katmanı için çağrının özeti. Hassas tıklama/tuşların kesin denetimi `execute` içinde, işlemden hemen önce
/// (hedef öğenin adı bilinince) yapılır.
pub fn assess(_ctx: &ToolCtx, a: &Value) -> Assessment {
    let action = s(a, "action");
    let mut asm = Assessment { summary: format!("Bilgisayar: {action}"), risk: Risk::Desktop, ..Default::default() };
    let at = || match (a["ref"].as_i64(), a["x"].as_i64(), a["y"].as_i64()) {
        (Some(r), _, _) => format!("[{r}]"),
        (None, Some(x), Some(y)) => format!("({x}, {y})"),
        _ => String::new(),
    };
    match action {
        "look" | "wait" | "show" => {
            asm.risk = Risk::Read;
            asm.summary = match action {
                "look" => "Bilgisayar: ekrana bak".into(),
                "wait" => "Bilgisayar: bekle".into(),
                _ => format!("Bilgisayar: göster {} {}", at(), crate::util::truncate_end(s(a, "label"), 60)),
            };
        }
        "click" | "double_click" | "right_click" => asm.summary = format!("Bilgisayar: tıkla {}", at()),
        "type" => asm.summary = format!("Bilgisayar: yaz \"{}\"", crate::util::truncate_end(s(a, "text"), 80)),
        "key" => asm.summary = format!("Bilgisayar: tuş {}", s(a, "keys")),
        "scroll" => asm.summary = format!("Bilgisayar: kaydır {}", s(a, "direction")),
        "drag" => asm.summary = format!("Bilgisayar: sürükle {}", at()),
        "focus" => asm.summary = format!("Bilgisayar: pencereye geç {}", s(a, "window")),
        "open_app" => {
            // Program çalıştırmak komut çalıştırmakla aynı risktir (plan modunda yok, onay modlarında sorulur).
            let app = s(a, "app").trim().to_string();
            asm.summary = format!("Bilgisayar: uygulama aç {app}");
            asm.risk = Risk::Execute;
            asm.command = Some(app);
        }
        other => asm.block = Some(format!("Bilinmeyen işlem: {other}")),
    }
    asm
}

#[cfg(windows)]
pub async fn execute(ctx: &ToolCtx, a: &Value) -> ToolResult {
    imp::execute(ctx, a).await
}

#[cfg(not(windows))]
pub async fn execute(_ctx: &ToolCtx, _a: &Value) -> ToolResult {
    ToolResult::err("Bilgisayarı kullanma şimdilik yalnızca Windows'ta var.")
}

/// Ekran görüntüsünü küçültür: BGRA (satır satır, `w`×`h`) → en fazla `max_w`×`max_h` RGB, alan ortalamasıyla
/// (yazılar okunur kalsın). Dönen: (rgb, yeni genişlik, yeni yükseklik, ölçek = eski/yeni).
pub fn downscale_bgra(bgra: &[u8], w: usize, h: usize, max_w: usize, max_h: usize) -> (Vec<u8>, usize, usize, f64) {
    let scale = (w as f64 / max_w as f64).max(h as f64 / max_h as f64).max(1.0);
    let (nw, nh) = (((w as f64 / scale).round() as usize).max(1), ((h as f64 / scale).round() as usize).max(1));
    let mut out = vec![0u8; nw * nh * 3];
    for dy in 0..nh {
        let sy0 = (dy as f64 * scale) as usize;
        let sy1 = (((dy + 1) as f64 * scale) as usize).clamp(sy0 + 1, h);
        for dx in 0..nw {
            let sx0 = (dx as f64 * scale) as usize;
            let sx1 = (((dx + 1) as f64 * scale) as usize).clamp(sx0 + 1, w);
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            for sy in sy0..sy1 {
                let row = sy * w * 4;
                for sx in sx0..sx1 {
                    let i = row + sx * 4;
                    b += bgra[i] as u32;
                    g += bgra[i + 1] as u32;
                    r += bgra[i + 2] as u32;
                    n += 1;
                }
            }
            let o = (dy * nw + dx) * 3;
            out[o] = (r / n) as u8;
            out[o + 1] = (g / n) as u8;
            out[o + 2] = (b / n) as u8;
        }
    }
    (out, nw, nh, w as f64 / nw as f64)
}

/// RGB (8 bit) → PNG. Satır süzgeci "Sub": düz renkli arayüz alanları iyi sıkışır.
pub fn png_rgb(rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for y in 0..h {
        raw.push(1u8);
        let row = &rgb[y * w * 3..(y + 1) * w * 3];
        for x in 0..w * 3 {
            let left = if x >= 3 { row[x - 3] } else { 0 };
            raw.push(row[x].wrapping_sub(left));
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let _ = z.write_all(&raw);
    let idat = z.finish().unwrap_or_default();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    };
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &idat);
    chunk(b"IEND", &[]);
    out
}

/// "ctrl+shift+s" → (değiştiriciler, tuş). Tuş adı küçük harfe çevrilir; boşsa hata.
pub fn parse_keys(keys: &str) -> Result<(Vec<String>, String), String> {
    let parts: Vec<String> = keys.split('+').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
    let Some((key, mods)) = parts.split_last() else { return Err("keys gerekli (ör. \"ctrl+s\", \"enter\")".into()) };
    let norm = |m: &str| match m {
        "control" | "ctl" => "ctrl".to_string(),
        "cmd" | "super" | "meta" | "windows" => "win".to_string(),
        "option" => "alt".to_string(),
        o => o.to_string(),
    };
    let mods: Vec<String> = mods.iter().map(|m| norm(m)).collect();
    if let Some(bad) = mods.iter().find(|m| !["ctrl", "shift", "alt", "win"].contains(&m.as_str())) {
        return Err(format!("bilinmeyen değiştirici tuş: {bad}"));
    }
    Ok((mods, key.clone()))
}

/// Kullanıcının günlük web tarayıcısı mı? (`exe`: "chrome.exe" gibi program adı)
pub fn is_web_browser(exe: &str) -> bool {
    let e = exe.trim().to_lowercase();
    let e = e.strip_suffix(".exe").unwrap_or(&e);
    // "browser": Yandex Browser'ın program adı.
    matches!(e, "chrome" | "msedge" | "firefox" | "brave" | "opera" | "vivaldi" | "chromium" | "arc" | "browser" | "librewolf" | "iexplore")
}

/// Tuş birleşimi kullanıcının o anki onayını gerektiriyor mu? (Mesaj gönderme, kalıcı silme.)
pub fn sensitive_keys(mods: &[String], key: &str) -> Option<&'static str> {
    let has = |m: &str| mods.iter().any(|x| x == m);
    let enter = key == "enter" || key == "return";
    if enter && (has("ctrl") || has("alt")) {
        return Some("Ctrl/Alt+Enter genellikle e-postayı ya da mesajı gönderir");
    }
    if (key == "delete" || key == "del") && has("shift") {
        return Some("Shift+Delete dosyayı Geri Dönüşüm Kutusu'na atmadan kalıcı olarak siler");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_is_valid_and_downscale_keeps_aspect() {
        // 4×2 BGRA: sol yarı kırmızı, sağ yarı mavi.
        let mut bgra = vec![];
        for _y in 0..2 {
            for x in 0..4 {
                bgra.extend_from_slice(if x < 2 { &[0, 0, 255, 255] } else { &[255, 0, 0, 255] });
            }
        }
        let (rgb, w, h, scale) = downscale_bgra(&bgra, 4, 2, 2, 2);
        assert_eq!((w, h), (2, 1));
        assert!((scale - 2.0).abs() < 1e-9);
        assert_eq!(&rgb[..3], &[255, 0, 0]);
        assert_eq!(&rgb[3..6], &[0, 0, 255]);
        let png = png_rgb(&rgb, w, h);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        assert!(png.ends_with(&[0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82]));
        // Küçültme gerekmiyorsa boyut aynı kalır.
        let (_, w, h, scale) = downscale_bgra(&bgra, 4, 2, 1280, 800);
        assert_eq!((w, h, scale), (4, 2, 1.0));
    }

    #[test]
    fn users_own_web_browsers_are_recognized() {
        for n in ["chrome.exe", "CHROME.EXE", "msedge.exe", "firefox", " brave.exe ", "opera.exe", "vivaldi.exe"] {
            assert!(is_web_browser(n), "{n}");
        }
        for n in ["", "notepad.exe", "feride.exe", "eso64.exe", "explorer.exe", "steamwebhelper.exe", "chromedriver.exe", "msedgewebview2.exe"] {
            assert!(!is_web_browser(n), "{n}");
        }
    }

    #[test]
    fn keys_are_parsed_and_sensitive_combos_found() {
        assert_eq!(parse_keys("Ctrl+Shift+S").unwrap(), (vec!["ctrl".to_string(), "shift".to_string()], "s".to_string()));
        assert_eq!(parse_keys("enter").unwrap(), (vec![], "enter".to_string()));
        assert_eq!(parse_keys("cmd+space").unwrap().0, vec!["win".to_string()]);
        assert!(parse_keys("").is_err());
        assert!(parse_keys("hyper+x").is_err());
        let (m, k) = parse_keys("ctrl+enter").unwrap();
        assert!(sensitive_keys(&m, &k).is_some());
        let (m, k) = parse_keys("shift+delete").unwrap();
        assert!(sensitive_keys(&m, &k).is_some());
        let (m, k) = parse_keys("ctrl+s").unwrap();
        assert!(sensitive_keys(&m, &k).is_none());
        assert!(sensitive_keys(&[], "enter").is_none());
    }
}
