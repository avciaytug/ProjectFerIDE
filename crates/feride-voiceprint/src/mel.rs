//! Ses izi ağının girdisi: log-mel tayfı (ReDimNet2'nin eğitildiği hesapla aynı).

use std::f64::consts::PI;
use std::sync::LazyLock;

/// 16 kHz: 25 ms'lik çerçeve, 10 ms adım, 512 noktalı FFT.
const WIN: usize = 400;
pub const HOP: usize = 160;
const FFT: usize = 512;
const BINS: usize = FFT / 2;
/// Kaydın iki ucuna eklenen sessizlik (örnek).
const PAD: usize = HOP / 2;
const EPS: f32 = 1e-8;

static WINDOW: LazyLock<Vec<f32>> =
    LazyLock::new(|| (0..WIN).map(|n| (0.54 - 0.46 * (2.0 * PI * n as f64 / (WIN - 1) as f64).cos()) as f32).collect());
/// e^(-2πik/FFT), k < FFT/2.
static TWIDDLES: LazyLock<Vec<(f32, f32)>> = LazyLock::new(|| {
    (0..FFT / 2).map(|k| (2.0 * PI * k as f64 / FFT as f64).sin_cos()).map(|(s, c)| (c as f32, -s as f32)).collect()
});

/// Mel süzgeci: ilk frekans sırası ve oradan başlayan ağırlıklar.
type Filter = (usize, Vec<f32>);

fn filters(mels: usize) -> Vec<Filter> {
    let mel = |hz: f64| 2595.0 * (1.0 + hz / 700.0).log10();
    let (low, high) = (mel(20.0), mel(7600.0));
    let edge = |i: usize| low + (high - low) * i as f64 / (mels + 1) as f64;
    // Frekanslar 0–8000 Hz'e 256 noktayla yayılır (ağ böyle eğitildi).
    let bins: Vec<f64> = (0..BINS).map(|i| mel(8000.0 * i as f64 / (BINS - 1) as f64)).collect();
    (0..mels)
        .map(|m| {
            let (a, b, c) = (edge(m), edge(m + 1), edge(m + 2));
            let w: Vec<f32> = bins.iter().map(|x| ((x - a) / (b - a)).min((c - x) / (c - b)).max(0.0) as f32).collect();
            let first = (1..BINS).find(|i| w[*i] > 0.0).unwrap_or(1);
            let last = (1..BINS).rfind(|i| w[*i] > 0.0).unwrap_or(1);
            (first, w[first..=last].to_vec())
        })
        .collect()
}

/// Yerinde FFT (2 tabanlı, zamanda seyreltme).
fn fft(re: &mut [f32; FFT], im: &mut [f32; FFT]) {
    let bits = FFT.trailing_zeros();
    for i in 0..FFT {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut half = 1;
    while half < FFT {
        let step = FFT / (2 * half);
        for start in (0..FFT).step_by(2 * half) {
            for k in 0..half {
                let (c, s) = TWIDDLES[k * step];
                let (a, b) = (start + k, start + k + half);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                (re[a], im[a]) = (re[a] + tr, im[a] + ti);
            }
        }
        half *= 2;
    }
}

pub struct Mel {
    filters: Vec<Filter>,
}

impl Mel {
    pub fn new(mels: usize) -> Self {
        Self { filters: filters(mels) }
    }

    /// Dönüş: `[mel × zaman]` ve zaman uzunluğu.
    pub fn log_mel(&self, audio: &[f32]) -> (Vec<f32>, usize) {
        let n = audio.len();
        if n + 2 * PAD < WIN {
            return (vec![], 0);
        }
        let mean = audio.iter().map(|x| *x as f64).sum::<f64>() / n as f64;
        let var = audio.iter().map(|x| (*x as f64 - mean).powi(2)).sum::<f64>() / n as f64;
        let scale = 1.0 / (var.sqrt() + EPS as f64);
        let x: Vec<f32> = audio.iter().map(|v| ((*v as f64 - mean) * scale) as f32).collect();
        // Tizler öne çıkarılır; ilk örneğin öncesi ikinci örnektir (yansıma).
        let emphasized = |i: usize| x[i] - 0.97 * if i == 0 { x[1] } else { x[i - 1] };
        let frames = (n + 2 * PAD - WIN) / HOP + 1;
        let mut out = vec![0.0f32; self.filters.len() * frames];
        for t in 0..frames {
            let (mut re, mut im) = ([0.0f32; FFT], [0.0f32; FFT]);
            for (i, w) in WINDOW.iter().enumerate() {
                if let Some(s) = (t * HOP + i).checked_sub(PAD).filter(|s| *s < n) {
                    re[i] = emphasized(s) * w;
                }
            }
            fft(&mut re, &mut im);
            for (m, (first, w)) in self.filters.iter().enumerate() {
                let e: f32 = w.iter().enumerate().map(|(i, w)| w * (re[first + i].powi(2) + im[first + i].powi(2)).clamp(EPS, 1.0 / EPS)).sum();
                out[m * frames + t] = (e.clamp(EPS, 1.0 / EPS) + EPS).ln();
            }
        }
        for row in out.chunks_exact_mut(frames) {
            let mean = row.iter().sum::<f32>() / frames as f32;
            row.iter_mut().for_each(|v| *v -= mean);
        }
        (out, frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_matches_the_definition() {
        let (mut re, mut im) = ([0.0f32; FFT], [0.0f32; FFT]);
        for i in 0..WIN {
            re[i] = ((i * i) as f32 * 0.01).sin();
        }
        let x = re;
        fft(&mut re, &mut im);
        for k in [0, 1, 7, 100, 255] {
            let (mut a, mut b) = (0.0f64, 0.0f64);
            for (n, v) in x.iter().enumerate() {
                let (s, c) = (2.0 * PI * (k * n % FFT) as f64 / FFT as f64).sin_cos();
                a += *v as f64 * c;
                b -= *v as f64 * s;
            }
            assert!((re[k] as f64 - a).abs() < 1e-3 && (im[k] as f64 - b).abs() < 1e-3, "{k}");
        }
    }

    #[test]
    fn a_tone_lands_in_its_band() {
        let mel = Mel::new(72);
        let tone: Vec<f32> = (0..16000).map(|i| (2.0 * PI * 1000.0 * i as f64 / 16000.0).sin() as f32 * if i < 8000 { 0.01 } else { 0.5 }).collect();
        let (x, t) = mel.log_mel(&tone);
        assert_eq!((x.len() / t, t), (72, 99));
        // Yüksek bölümde 1000 Hz'i içeren sıra en çok artan sıradır.
        let rise = |m: usize| x[m * t + 80] - x[m * t + 20];
        let best = (0..72).max_by(|a, b| rise(*a).total_cmp(&rise(*b))).unwrap();
        assert!((20..32).contains(&best), "{best}");
        assert!(mel.log_mel(&tone[..100]).1 == 0);
    }
}
