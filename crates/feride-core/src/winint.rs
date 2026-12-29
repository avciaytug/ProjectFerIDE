//! Windows ile bütünleşme: Başlat menüsü ve masaüstü kısayolları, kullanıcı PATH'i, "Yüklü uygulamalar" kaydı,
//! yönetici olarak çalıştırma ve tek seferlik sistem ayarları.
//!
//! Hepsi doğrudan Windows API'siyle yapılır. Eskiden bu işler gizli pencerede `powershell -ExecutionPolicy Bypass
//! -EncodedCommand …` betikleriyle, yönetici adımı da gizli pencerede yönetici PowerShell'iyle yapılıyordu. Kötü
//! amaçlı yazılımların da kullandığı bu kalıplar yüzünden Microsoft Defender'ın makine öğrenmesi modeli FerIDE'yi
//! "Trojan:Win32/Bearfoos.B!ml" sanıp karantinaya aldı (2026-11-16). Artık FerIDE PowerShell çalıştırmaz.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    REG_DWORD, REG_EXPAND_SZ, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_BINARY, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};

use crate::install::InstallInfo;

/// "Yüklü uygulamalar" kaydının yeri (HKCU; yönetici izni gerekmez).
pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\FerIDE";

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn wide_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn win_err(code: u32) -> std::io::Error {
    std::io::Error::from_raw_os_error(code as i32)
}

// ------------------------------------------------------------------ kayıt defteri yardımcıları

fn reg_set(root: HKEY, key: &str, name: &str, kind: u32, data: &[u8]) -> std::io::Result<()> {
    let (k, n) = (wide_str(key), wide_str(name));
    // SAFETY: anahtar/değer adları sıfırla biten UTF-16; veri arabelleği ve boyutu birlikte verilir.
    let rc = unsafe { RegSetKeyValueW(root, k.as_ptr(), n.as_ptr(), kind, data.as_ptr().cast(), data.len() as u32) };
    if rc == 0 {
        Ok(())
    } else {
        Err(win_err(rc))
    }
}

fn reg_set_text(root: HKEY, key: &str, name: &str, kind: u32, value: &str) -> std::io::Result<()> {
    let bytes: Vec<u8> = wide_str(value).iter().flat_map(|u| u.to_le_bytes()).collect();
    reg_set(root, key, name, kind, &bytes)
}

