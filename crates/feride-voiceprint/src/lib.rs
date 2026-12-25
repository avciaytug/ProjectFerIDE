//! Bir sözü, sesini önceden tanıtan kişinin mi başkasının mı söylediğini bulur. Bütün hesap bu süreçte yapılır: ayrı bir
//! program çalışmaz, ses hiçbir yere gönderilmez ve saklanmaz.
//!
//! Ayrı pakettir: sayısal kod geliştirme derlemesinde de en iyi hızla derlenir (bkz. kökteki Cargo.toml).

mod mel;
mod net;

use anyhow::{bail, Context};
use serde::Serialize;

use net::Net;

const RATE: usize = 16000;
/// Ağırlıklar (bkz. `scripts/ses_izi_modeli.py`; dosya yoksa build.rs).
#[cfg(not(no_model))]
static WEIGHTS: &[u8] = include_bytes!("../model/ses-izi.bin");
#[cfg(no_model)]
static WEIGHTS: &[u8] = &[];
/// Ses tanıtırken gereken en az konuşma (sn; duraklar sayılmaz).
const ENROLL_SECS: f32 = 10.0;
/// Bundan kısa konuşmada (sn) karar verilmez.
const LEAST_SECS: f32 = 0.5;
/// Tanıtma kaydının parçaları bu uzunluktadır (sn).
const ENROLL_PART: f32 = 3.0;
/// Tanıtma kaydında iki parça bu benzerlikten başlayarak aynı kişinin sayılır (ölçüldü: aynı kişinin parçalarının %99'u
/// 0,3'ün üstünde, başkalarınınkilerin %99'u 0,26'nın altında).
const SAME: f32 = 0.3;
/// Sözün tek parçasının benzerliğinden düşülen: birden çok parçanın en yükseği başkasında da rastgele yüksek çıkabilir.
const ALONE: f32 = 0.05;

/// Sözü söyleyen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    /// Sesini tanıtan kişi.
    Me,
    /// Karar verilemedi: kısa, gürültülü ya da arada bir benzerlik.
    Unsure,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Match {
    pub who: Who,
    /// Tanıtılan sese benzerliği (-1…1; başkalarında 0 dolayında).
    pub score: f32,
    /// Konuşmanın duraksız uzunluğu (sn).
    pub secs: f32,
}

pub struct Model(Net);

impl Model {
    /// Model değişirse eski izler geçersiz olur; iz bu adla saklanır.
    pub const NAME: &str = "redimnet2-b3-tr";
    /// Ağırlıklar bu derlemede var mı (bkz. build.rs)?
    pub const BUILT_IN: bool = cfg!(not(no_model));

    pub fn open() -> anyhow::Result<Self> {
        Ok(Self(Net::open(WEIGHTS)?))
    }

    /// Okunan metnin kaydından (WAV) sesin izi. Hata metni kullanıcıya gösterilir.
    pub fn enroll(&self, wav: &[u8]) -> anyhow::Result<Vec<Vec<f32>>> {
        let x = speech(&samples(wav)?);
        if seconds(&x) < ENROLL_SECS {
            bail!("Yeterince konuşma duyamadım. Metni baştan sona, her zamanki sesinle okur musun?");
        }
        let parts = self.embed(&split(&x, ENROLL_PART, usize::MAX));
        typical(&parts).context("Kayıtta başka sesler de var gibi. Sessiz bir yerde, tek başına yeniden dener misin?")
    }

    /// Kayıttaki (WAV) sözü, izi `print` olan kişi mi söyledi?
    pub fn compare(&self, print: &[Vec<f32>], wav: &[u8]) -> anyhow::Result<Match> {
        let (secs, parts) = self.vectors(wav)?;
        let score = score(print, &parts);
        Ok(Match { who: decide(score, secs), score, secs })
    }

    /// Sözün duraksız uzunluğu (sn) ve parçalarının izleri; çok kısa sözde iz çıkarılmaz.
    pub fn vectors(&self, wav: &[u8]) -> anyhow::Result<(f32, Vec<Vec<f32>>)> {
        let x = speech(&samples(wav)?);
        let secs = seconds(&x);
        Ok((secs, if secs < LEAST_SECS { vec![] } else { self.embed(&pieces(&x)) }))
    }

    /// İki iş parçacığı: her biri ~50 MB geçici bellek kullanır.
    fn embed(&self, parts: &[&[f32]]) -> Vec<Vec<f32>> {
        let run = |p: &[&[f32]]| p.iter().filter_map(|x| self.0.embed(x)).collect::<Vec<_>>();
        let (a, b) = parts.split_at(parts.len().div_ceil(2));
        std::thread::scope(|s| {
            let rest = (!b.is_empty()).then(|| s.spawn(|| run(b)));
            let mut all = run(a);
            all.extend(rest.and_then(|r| r.join().ok()).unwrap_or_default());
            all
        })
    }
}

fn seconds(x: &[f32]) -> f32 {
    x.len() as f32 / RATE as f32
}

