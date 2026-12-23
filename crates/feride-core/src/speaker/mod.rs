//! Canlı sohbette kullanıcının sesini ortamdaki başka seslerden ayırır.
//!
//! Kullanıcı bir metin okuyarak sesini tanıtır; sesinin izi (birkaç vektör, bkz. [`net`]) yalnızca bu bilgisayarda, şifreli
//! durur; ses kaydı saklanmaz. Karar yazıya çevirmenin yanında verilir, önünde değil: hiçbir söz burada atılmaz, yalnızca
//! kimin olduğu söylenir ve ne yapılacağına arayüz karar verir (`ui/js/views/live.js`). 2026-12-21'de konuşma tanımanın önüne
//! konan süzgeç tek bir eşikle karar verip kullanıcının sözlerinin çoğunu sessizce atmıştı.

mod mel;
mod net;

use anyhow::{bail, Context};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use net::Net;

const RATE: usize = 16000;
/// Ağırlıklar (bkz. `scripts/ses_izi_modeli.py`) ve adları: model değişirse eski izler geçersiz olur.
static MODEL: &[u8] = include_bytes!("../../model/ses-izi.bin");
const MODEL_NAME: &str = "redimnet2-b3";
/// Ses tanıtırken gereken en az konuşma (sn; duraklar sayılmaz).
const ENROLL_SECS: f32 = 10.0;
/// Bundan kısa konuşmada (sn) karar verilmez.
const LEAST_SECS: f32 = 0.5;
/// Uzun söz bu uzunlukta (sn) en çok bu kadar parçaya bakılarak incelenir.
const PART_SECS: f32 = 3.0;
const PARTS: usize = 4;

/// Sözü söyleyen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    /// Sesini tanıtan kişi.
    Me,
    /// Karar verilemedi: kısa, gürültülü ya da arada bir benzerlik. Söz geçer, izin sayılmaz.
    Unsure,
    Other,
}

/// Diskteki ses izi (şifreli JSON).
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
    net: OnceLock<Option<Net>>,
    /// Okunmuş iz; dıştaki `None`: dosyaya henüz bakılmadı.
    print: Mutex<Option<Option<Arc<Print>>>>,
}

impl Speaker {
    pub fn new(file: PathBuf) -> Self {
        Self { file, net: OnceLock::new(), print: Mutex::new(None) }
    }

    fn net(&self) -> anyhow::Result<&Net> {
        let open = || Net::open(MODEL).map_err(|e| tracing::error!("ses izi modeli açılamadı: {e:#}")).ok();
        self.net.get_or_init(open).as_ref().context("Ses tanıma modeli açılamadı.")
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
        print.filter(|p| p.model == MODEL_NAME && !p.vectors.is_empty())
    }

    pub fn enrolled(&self) -> bool {
        self.print().is_some()
    }

    pub fn status(&self) -> SpeakerStatus {
        let p = self.print();
        SpeakerStatus { enrolled: p.is_some(), at: p.map(|p| p.at.clone()) }
    }