/// Metin değeri ham hâliyle (%DEĞİŞKEN%'ler genişletilmeden) ve türüyle okur; değer yoksa `Ok(None)`.
fn reg_get_text(root: HKEY, key: &str, name: &str) -> std::io::Result<Option<(String, u32)>> {
    let (k, n) = (wide_str(key), wide_str(name));
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut kind = 0u32;
    let mut size = 0u32;
    // SAFETY: önce yalnızca boyut sorulur, sonra o boyutta arabelleğe okunur.
    let rc = unsafe { RegGetValueW(root, k.as_ptr(), n.as_ptr(), flags, &mut kind, std::ptr::null_mut(), &mut size) };
    if rc == 2 {
        return Ok(None); // ERROR_FILE_NOT_FOUND
    }
    if rc != 0 {
        return Err(win_err(rc));
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: arabellek ve boyutu birlikte verilir.
    let rc = unsafe { RegGetValueW(root, k.as_ptr(), n.as_ptr(), flags, &mut kind, buf.as_mut_ptr().cast(), &mut size) };
    if rc != 0 {
        return Err(win_err(rc));
    }
    let len = (size as usize / 2).min(buf.len());
    let text = String::from_utf16_lossy(&buf[..len]).trim_end_matches('\0').to_string();
    Ok(Some((text, kind)))
}

// ------------------------------------------------------------------ "Yüklü uygulamalar" kaydı

/// Kaldırma kaydının değerlerini yazar (anahtar yoksa oluşturulur). `fresh`: yeni kurulum; kurulum tarihi de yazılır
/// (güncellemede korunur).
pub fn write_uninstall_entry(key: &str, info: &InstallInfo, exe: &Path, fresh: bool) -> std::io::Result<()> {
    let root = HKEY_CURRENT_USER;
    let exe_s = exe.to_string_lossy();
    let text = |name: &str, value: &str| reg_set_text(root, key, name, REG_SZ, value);
    let dword = |name: &str, value: u32| reg_set(root, key, name, REG_DWORD, &value.to_le_bytes());
    text("DisplayName", "FerIDE")?;
    text("DisplayVersion", &info.version)?;
    text("Publisher", "ProjectFerIDE")?;
    text("DisplayIcon", &format!("{exe_s},0"))?;
    text("InstallLocation", &info.install_dir.to_string_lossy())?;
    text("UninstallString", &format!("\"{exe_s}\" uninstall"))?;
    text("QuietUninstallString", &format!("\"{exe_s}\" uninstall --yes"))?;
    text("URLInfoAbout", "https://github.com/avciaytug/ProjectFerIDE")?;
    if fresh {
        text("InstallDate", &chrono::Local::now().format("%Y%m%d").to_string())?;
    }
    dword("NoModify", 1)?;
    dword("NoRepair", 1)?;
    dword("EstimatedSize", (std::fs::metadata(exe).map(|m| m.len() / 1024).unwrap_or(0)).min(u32::MAX as u64) as u32)?;
    Ok(())
}

/// Kaldırma kaydını siler; başka bir klasöre kurulmuş FerIDE'nin kaydıysa dokunmaz.
pub fn remove_uninstall_entry(key: &str, install_dir: &Path) -> std::io::Result<()> {
    let location = match reg_get_text(HKEY_CURRENT_USER, key, "InstallLocation") {
        Ok(v) => v.map(|v| v.0),
        Err(e) if e.raw_os_error() == Some(2) => return Ok(()), // anahtar yok
        Err(e) => return Err(e),
    };
    if location.as_deref().is_some_and(|l| !l.is_empty() && !same_dir_text(l, &install_dir.to_string_lossy())) {
        return Ok(());
    }
    let k = wide_str(key);
    // SAFETY: yalnızca FerIDE'nin kendi kaldırma anahtarı silinir.
    let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
    if rc == 0 || rc == 2 {
        Ok(())
    } else {
        Err(win_err(rc))
    }
}

fn same_dir_text(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').to_lowercase() == b.trim_end_matches('\\').to_lowercase()
}

// ------------------------------------------------------------------ oturum açılınca başlatma

/// Kullanıcı oturum açınca başlatılan programlar (HKCU; yönetici izni gerekmez).
pub const STARTUP_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Görev Yöneticisi → Başlangıç uygulamaları ekranındaki aç/kapat seçimi.
pub const STARTUP_APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const STARTUP_VALUE: &str = "FerIDE";

fn reg_delete_value(root: HKEY, key: &str, name: &str) -> std::io::Result<()> {
    let (k, n) = (wide_str(key), wide_str(name));
    // SAFETY: yalnızca adı verilen değer silinir; anahtar ve öbür değerler kalır.
    let rc = unsafe { RegDeleteKeyValueW(root, k.as_ptr(), n.as_ptr()) };
    if rc == 0 || rc == 2 {
        Ok(())
    } else {
        Err(win_err(rc))
    }
}

/// FerIDE'nin başlangıç kaydındaki program (kayıt yoksa `None`). Kayıt `"C:\…\feride.exe" --background` biçimindedir.
pub fn autostart_exe(run_key: &str) -> Option<PathBuf> {
    let (cmd, _) = reg_get_text(HKEY_CURRENT_USER, run_key, STARTUP_VALUE).ok()??;
    let exe = cmd.strip_prefix('"')?.split('"').next()?;
    Some(PathBuf::from(exe))
}

/// Kullanıcı FerIDE'yi Görev Yöneticisi'nden kapatmamış mı? Kapatılan kayıtta ilk bayt tektir (3), açıkta çift (2).
pub fn autostart_approved(approved_key: &str) -> bool {
    let (k, n) = (wide_str(approved_key), wide_str(STARTUP_VALUE));
    let mut buf = [0u8; 64];
    let mut size = buf.len() as u32;
    // SAFETY: arabellek ve boyutu birlikte verilir.
    let rc = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size)
    };
    rc != 0 || size == 0 || buf[0] % 2 == 0
}

/// Başlangıç kaydını yazar; Görev Yöneticisi'nde kapatılmışsa o seçim de kaldırılır (kullanıcı Ayarlar'dan yeniden açtı).
pub fn autostart_write(run_key: &str, approved_key: &str, exe: &Path, args: &str) -> std::io::Result<()> {
    reg_set_text(HKEY_CURRENT_USER, run_key, STARTUP_VALUE, REG_SZ, &format!("\"{}\" {args}", exe.display()))?;
    reg_delete_value(HKEY_CURRENT_USER, approved_key, STARTUP_VALUE)
}