/// Sözün izi çıkarılan parçaları (en çok dört). Kısa söz bütünüyle alınır; bir saniyelik yerlerine de ayrıca bakılır, çünkü
/// televizyon ya da başka biri de konuşuyorsa bütününde iki ses karışıktır.
fn pieces(x: &[f32]) -> Vec<&[f32]> {
    let (mut parts, short) = (split(x, 1.5, 4), split(x, 1.0, 3));
    if parts.len() == 1 && short.len() > 1 {
        parts.extend(short);
    }
    parts
}

/// Sözün benzerliği: parçaların ortalamasının ya da en benzeyen parçanın (bkz. pieces).
fn score(print: &[Vec<f32>], parts: &[Vec<f32>]) -> f32 {
    let like = |v: &Vec<f32>| print.iter().map(|p| dot(p, v)).fold(f32::NAN, f32::max);
    let best = parts.iter().map(like).fold(f32::NAN, f32::max);
    if parts.is_empty() { f32::NAN } else { like(&mean(parts)).max(best - ALONE) }
}

/// Eşikler: bunun altındaki benzerlik başkasıdır, üstündeki sesini tanıtan kişidir; arası belirsizdir. Kısa konuşmanın izi
/// daha oynak olduğundan sınırlar süreye (sn) bağlıdır. Aynı mikrofona yakından, uzaktan ve televizyon açıkken konuşan 100
/// kişide ölçüldü: kişinin kendi sözünün %0,7'si başkasının, başkalarının sözünün %82'si başkasının, %0,1'i onun sayılıyor.
fn limits(secs: f32) -> (f32, f32) {
    let t = ((secs - 0.5) / 1.5).clamp(0.0, 1.0);
    (0.14 * t, 0.32 + 0.04 * t)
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

/// Tanıtma kaydının parçalarından saklanacak iz: birbirine benzeyen parçaların ortalaması. Ölçü, öbürlerine en çok benzeyen
/// parçadır; ortalamanın kendisi olamaz, iki kişi konuştuysa ikisine de benzer. Parçaların dörtte birinden çoğu o parçaya
/// benzemiyorsa kayıtta tek kişi yoktur.
fn typical(parts: &[Vec<f32>]) -> Option<Vec<Vec<f32>>> {
    let center = mean(parts);
    let model = parts.iter().max_by(|a, b| dot(a, &center).total_cmp(&dot(b, &center)))?;
    let kept: Vec<&Vec<f32>> = parts.iter().filter(|p| dot(p, model) >= SAME).collect();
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

/// 16 kHz, tek kanallı, 16 bitlik WAV'ın örnekleri (arayüz kayıtları böyle gönderir: `ui/js/audio.js`, `encodeWav`).
fn samples(wav: &[u8]) -> anyhow::Result<Vec<f32>> {
    let num = |b: &[u8]| b.iter().rev().fold(0usize, |n, b| n << 8 | *b as usize);
    let mut rest = wav.strip_prefix(b"RIFF").and_then(|w| w.get(4..)?.strip_prefix(b"WAVE")).context("ses kaydı WAV değil")?;
    let mut fits = false;
    while let Some((head, body)) = rest.split_first_chunk::<8>() {
        let len = num(&head[4..]).min(body.len());
        match &head[..4] {
            b"fmt " if len >= 16 => fits = num(&body[..2]) == 1 && num(&body[2..4]) == 1 && num(&body[4..8]) == RATE && num(&body[14..16]) == 16,
            b"data" if fits => return Ok(body[..len].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect()),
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
        // Kısa sözün bütünü ve birer saniyelik yerleri; daha da kısasının yalnızca bütünü.
        let lengths = |secs: f32| pieces(&x[..(secs * RATE as f32) as usize]).iter().map(|p| p.len() / 160).collect::<Vec<_>>();
        assert_eq!(lengths(20.0), [150; 4]);
        assert_eq!(lengths(1.8), [180, 100, 100, 100]);
        assert_eq!(lengths(1.2), [120]);
    }

    #[test]
    fn a_voice_is_found_beside_another_one() {
        let unit = |i: usize| (0..8).map(|k| if k == i { 1.0 } else { 0.0 }).collect::<Vec<f32>>();
        let print = [unit(0)];
        // Televizyonun üç parçasının arasında kullanıcının tek parçası; ortalama 0,32 verirdi.
        assert!((score(&print, &[unit(0), unit(1), unit(1), unit(1)]) - 0.95).abs() < 1e-6);
        // Parçalar birbirini tutuyorsa ortalama daha iyi ölçer.
        let part = |i: usize| mean([&unit(0), &unit(i)]);
        assert!(score(&print, &[part(1), part(2), part(3)]) > 0.85);
        assert!(score(&print, &[]).is_nan());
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

    #[cfg(not(no_model))]
    #[test]
    fn too_little_speech_is_refused() {
        let m = Model::open().unwrap();
        let tone: Vec<f32> = (0..48000).map(|i| (i as f32 * 0.2).sin() * 0.3).collect();
        let e = m.enroll(&wav(&tone)).unwrap_err();
        assert!(e.to_string().contains("Yeterince konuşma"), "{e}");
        let print = vec![vec![1.0; 192]];
        assert_eq!(m.compare(&print, &wav(&tone[..4000])).unwrap().who, Who::Unsure);
        assert!(m.compare(&print, b"bozuk").is_err());
    }
}
