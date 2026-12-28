//! Bilgisayar açılınca (kullanıcı oturum açınca) FerIDE'yi başlatma. Yönetici izni gerekmez.
//!
//! * Windows: `HKCU\…\CurrentVersion\Run` değeri (bkz. `winint::autostart_*`).
//! * Linux: `~/.config/autostart/feride.desktop`.
//! * macOS: `~/Library/LaunchAgents/io.github.avciaytug.feride.plist`.
//!
//! Ayar `config.toml`'da tutulmaz, doğrudan sistemden okunur: kullanıcı kaydı Görev Yöneticisi'nden ya da masaüstü
//! ayarlarından da kapatabilir ve Ayarlar her zaman gerçek durumu gösterir.

use std::path::{Path, PathBuf};

use crate::paths::Paths;

/// Açılışta başlatılan FerIDE'nin seçeneği: pencere açılmaz, yalnızca sistem tepsisindeki simge görünür.
pub const BACKGROUND_FLAG: &str = "--background";

/// Açılışta başlatılacak program. Uygulama içi güncellemeden sonra çalışan dosyanın adı değişmiş olabilir
/// (`feride.old`); kayda her zaman asıl ad yazılır.
fn program() -> anyhow::Result<PathBuf> {
    if let Some(p) = crate::install::current_exe_dir().map(|d| d.join(crate::install::exe_name())).filter(|p| p.is_file()) {
        return Ok(p);
    }
    Ok(std::env::current_exe()?)
}

/// Bilgisayar açılınca bu FerIDE başlıyor mu?
pub fn is_enabled() -> bool {
    program().is_ok_and(|exe| enabled_for(&exe))
}

/// Açılışta başlatmayı açar ya da kapatır.
pub fn set(on: bool) -> anyhow::Result<()> {
    let exe = program()?;
    if on {
        enable(&exe)
    } else {
        disable()
    }
}

/// Kaldırma: kayıt yalnızca `exe`'yi gösteriyorsa silinir (başka klasördeki FerIDE'nin kaydına dokunulmaz).
pub fn remove_for(exe: &Path) -> anyhow::Result<()> {
    if registered_exe().is_some_and(|p| crate::install::same_path(&p, exe)) {
        disable()?;
    }
    Ok(())
}

fn last_start_file(paths: &Paths) -> PathBuf {
    paths.run().join("son-otomatik-baslangic")
}

/// FerIDE'yi işletim sistemi açılışta başlattı: zamanı saklanır (Ayarlar gösterir).
pub fn note_start(paths: &Paths) {
    let _ = crate::util::write_atomic(&last_start_file(paths), crate::util::now_iso().as_bytes());
}

/// Son otomatik başlangıcın zamanı.
pub fn last_start(paths: &Paths) -> Option<String> {
    std::fs::read_to_string(last_start_file(paths)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::winint::{self, STARTUP_APPROVED_KEY, STARTUP_RUN_KEY};

    pub fn registered_exe() -> Option<PathBuf> {
        winint::autostart_exe(STARTUP_RUN_KEY)
    }

    pub fn enabled_for(exe: &Path) -> bool {
        registered_exe().is_some_and(|p| crate::install::same_path(&p, exe)) && winint::autostart_approved(STARTUP_APPROVED_KEY)
    }

    pub fn enable(exe: &Path) -> anyhow::Result<()> {
        Ok(winint::autostart_write(STARTUP_RUN_KEY, STARTUP_APPROVED_KEY, exe, BACKGROUND_FLAG)?)
    }

    pub fn disable() -> anyhow::Result<()> {
        Ok(winint::autostart_delete(STARTUP_RUN_KEY, STARTUP_APPROVED_KEY)?)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    fn entry_file() -> PathBuf {
        let home = crate::paths::home_dir();
        if cfg!(target_os = "macos") {
            home.join("Library").join("LaunchAgents").join("io.github.avciaytug.feride.plist")
        } else {
            let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
            config.unwrap_or_else(|| home.join(".config")).join("autostart").join("feride.desktop")
        }
    }

    pub fn registered_exe() -> Option<PathBuf> {
        parse_entry(&std::fs::read_to_string(entry_file()).ok()?).map(|(exe, _)| exe)
    }

    pub fn enabled_for(exe: &Path) -> bool {
        let entry = std::fs::read_to_string(entry_file()).ok().and_then(|t| parse_entry(&t));
        entry.is_some_and(|(p, on)| on && crate::install::same_path(&p, exe))
    }

    pub fn enable(exe: &Path) -> anyhow::Result<()> {
        let file = entry_file();
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        let text = if cfg!(target_os = "macos") { launch_agent(exe) } else { desktop_entry(exe) };
        crate::util::write_atomic(&file, text.as_bytes())
    }

    pub fn disable() -> anyhow::Result<()> {
        match std::fs::remove_file(entry_file()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    pub(super) fn desktop_entry(exe: &Path) -> String {
        format!(
            "[Desktop Entry]\nType=Application\nName=FerIDE\nComment=Yerel yapay zeka geliştirme ortamı\n\
             Exec=\"{}\" {BACKGROUND_FLAG}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        )
    }

    pub(super) fn launch_agent(exe: &Path) -> String {
        let exe = exe.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>io.github.avciaytug.feride</string>\n  \
             <key>RunAtLoad</key>\n  <true/>\n  <key>ProgramArguments</key>\n  <array>\n    <string>{exe}</string>\n    \
             <string>{BACKGROUND_FLAG}</string>\n  </array>\n</dict>\n</plist>\n"
        )
    }

    /// Kaydın başlattığı program ve kaydın etkin olup olmadığı.
    pub(super) fn parse_entry(text: &str) -> Option<(PathBuf, bool)> {
        if text.contains("<plist") {
            let args = text.split("<array>").nth(1)?;
            let exe = args.split("<string>").nth(1)?.split("</string>").next()?;
            return Some((PathBuf::from(exe.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")), true));
        }
        let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(str::trim);
        let exe = value("Exec")?.strip_prefix('"')?.split('"').next()?;
        // Masaüstü ortamının "başlangıç uygulamaları" ekranı kaydı silmeden böyle kapatır.
        let off = value("Hidden") == Some("true") || value("X-GNOME-Autostart-enabled") == Some("false");
        Some((PathBuf::from(exe), !off))
    }
}

use imp::{disable, enable, enabled_for, registered_exe};

#[cfg(all(test, not(windows)))]
mod tests {
    use super::imp::{desktop_entry, launch_agent, parse_entry};
    use super::*;

    #[test]
    fn entries_roundtrip() {
        let exe = Path::new("/home/a b/R&D <x>/feride");
        for text in [desktop_entry(exe), launch_agent(exe)] {
            assert_eq!(parse_entry(&text), Some((exe.to_path_buf(), true)), "{text}");
            assert!(text.contains(BACKGROUND_FLAG));
        }
    }

    #[test]
    fn entry_disabled_by_the_desktop_is_off() {
        let exe = Path::new("/opt/feride/feride");
        let on = desktop_entry(exe);
        assert!(!parse_entry(&on.replace("enabled=true", "enabled=false")).unwrap().1);
        assert!(!parse_entry(&format!("{on}Hidden=true\n")).unwrap().1);
        assert_eq!(parse_entry("[Desktop Entry]\nName=x\n"), None);
    }
}