pub fn autostart_delete(run_key: &str, approved_key: &str) -> std::io::Result<()> {
    reg_delete_value(HKEY_CURRENT_USER, run_key, STARTUP_VALUE)?;
    reg_delete_value(HKEY_CURRENT_USER, approved_key, STARTUP_VALUE)
}

/// "Bu programı yönetici olarak çalıştır" işaretinin (dosya özellikleri → Uyumluluk) durduğu anahtar.
pub const COMPAT_LAYERS_KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const RUN_AS_ADMIN: &str = "RUNASADMIN";

/// Program "yönetici olarak çalıştır" işaretli mi? Windows böyle programları oturum açılışında sessizce başlatmaz.
pub fn runs_as_admin(exe: &Path) -> bool {
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().any(|root| {
        let v = reg_get_text(root, COMPAT_LAYERS_KEY, &exe.to_string_lossy()).ok().flatten();
        v.is_some_and(|(v, _)| v.split_whitespace().any(|f| f == RUN_AS_ADMIN))
    })
}

/// Uyumluluk değerinden yönetici işareti çıkarılmış hâli; geriye ayar kalmıyorsa boş (öbür uyumluluk ayarları korunur).
fn without_admin(v: &str) -> String {
    let keep: Vec<&str> = v.split_whitespace().filter(|f| *f != RUN_AS_ADMIN).collect();
    if keep.iter().all(|f| *f == "~") {
        String::new()
    } else {
        keep.join(" ")
    }
}

/// Yönetici işaretini kaldırır. Bütün kullanıcılar için (HKLM) konmuşsa yalnızca yönetici kaldırabilir.
pub fn clear_run_as_admin(exe: &Path) -> std::io::Result<()> {
    let name = exe.to_string_lossy();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let Some((v, kind)) = reg_get_text(root, COMPAT_LAYERS_KEY, &name).ok().flatten() else { continue };
        if !v.split_whitespace().any(|f| f == RUN_AS_ADMIN) {
            continue;
        }
        match without_admin(&v).as_str() {
            "" => reg_delete_value(root, COMPAT_LAYERS_KEY, &name)?,
            rest => reg_set_text(root, COMPAT_LAYERS_KEY, &name, kind, rest)?,
        }
    }
    Ok(())
}

/// Oturum açılınca çalışan görev (Görev Zamanlayıcısı).
#[derive(Clone, Debug)]
pub struct LogonTask {
    pub exe: PathBuf,
    pub enabled: bool,
    /// Son çalıştırmanın sonucu (HRESULT ya da programın çıkış kodu).
    pub last_result: i32,
    /// Tanım bu sürümün tanımı mı?
    pub current: bool,
}

/// Bu kullanıcının güvenlik kimliği (`S-1-5-21-…`).
fn user_sid() -> std::io::Result<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let last = || std::io::Error::last_os_error();
    // SAFETY: belirteç kapatılır; TOKEN_USER 8 bayta hizalı arabelleğe okunur; Windows'un ayırdığı metin serbest bırakılır.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(last());
        }
        let mut buf = [0u64; 32];
        let mut len = 0u32;
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), std::mem::size_of_val(&buf) as u32, &mut len);
        let err = last();
        CloseHandle(token);
        if ok == 0 {
            return Err(err);
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut text = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(last());
        }
        let n = (0..).take_while(|i| *text.add(*i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        Ok(sid)
    }
}

/// Kullanıcının oturum açmasından bu yana geçen süre.
pub fn since_logon() -> Option<std::time::Duration> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::Security::Authentication::Identity::{LsaFreeReturnBuffer, LsaGetLogonSessionData};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenStatistics, TOKEN_QUERY, TOKEN_STATISTICS};
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    // SAFETY: belirteç kapatılır, Windows'un ayırdığı oturum bilgisi okunduktan sonra serbest bırakılır.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut st: TOKEN_STATISTICS = std::mem::zeroed();
        let mut len = 0u32;
        let ok = GetTokenInformation(token, TokenStatistics, (&mut st as *mut TOKEN_STATISTICS).cast(), std::mem::size_of_val(&st) as u32, &mut len);
        CloseHandle(token);
        let mut data = std::ptr::null_mut();
        if ok == 0 || LsaGetLogonSessionData(&st.AuthenticationId, &mut data) != 0 || data.is_null() {
            return None;
        }
        let logon = (*data).LogonTime;
        LsaFreeReturnBuffer(data.cast());
        let mut now: FILETIME = std::mem::zeroed();
        GetSystemTimeAsFileTime(&mut now);
        let now = (now.dwHighDateTime as i64) << 32 | now.dwLowDateTime as i64;
        // 100 nanosaniyelik birimler
        (logon > 0 && now >= logon).then(|| std::time::Duration::from_micros((now - logon) as u64 / 10))
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Görev tanımı değişince artırılır: eski tanımlı görev FerIDE açılınca yenilenir.
const LOGON_TASK_VERSION: &str = "2";

