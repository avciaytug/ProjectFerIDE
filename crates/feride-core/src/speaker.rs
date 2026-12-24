//! Canlı sohbette kullanıcının sesini ortamdaki başka seslerden ayırır (hesap: `feride-voiceprint`).
//!
//! Kullanıcı bir metin okuyarak sesini tanıtır; sesinin izi (bir vektör) yalnızca bu bilgisayarda durur (bkz. `secrets`); ses
//! kaydı saklanmaz. Karar yazıya çevirmenin yanında verilir, önünde değil: hiçbir söz burada atılmaz, yalnızca kimin olduğu
//! söylenir ve ne yapılacağına arayüz karar verir (`ui/js/views/live.js`). 2026-12-21'de konuşma tanımanın önüne konan
//! süzgeç tek bir eşikle karar verip kullanıcının sözlerinin çoğunu sessizce atmıştı.

use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use feride_voiceprint::Model;
pub use feride_voiceprint::Who;

/// Ses ayırma bu derlemede var mı? Yoksa arayüzde görünmez.
pub const AVAILABLE: bool = Model::BUILT_IN;

/// Diskteki ses izi (JSON; `secrets::protect` ile korunur).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Print {
    model: String,
    at: String,
    vectors: Vec<Vec<f32>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SpeakerStatus {
    pub enrolled: bool,
    /// Sesin tanıtıldığı an.
    pub at: Option<String>,
}

pub struct Speaker {
    file: PathBuf,
    model: OnceLock<Option<Model>>,
    /// Okunmuş iz; dıştaki `None`: dosyaya henüz bakılmadı.
    print: Mutex<Option<Option<Arc<Print>>>>,
}

impl Speaker {
    pub fn new(file: PathBuf) -> Self {
        Self { file, model: OnceLock::new(), print: Mutex::new(None) }
    }

    /// Ağırlıklar ilk kullanımda açılır (~20 MB).
    fn model(&self) -> anyhow::Result<&Model> {
        let open = || Model::open().map_err(|e| tracing::error!("ses izi modeli açılamadı: {e:#}")).ok();
        self.model.get_or_init(open).as_ref().context("Ses tanıma modeli açılamadı.")
    }

    fn print(&self) -> Option<Arc<Print>> {
        self.print.lock().unwrap().get_or_insert_with(|| self.load().map(Arc::new)).clone()
    }

    fn load(&self) -> Option<Print> {
        let raw = std::fs::read(&self.file).ok()?;
        let print: Option<Print> = crate::secrets::unprotect(&raw).and_then(|p| serde_json::from_slice(&p).ok());
        if print.is_none() {
            tracing::warn!("ses izi okunamadı (başka kullanıcı ya da bilgisayar?); yeniden tanıtılması gerekiyor");
        }
        print.filter(|p| p.model == Model::NAME && !p.vectors.is_empty())
    }

    pub fn enrolled(&self) -> bool {
        self.print().is_some()
    }

    pub fn status(&self) -> SpeakerStatus {
        let p = self.print();
        SpeakerStatus { enrolled: p.is_some(), at: p.map(|p| p.at.clone()) }
    }

    /// Okunan metnin kaydından (WAV) ses izini çıkarıp saklar. Kayıt yetersizse eski iz (varsa) kalır.
    pub fn enroll(&self, wav: &[u8]) -> anyhow::Result<()> {
        let print = Print { model: Model::NAME.into(), at: crate::util::now_iso(), vectors: self.model()?.enroll(wav)? };
        let data = crate::secrets::protect(&serde_json::to_vec(&print)?)?;
        crate::util::write_durable(&self.file, &data)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.file, std::fs::Permissions::from_mode(0o600))?;
        }
        *self.print.lock().unwrap() = Some(Some(Arc::new(print)));
        tracing::info!("ses tanıtıldı");
        Ok(())
    }

    pub fn forget(&self) -> anyhow::Result<()> {
        match std::fs::remove_file(&self.file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).context("Ses izi silinemedi."),
            _ => {}
        }
        *self.print.lock().unwrap() = Some(None);
        Ok(())
    }

    /// Kayıttaki (WAV) sözü kim söyledi? Ses tanıtılmadıysa `None`; bakılamadıysa `Unsure`. İşlemciyi 0,1 sn dolayında
    /// kullanır: ayrı iş parçacığında çağrılmalı.
    pub fn who(&self, wav: &[u8]) -> Option<Who> {
        let print = self.print()?;
        let started = std::time::Instant::now();
        match self.model().and_then(|m| m.compare(&print.vectors, wav)) {
            Ok(m) => {
                // Söylenenler günlüğe yazılmaz.
                tracing::info!("ses izi: {:?} (benzerlik {:.2}, {:.1} sn konuşma, {} ms)", m.who, m.score, m.secs, started.elapsed().as_millis());
                Some(m.who)
            }
            Err(e) => {
                tracing::warn!("ses izi karşılaştırılamadı: {e:#}");
                Some(Who::Unsure)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_print_is_private_and_can_be_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ses.bin");
        let s = Speaker::new(file.clone());
        assert!(!s.enrolled() && s.who(b"").is_none());
        // Reddedilen kayıtta dosya oluşmaz.
        assert!(s.enroll(b"RIFF").is_err() && !file.exists());
        // Başka modelin izi ve bozuk dosya kullanılmaz.
        let write = |model: &str| {
            let p = Print { model: model.into(), at: "2026-12-23T19:00:00+03:00".into(), vectors: vec![vec![0.5; 4]] };
            let data = crate::secrets::protect(&serde_json::to_vec(&p).unwrap()).unwrap();
            std::fs::write(&file, data).unwrap();
        };
        write("eski");
        assert!(!Speaker::new(file.clone()).enrolled());
        write(Model::NAME);
        #[cfg(windows)]
        assert!(!String::from_utf8_lossy(&std::fs::read(&file).unwrap()).contains(Model::NAME), "şifreli olmalı");
        let s = Speaker::new(file.clone());
        assert_eq!(s.status().at.as_deref(), Some("2026-12-23T19:00:00+03:00"));
        // Kayda bakılamadıysa karar da verilmez.
        assert_eq!(s.who(b"bozuk"), Some(Who::Unsure));
        s.forget().unwrap();
        s.forget().unwrap();
        assert!(!file.exists() && !s.enrolled());
        std::fs::write(&file, b"bozuk").unwrap();
        assert!(!Speaker::new(file).enrolled());
    }
}