    /// Okunan metnin kaydından ses izini çıkarıp saklar. Kayıt yetersizse eski iz (varsa) kalır.
    pub fn enroll(&self, wav: &[u8]) -> anyhow::Result<()> {
        let x = speech(&samples(wav)?);
        let secs = x.len() as f32 / RATE as f32;
        if secs < ENROLL_SECS {
            bail!("Yeterince konuşma duyamadım. Metni baştan sona, her zamanki sesinle okur musun?");
        }
        let net = self.net()?;
        let parts = embed_all(net, &split(&x, PART_SECS, usize::MAX));
        let Some(vectors) = typical(&parts) else {
            bail!("Kayıtta başka sesler de var gibi. Sessiz bir yerde, tek başına yeniden dener misin?");
        };
        let print = Print { model: MODEL_NAME.into(), at: crate::util::now_iso(), vectors };
        let data = crate::secrets::protect(&serde_json::to_vec(&print)?)?;
        crate::util::write_durable(&self.file, &data)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.file, std::fs::Permissions::from_mode(0o600))?;
        }
        *self.print.lock().unwrap() = Some(Some(Arc::new(print)));
        tracing::info!("ses tanıtıldı ({secs:.0} sn konuşma, {} parça)", parts.len());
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

    /// Sözü kim söyledi? Ses tanıtılmadıysa `None`. İşlemcide 0,1 sn dolayında sürer; ayrı iş parçacığında çağrılmalı.
    pub fn who(&self, wav: &[u8]) -> Option<Who> {
        let print = self.print()?;
        let started = std::time::Instant::now();
        let (who, score, secs) = self.judge(&print, wav).unwrap_or_else(|e| {
            tracing::warn!("ses izi karşılaştırılamadı: {e:#}");
            (Who::Unsure, 0.0, 0.0)
        });
        // Söylenenler günlüğe yazılmaz.
        tracing::info!("ses izi: {who:?} (benzerlik {score:.2}, {secs:.1} sn konuşma, {} ms)", started.elapsed().as_millis());
        Some(who)
    }

    fn judge(&self, print: &Print, wav: &[u8]) -> anyhow::Result<(Who, f32, f32)> {
        let x = speech(&samples(wav)?);
        let secs = x.len() as f32 / RATE as f32;
        if secs < LEAST_SECS {
            return Ok((Who::Unsure, 0.0, secs));
        }
        let parts = embed_all(self.net()?, &split(&x, PART_SECS, PARTS));
        // Televizyon açıkken konuşan kullanıcının sözünde ikisinin de sesi vardır: en benzeyen parça sayılır.
        let score = parts.iter().map(|p| similarity(print, p)).fold(f32::NAN, f32::max);
        Ok((decide(score, secs.min(PART_SECS)), score, secs))
    }
}

/// Eşikler: bunun altındaki benzerlik başkasıdır, üstündeki kullanıcıdır; arası belirsizdir. Kısa konuşmanın izi daha
/// oynak olduğundan sınırlar süreye (sn) bağlıdır.
fn limits(secs: f32) -> (f32, f32) {
    let t = ((secs - 0.5) / 2.5).clamp(0.0, 1.0);
    (0.15 + 0.13 * t, 0.42 + 0.03 * t)
}