fn logon_task_xml(sid: &str, exe: &Path, args: &str) -> String {
    let (exe, args) = (xml_escape(&exe.to_string_lossy()), xml_escape(args));
    // Oturum açılır açılmaz başlar. Süre sınırı ve pil koşulu yok; ikinci örneği FerIDE kendisi engeller.
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Version>{LOGON_TASK_VERSION}</Version><Author>FerIDE</Author><Description>Oturum açılınca FerIDE'yi arka planda başlatır (FerIDE: Ayarlar, Genel, Bilgisayar açılınca başlat).</Description></RegistrationInfo>
<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{sid}</UserId></LogonTrigger></Triggers>
<Principals><Principal id="A"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd></IdleSettings><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>4</Priority></Settings>
<Actions Context="A"><Exec><Command>{exe}</Command><Arguments>{args}</Arguments></Exec></Actions>
</Task>"#
    )
}

/// Görev tanımının başlattığı program.
fn logon_task_command(xml: &str) -> Option<PathBuf> {
    let cmd = xml.split("<Command>").nth(1)?.split("</Command>").next()?;
    Some(PathBuf::from(cmd.trim().replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")))
}

fn with_task_folder<T: Send + 'static>(
    f: impl FnOnce(&windows::Win32::System::TaskScheduler::ITaskFolder) -> windows::core::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    with_com(move || {
        use windows::core::BSTR;
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        use windows::Win32::System::TaskScheduler::{ITaskService, TaskScheduler};
        use windows::Win32::System::Variant::VARIANT;
        // SAFETY: COM arayüzleri windows kütüphanesinin güvenli sarmalayıcılarıyla kullanılır.
        unsafe {
            let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let none = VARIANT::default();
            service.Connect(&none, &none, &none, &none)?;
            f(&service.GetFolder(&BSTR::from("\\"))?)
        }
    })
}

/// Oturum açılınca `exe`'yi başlatan görevi yazar (varsa değiştirir). Yönetici izni gerekmez; Gezgin'in "Run" kaydını
/// geciktirmesinden ve internetten indirilmiş dosyaları sessizce atlamasından etkilenmez.
pub fn logon_task_write(name: &str, exe: &Path, args: &str) -> anyhow::Result<()> {
    let sid = user_sid()?;
    let xml = logon_task_xml(&sid, exe, args);
    // FerIDE o sırada yönetici olarak çalışıyor olsa da görevi sonra olağan izinlerle kapatabilsin.
    let sddl = format!("D:(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{sid})");
    let name = name.to_string();
    with_task_folder(move |folder| {
        use windows::core::BSTR;
        use windows::Win32::System::TaskScheduler::{TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN};
        use windows::Win32::System::Variant::VARIANT;
        let none = VARIANT::default();
        // SAFETY: metinler çağrı boyunca yaşayan BSTR'lerdir.
        unsafe {
            folder.RegisterTask(
                &BSTR::from(name.as_str()),
                &BSTR::from(xml.as_str()),
                TASK_CREATE_OR_UPDATE.0,
                &none,
                &none,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &VARIANT::from(BSTR::from(sddl.as_str())),
            )?;
        }
        Ok(())
    })
}

/// Görev yoksa `None`.
pub fn logon_task_read(name: &str) -> Option<LogonTask> {
    let name = name.to_string();
    let r = with_task_folder(move |folder| {
        // SAFETY: yalnızca görevin özellikleri okunur.
        unsafe {
            let task = folder.GetTask(&windows::core::BSTR::from(name.as_str()))?;
            Ok((task.Xml()?.to_string(), task.Enabled()?.as_bool(), task.LastTaskResult().unwrap_or(0)))
        }
    });
    let (xml, enabled, last_result) = r.ok()?;
    let current = xml.contains(&format!("<Version>{LOGON_TASK_VERSION}</Version>"));
    Some(LogonTask { exe: logon_task_command(&xml)?, enabled, last_result, current })
}

/// Görevi siler; yoksa bir şey yapmaz.
pub fn logon_task_delete(name: &str) -> anyhow::Result<()> {
    if logon_task_read(name).is_none() {
        return Ok(());
    }
    let name = name.to_string();
    // SAFETY: yalnızca adı verilen görev silinir.
    with_task_folder(move |folder| unsafe { folder.DeleteTask(&windows::core::BSTR::from(name.as_str()), 0) })
}

/// Program simgesi değişti: Gezgin kısayolların ve görev çubuğunun simgelerini yeniden okur.
pub fn refresh_icons() {
    use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    // SAFETY: bu olay ek veri almaz.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) }
}

// ------------------------------------------------------------------ kullanıcı PATH'i

/// PATH'e `dir` eklenmiş hâli; zaten varsa `None`. Diğer girdilere (boş olanlar dahil) dokunulmaz.
pub fn path_with(value: &str, dir: &str, expand: impl Fn(&str) -> String) -> Option<String> {
    if value.split(';').any(|e| !e.is_empty() && same_dir_text(&expand(e), dir)) {
        return None;
    }
    Some(if value.is_empty() || value.ends_with(';') { format!("{value}{dir}") } else { format!("{value};{dir}") })
}

/// PATH'ten `dir` çıkarılmış hâli; hiç yoksa `None` (değer hiç yeniden yazılmaz). Diğer girdiler olduğu gibi kalır.
pub fn path_without(value: &str, dir: &str, expand: impl Fn(&str) -> String) -> Option<String> {
    let parts: Vec<&str> = value.split(';').collect();
    let keep: Vec<&str> = parts.iter().copied().filter(|e| e.is_empty() || !same_dir_text(&expand(e), dir)).collect();
    (keep.len() != parts.len()).then(|| keep.join(";"))
}

fn expand_env(s: &str) -> String {
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    let src = wide_str(s);
    let mut buf = vec![0u16; 4096];
    // SAFETY: kaynak sıfırla biter; hedef arabelleğin boyutu verilir.
    let n = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n > buf.len() {
        return s.to_string();
    }
    String::from_utf16_lossy(&buf[..n.saturating_sub(1)])
}

/// Verilen sürecin görünür üst düzey pencerelerine kapatma isteği (WM_CLOSE) gönderir; istek giden pencere sayısı.
/// Uygulama kendi kapanışını yapar (ör. tarayıcı çerezlerini diske yazar); süreç zorla sonlandırılmaz.
pub fn close_windows_of(pid: u32) -> usize {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE};
    struct Ctx {
        pid: u32,
        n: usize,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: `lp`, EnumWindows çağrısı sürerken yaşayan `Ctx`'i gösterir.
        let ctx = unsafe { &mut *(lp as *mut Ctx) };
        let mut owner = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut owner);
            if owner == ctx.pid && IsWindowVisible(hwnd) != 0 {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                ctx.n += 1;
            }
        }
        1
    }
    let mut ctx = Ctx { pid, n: 0 };
    // SAFETY: geri çağrı yalnızca bu çağrı süresince `ctx`'i kullanır.
    unsafe {
        EnumWindows(Some(each), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.n
}

/// Ortam değişkenleri değişti: açık uygulamalara (Gezgin, yeni terminaller) duyurulur.
fn broadcast_environment_change() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE};
    let env = wide_str("Environment");
    let mut result = 0usize;
    // SAFETY: duyuru metni çağrı süresince yaşar; yanıt vermeyen pencereler en çok 5 sn bekletir.
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, env.as_ptr() as isize, SMTO_ABORTIFHUNG, 5000, &mut result);
    }
}

const ENV_KEY: &str = "Environment";

/// Program klasörünü kullanıcı PATH'ine ekler (değer türü ve diğer girdiler korunur).
pub fn user_path_add(dir: &Path) -> std::io::Result<()> {
    let (value, kind) = reg_get_text(HKEY_CURRENT_USER, ENV_KEY, "Path")?.unwrap_or((String::new(), REG_EXPAND_SZ));
    if let Some(new) = path_with(&value, &dir.to_string_lossy(), expand_env) {
        reg_set_text(HKEY_CURRENT_USER, ENV_KEY, "Path", kind, &new)?;
        broadcast_environment_change();
    }
    Ok(())
}

/// Program klasörünü kullanıcı PATH'inden çıkarır; PATH'te yoksa hiçbir şeye dokunmaz.
pub fn user_path_remove(dir: &Path) -> std::io::Result<()> {
    let Some((value, kind)) = reg_get_text(HKEY_CURRENT_USER, ENV_KEY, "Path")? else { return Ok(()) };
    if let Some(new) = path_without(&value, &dir.to_string_lossy(), expand_env) {
        reg_set_text(HKEY_CURRENT_USER, ENV_KEY, "Path", kind, &new)?;
        broadcast_environment_change();
    }
    Ok(())
}

// ------------------------------------------------------------------ kısayollar (IShellLink)