fn decide(score: f32, secs: f32) -> Who {
    let (other, me) = limits(secs);
    if score >= me {
        Who::Me
    } else if score < other {
        Who::Other
    } else {
        Who::Unsure
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn mean<'a>(v: impl IntoIterator<Item = &'a Vec<f32>>) -> Vec<f32> {
    let mut m: Vec<f32> = vec![];
    for x in v {
        m.resize(x.len(), 0.0);
        m.iter_mut().zip(x).for_each(|(m, x)| *m += x);
    }
    let n = dot(&m, &m).sqrt().max(1e-9);
    m.iter_mut().for_each(|x| *x /= n);
    m
}

fn similarity(print: &Print, v: &[f32]) -> f32 {
    print.vectors.iter().map(|p| dot(p, v)).fold(f32::NAN, f32::max)
}

/// Tanıtma kaydının parçalarından saklanacak iz: birbirine benzeyen parçaların ortalaması. Parçaların dörtte birinden çoğu
/// ortalamaya benzemiyorsa kayıtta tek kişi yoktur.
fn typical(parts: &[Vec<f32>]) -> Option<Vec<Vec<f32>>> {
    let center = mean(parts);
    let kept: Vec<&Vec<f32>> = parts.iter().filter(|p| dot(p, &center) >= 0.5).collect();
    (parts.len() >= 3 && kept.len() * 4 >= parts.len() * 3).then(|| vec![mean(kept)])
}

/// Konuşma en çok `most` parçaya bölünür; parçalar `secs` uzunluğundadır, kısa sözde tek parçadır.
fn split(x: &[f32], secs: f32, most: usize) -> Vec<&[f32]> {
    let len = (secs * RATE as f32) as usize;
    if x.len() <= len * 4 / 3 {
        return vec![x];
    }
    // Parçalar en az yarı yarıya örtüşür ya da kaydın başından sonuna eşit aralıklarla yayılır.
    let n = ((x.len() - len).div_ceil(len / 2) + 1).min(most);
    (0..n).map(|i| (x.len() - len) * i / (n - 1).max(1)).map(|at| &x[at..at + len]).collect()
}

/// Parçaların izleri; iki iş parçacığında çıkarılır.
fn embed_all(net: &Net, parts: &[&[f32]]) -> Vec<Vec<f32>> {
    let half = parts.len().div_ceil(2);
    let run = |p: &[&[f32]]| p.iter().filter_map(|x| net.embed(x)).collect::<Vec<_>>();
    std::thread::scope(|s| {
        let rest = (parts.len() > half).then(|| s.spawn(move || run(&parts[half..])));
        let mut out = run(&parts[..half]);
        out.extend(rest.and_then(|r| r.join().ok()).unwrap_or_default());
        out
    })
}

/// 16 kHz, tek kanallı, 16 bitlik WAV'ın örnekleri (arayüz kayıtları böyle gönderir: `audio.js`, `encodeWav`).
fn samples(wav: &[u8]) -> anyhow::Result<Vec<f32>> {
    let num = |b: &[u8]| b.iter().rev().fold(0usize, |n, b| n << 8 | *b as usize);
    let mut rest = wav.strip_prefix(b"RIFF").and_then(|w| w.get(8..)).filter(|_| wav[8..].starts_with(b"WAVE")).context("WAV değil")?;
    let mut fits = false;
    while let Some((head, body)) = rest.split_first_chunk::<8>() {
        let len = num(&head[4..]).min(body.len());
        match &head[..4] {
            b"fmt " if len >= 16 => fits = num(&body[..2]) == 1 && num(&body[2..4]) == 1 && num(&body[4..8]) == RATE && num(&body[14..16]) == 16,
            b"data" if fits => {
                return Ok(body[..len].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect())
            }
            _ => {}
        }
        rest = body.get(len + len % 2..).unwrap_or_default();
    }
    bail!("beklenen ses biçimi: 16 kHz, tek kanal, 16 bit")
}

/// Kaydın konuşma geçen bölümleri art arda: baştaki ve sondaki sessizlik ile duraklar atılır.
fn speech(x: &[f32]) -> Vec<f32> {
    const FRAME: usize = RATE / 100;
    let db: Vec<f32> = x.chunks_exact(FRAME).map(|f| 10.0 * (f.iter().map(|v| v * v).sum::<f32>() / FRAME as f32 + 1e-10).log10()).collect();
    if db.is_empty() {
        return vec![];
    }
    let mut sorted = db.clone();
    sorted.sort_by(f32::total_cmp);
    let at = |q: usize| sorted[(sorted.len() - 1) * q / 100];
    let (floor, top) = (at(10), at(95));
    // Gürültünün belirgin üstünde ve en yüksek yerlerden çok kısık olmayan çerçeveler. Kayıt baştan sona konuşmaysa taban da
    // konuşmadır.
    let limit = if top - floor > 12.0 { (floor + 6.0).max(top - 30.0) } else { floor - 1.0 };
    let loud: Vec<bool> = db.iter().map(|d| *d > limit).collect();
    // Hecelerin sönen uçları da kalır (±80 ms).
    let keep = |i: usize| loud[i.saturating_sub(8)..(i + 9).min(loud.len())].iter().any(|l| *l);
    x.chunks_exact(FRAME).enumerate().filter(|(i, _)| keep(*i)).flat_map(|(_, f)| f).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(x: &[f32]) -> Vec<u8> {
        let mut b = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        b.extend(16000u32.to_le_bytes());
        b.extend(32000u32.to_le_bytes());
        b.extend(b"\x02\0\x10\0LIST\x03\0\0\0abc\0data");
        b.extend((x.len() as u32 * 2).to_le_bytes());
        b.extend(x.iter().flat_map(|v| ((v * 32767.0) as i16).to_le_bytes()));
        b
    }

    #[test]
    fn reads_only_the_expected_format() {
        let x = samples(&wav(&[0.0, 0.5, -0.5])).unwrap();
        assert!(x.len() == 3 && (x[1] - 0.5).abs() < 1e-3 && (x[2] + 0.5).abs() < 1e-3);
        let mut other = wav(&[0.0; 10]);
        other[24] = 0; // başka bir örnekleme hızı
        assert!(samples(&other).is_err());
        assert!(samples(b"RIFF").is_err() && samples(b"").is_err() && samples(b"OggS0000000000000").is_err());
        assert_eq!(samples(&wav(&[])).unwrap().len(), 0);
    }

    #[test]
    fn silence_is_left_out() {
        let tone = |n: usize, a: f32| (0..n).map(move |i| a * (i as f32 * 0.3).sin());
        // 1 sn sessizlik, 1 sn ses, 1 sn sessizlik, 1 sn ses.
        let x: Vec<f32> = tone(16000, 0.001).chain(tone(16000, 0.3)).chain(tone(16000, 0.001)).chain(tone(16000, 0.3)).collect();
        let s = speech(&x).len();
        assert!((32000..37000).contains(&s), "{s}");
        // Baştan sona konuşma: hiçbir yeri atılmaz.
        assert_eq!(speech(&x[16000..32000]).len(), 16000);
        assert!(speech(&[]).is_empty());
    }

    #[test]
    fn long_speech_is_sampled_evenly() {
        let x: Vec<f32> = (0..RATE * 20).map(|i| i as f32).collect();
        let p = split(&x, 3.0, 4);
        assert!(p.len() == 4 && p.iter().all(|p| p.len() == RATE * 3));
        assert_eq!((p[0][0], p[3][RATE * 3 - 1]), (0.0, (RATE * 20 - 1) as f32));
        assert_eq!(split(&x[..RATE * 4], 3.0, 4).len(), 1);
        assert_eq!(split(&x[..RATE * 9], 3.0, usize::MAX).len(), 5);
    }

    #[test]
    fn one_voice_makes_one_print() {
        let unit = |i: usize| (0..8).map(|k| if k == i { 1.0 } else { 0.0 }).collect::<Vec<f32>>();
        let near = |k: f32| mean([&unit(0), &unit(1).iter().map(|v| v * k).collect()]);
        // Aynı ses, araya giren tek bir başka parça: o parça izi bozmaz.
        let one = typical(&[near(0.1), near(0.3), near(-0.2), near(0.2), unit(5)]).unwrap();
        assert!(one[0][5].abs() < 1e-6 && one[0][0] > 0.95, "{one:?}");
        // İki ayrı ses.
        assert!(typical(&[unit(0), unit(3), unit(0), unit(3), unit(5)]).is_none());
        assert!(typical(&[]).is_none());
    }

    #[test]
    fn short_or_vague_speech_is_never_someone_else() {
        assert_eq!(decide(0.9, 3.0), Who::Me);
        assert_eq!(decide(0.0, 3.0), Who::Other);
        assert_eq!(decide(f32::NAN, 3.0), Who::Unsure);
        let (a, b) = (limits(0.6), limits(3.0));
        assert!(a.0 < b.0 && a.0 < a.1 && b.0 < b.1, "kısa sözde başkası demek daha zor olmalı");
        assert_eq!(serde_json::to_string(&Who::Unsure).unwrap(), "\"unsure\"");
    }

    #[test]
    fn a_print_is_private_and_can_be_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ses.bin");
        let s = Speaker::new(file.clone());
        assert!(!s.enrolled() && s.who(&wav(&[0.1; 32000])).is_none());
        // Kısa kayıt reddedilir, dosya oluşmaz.
        let e = s.enroll(&wav(&(0..48000).map(|i| (i as f32 * 0.2).sin() * 0.3).collect::<Vec<_>>())).unwrap_err();
        assert!(e.to_string().contains("Yeterince konuşma"), "{e}");
        assert!(!file.exists());
        // Başka modelin izi ve bozuk dosya kullanılmaz.
        let write = |model: &str| {
            let p = Print { model: model.into(), at: "2026-12-23T19:00:00+03:00".into(), vectors: vec![vec![0.5; 4]] };
            std::fs::write(&file, crate::secrets::protect(&serde_json::to_vec(&p).unwrap()).unwrap()).unwrap();
        };
        write("eski");
        assert!(!Speaker::new(file.clone()).enrolled());
        write(MODEL_NAME);
        let s = Speaker::new(file.clone());
        assert_eq!(s.status().at.as_deref(), Some("2026-12-23T19:00:00+03:00"));
        // Sessizlikte karar verilmez.
        assert_eq!(s.who(&wav(&[0.0; 16000])), Some(Who::Unsure));
        s.forget().unwrap();
        s.forget().unwrap();
        assert!(!file.exists() && !s.enrolled());
        std::fs::write(&file, b"bozuk").unwrap();
        assert!(!Speaker::new(file).enrolled());
    }
}