/// Başlat menüsünün "Programlar" klasörü.
pub fn start_menu_programs() -> Option<PathBuf> {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_Programs)
}

/// Masaüstü klasörü (OneDrive'a taşınmışsa oradaki).
pub fn desktop() -> Option<PathBuf> {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_Desktop)
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: Windows'un ayırdığı metin okunduktan sonra serbest bırakılır.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// COM nesneleri ayrı bir iş parçacığında (tek iş parçacıklı daire) kullanılır; çağıranın COM durumundan bağımsızdır.
fn with_com<T: Send + 'static>(f: impl FnOnce() -> windows::core::Result<T> + Send + 'static) -> anyhow::Result<T> {
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
        // SAFETY: bu iş parçacığına ait COM başlatılır ve iş bitince kapatılır.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let r = f();
        if hr.is_ok() {
            unsafe { CoUninitialize() };
        }
        r
    })
    .join()
    .map_err(|_| anyhow::anyhow!("kısayol iş parçacığı beklenmedik biçimde sonlandı"))?
    .map_err(|e| anyhow::anyhow!("{e}"))
}

/// `.lnk` kısayolu oluşturur (ya da üzerine yazar).
pub fn create_shortcut(lnk: &Path, target: &Path, workdir: &Path, description: &str) -> anyhow::Result<()> {
    let (lnk, target, workdir, description) = (lnk.to_path_buf(), target.to_path_buf(), workdir.to_path_buf(), description.to_string());
    with_com(move || {
        use windows::core::{Interface, HSTRING};
        use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        // SAFETY: COM arayüzleri windows kütüphanesinin güvenli sarmalayıcılarıyla kullanılır; metinler HSTRING.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(target.as_os_str()))?;
            link.SetWorkingDirectory(&HSTRING::from(workdir.as_os_str()))?;
            link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
            link.SetDescription(&HSTRING::from(description.as_str()))?;
            let file: IPersistFile = link.cast()?;
            file.Save(&HSTRING::from(lnk.as_os_str()), true)?;
        }
        Ok(())
    })
}

/// Kısayolun gösterdiği program (okunamazsa `None`).
pub fn shortcut_target(lnk: &Path) -> Option<PathBuf> {
    let lnk = lnk.to_path_buf();
    with_com(move || {
        use windows::core::{Interface, HSTRING};
        use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH};
        // SAFETY: arabellek GetPath'e diliminin boyutuyla verilir.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let file: IPersistFile = link.cast()?;
            file.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ)?;
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            Ok(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
        }
    })
    .ok()
    .filter(|p| !p.as_os_str().is_empty())
}

// ------------------------------------------------------------------ yönetici izni

/// Programı yönetici olarak (UAC onayıyla) çalıştırır ve bitmesini bekler. Çıkış kodunu döner; kullanıcı onayı
/// reddederse `Ok(None)`. Bekler; zaman uyumsuz kodda `spawn_blocking` ile çağrılmalı.
pub fn run_elevated(exe: &Path, params: &str) -> std::io::Result<Option<u32>> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let verb = wide_str("runas");
    let file = wide(exe.as_os_str());
    let params_w = wide_str(params);
    // SAFETY: yapı sıfırla doldurulur, metinler çağrı boyunca yaşar; süreç tanıtıcısı beklenip kapatılır.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params_w.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut info) == 0 {
            let err = GetLastError();
            if err == 1223 {
                return Ok(None); // ERROR_CANCELLED: kullanıcı onay vermedi
            }
            return Err(win_err(err));
        }
        if info.hProcess.is_null() {
            return Ok(Some(0));
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(Some(code))
    }
}

/// Windows'ta 260 karakterden uzun yolları açar (HKLM; yönetici olarak çalışan süreçte çağrılır).
pub fn enable_long_paths() -> std::io::Result<()> {
    reg_set(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\FileSystem", "LongPathsEnabled", REG_DWORD, &1u32.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_expand(s: &str) -> String {
        s.replace("%LOCALAPPDATA%", r"C:\Users\x\AppData\Local")
    }

    #[test]
    fn path_add_and_remove_keep_other_entries() {
        let dir = r"C:\Users\x\FerIDE";
        // Kullanıcının PATH'indeki boş girdi (;;) korunur.
        let v = r"C:\a;;C:\b";
        let added = path_with(v, dir, no_expand).unwrap();
        assert_eq!(added, r"C:\a;;C:\b;C:\Users\x\FerIDE");
        assert_eq!(path_with(&added, dir, no_expand), None, "ikinci kez eklenmez");
        assert_eq!(path_with(r"C:\a;C:\USERS\X\FERIDE\;C:\b", dir, no_expand), None, "büyük/küçük harf ve \\ fark etmez");
        assert_eq!(path_with("", dir, no_expand).unwrap(), dir);
        assert_eq!(path_with(r"C:\a;", dir, no_expand).unwrap(), r"C:\a;C:\Users\x\FerIDE");
        assert_eq!(path_without(&added, dir, no_expand).unwrap(), v);
        assert_eq!(path_without(v, dir, no_expand), None, "bizim girdimiz yoksa PATH'e dokunulmaz");
        // %DEĞİŞKEN%'li yazılmış girdi de tanınır ve yalnızca o çıkarılır.
        let w = r"%LOCALAPPDATA%\Programs\FerIDE;C:\a";
        assert_eq!(path_without(w, r"C:\Users\x\AppData\Local\Programs\FerIDE", no_expand).unwrap(), r"C:\a");
    }

    #[test]
    fn shortcut_roundtrip() {
        let d = std::env::temp_dir().join(format!("feride-lnk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let target = d.join("hedef program.exe");
        std::fs::write(&target, b"MZ").unwrap();
        let lnk = d.join("FerIDE.lnk");
        create_shortcut(&lnk, &target, &d, "FerIDE - deneme").unwrap();
        assert!(lnk.is_file());
        let got = shortcut_target(&lnk).expect("hedef okunamadı");
        assert!(crate::install::same_path(&got, &target), "{got:?}");
        assert!(shortcut_target(&d.join("yok.lnk")).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn known_folders_exist() {
        assert!(start_menu_programs().is_some_and(|p| p.is_absolute()));
        assert!(desktop().is_some_and(|p| p.is_absolute()));
    }

    /// Gerçek başlangıç kaydına değil, test için açılan ayrı anahtarlara yazar ve siler.
    #[test]
    fn autostart_entry_roundtrip() {
        let base = format!(r"Software\FerIDE-test-baslangic-{}", std::process::id());
        let (run, approved) = (format!(r"{base}\Run"), format!(r"{base}\Approved"));
        let exe = Path::new(r"D:\Program Dosyaları\FerIDE\feride.exe");
        assert_eq!(autostart_exe(&run), None);
        assert!(autostart_approved(&approved), "seçim yoksa açık sayılır");
        autostart_write(&run, &approved, exe, "--background").unwrap();
        let (cmd, _) = reg_get_text(HKEY_CURRENT_USER, &run, STARTUP_VALUE).unwrap().unwrap();
        assert_eq!(cmd, r#""D:\Program Dosyaları\FerIDE\feride.exe" --background"#);
        assert_eq!(autostart_exe(&run).as_deref(), Some(exe));
        // Görev Yöneticisi'nden kapatılmış kayıt; Ayarlar'dan yeniden açılınca bu seçim kalkar.
        let set = |first: u8| reg_set(HKEY_CURRENT_USER, &approved, STARTUP_VALUE, 3, &[first, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        set(3);
        assert!(!autostart_approved(&approved));
        set(2);
        assert!(autostart_approved(&approved));
        set(3);
        autostart_write(&run, &approved, exe, "--background").unwrap();
        assert!(autostart_approved(&approved));
        // Başka programların kaydı kalır; ikinci silme hata vermez.
        reg_set_text(HKEY_CURRENT_USER, &run, "Baska", REG_SZ, "x.exe").unwrap();
        autostart_delete(&run, &approved).unwrap();
        autostart_delete(&run, &approved).unwrap();
        assert_eq!(autostart_exe(&run), None);
        assert!(reg_get_text(HKEY_CURRENT_USER, &run, "Baska").unwrap().is_some());
        let k = wide_str(&base);
        // SAFETY: yalnızca testin açtığı anahtar silinir.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
    }

    /// Ayrı adla gerçek bir görev yazar, okur ve siler (o arada oturum açılmadığından hiçbir şey çalışmaz).
    #[test]
    fn logon_task_roundtrip() {
        let name = format!("FerIDE-test-{}", std::process::id());
        let exe = Path::new(r"D:\R&D Dosyaları\FerIDE\feride.exe");
        assert!(logon_task_read(&name).is_none());
        logon_task_delete(&name).unwrap();
        logon_task_write(&name, exe, "--background").unwrap();
        let t = logon_task_read(&name).unwrap();
        assert!(t.enabled && t.current && t.exe == exe, "{t:?}");
        logon_task_write(&name, Path::new(r"C:\feride.exe"), "--background").unwrap();
        assert_eq!(logon_task_read(&name).unwrap().exe, Path::new(r"C:\feride.exe"));
        logon_task_delete(&name).unwrap();
        assert!(logon_task_read(&name).is_none());
    }

    #[test]
    fn logon_time_is_known() {
        let d = since_logon().expect("oturum zamanı okunamadı");
        assert!(d < std::time::Duration::from_secs(400 * 86400), "{d:?}");
    }

    #[test]
    fn admin_mark_is_found_and_only_it_is_removed() {
        assert_eq!(without_admin("~ RUNASADMIN"), "");
        assert_eq!(without_admin("~ RUNASADMIN HIGHDPIAWARE"), "~ HIGHDPIAWARE");
        let exe = std::env::temp_dir().join(format!("feride-test-{}", std::process::id())).join("feride.exe");
        let name = exe.to_string_lossy().to_string();
        assert!(!runs_as_admin(&exe));
        reg_set_text(HKEY_CURRENT_USER, COMPAT_LAYERS_KEY, &name, REG_SZ, "~ RUNASADMIN HIGHDPIAWARE").unwrap();
        assert!(runs_as_admin(&exe));
        clear_run_as_admin(&exe).unwrap();
        assert!(!runs_as_admin(&exe));
        assert_eq!(reg_get_text(HKEY_CURRENT_USER, COMPAT_LAYERS_KEY, &name).unwrap().unwrap().0, "~ HIGHDPIAWARE");
        reg_delete_value(HKEY_CURRENT_USER, COMPAT_LAYERS_KEY, &name).unwrap();
    }

    /// Gerçek kayda değil, test için açılan ayrı anahtarlara yazar ve siler.
    #[test]
    fn uninstall_entry_write_and_guarded_remove() {
        let key = format!(r"Software\FerIDE-test-winint-{}", std::process::id());
        let dir = std::env::temp_dir().join(format!("feride-reg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("feride.exe");
        std::fs::write(&exe, vec![0u8; 2048]).unwrap();
        let info = InstallInfo {
            version: "5.4.0-beta.99".into(),
            install_dir: dir.clone(),
            data_dir: dir.clone(),
            desktop_shortcut: false,
            menu_shortcut: false,
            add_path: false,
            installed_at: String::new(),
        };
        write_uninstall_entry(&key, &info, &exe, true).unwrap();
        assert_eq!(reg_get_text(HKEY_CURRENT_USER, &key, "DisplayVersion").unwrap().unwrap().0, "5.4.0-beta.99");
        assert!(reg_get_text(HKEY_CURRENT_USER, &key, "InstallDate").unwrap().is_some());
        // Başka klasöre kurulu FerIDE'nin kaydı silinmez.
        remove_uninstall_entry(&key, Path::new(r"C:\baska\yer")).unwrap();
        assert!(reg_get_text(HKEY_CURRENT_USER, &key, "DisplayVersion").unwrap().is_some());
        remove_uninstall_entry(&key, &dir).unwrap();
        assert!(reg_get_text(HKEY_CURRENT_USER, &key, "DisplayVersion").unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
