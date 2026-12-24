//! Ses izi ağı: bir konuşmadan kimin konuştuğunu anlatan 192 sayılık bir vektör çıkarır. Mimari ReDimNet2'dir (Palabra.ai ve
//! ID R&D, MIT; bkz. `ui/vendor/redimnet2.LICENSE`). Bütün hesap bu süreçte, işlemcide yapılır: ayrı bir program ya da kitaplık gerekmez.
//! Ağırlık dosyasını `scripts/ses_izi_modeli.py` özgün dosyadan üretir.
//!
//! Diziler satır satır tutulur: iki boyutlu katmanlarda `[kanal × frekans × zaman]`, bir boyutlularda `[kanal × zaman]`.

use anyhow::Context;
use serde::Deserialize;
use std::collections::HashMap;

use super::mel::Mel;

#[derive(Deserialize)]
struct Header {
    /// Kanal ve mel sayısı.
    c: usize,
    f: usize,
    /// Bir boyutlu blokların evrişim genişlikleri ve dikkat başları.
    kernels: Vec<usize>,
    heads: usize,
    stages: Vec<StageShape>,
    /// Ağırlıkların dosyadaki yeri: (ilk sayı, sayı adedi).
    tensors: HashMap<String, (usize, usize)>,
}

#[derive(Deserialize, Clone, Copy)]
struct StageShape {
    /// Frekans ve zaman adımı.
    sf: usize,
    st: usize,
    blocks: usize,
    /// Artık blokların kanal çarpanı.
    exp: usize,
}

/// Ağırlık dosyası: "FSP1", başlık uzunluğu, JSON başlık, 16 bit kayan noktalı sayılar.
struct Weights<'a> {
    head: Header,
    data: &'a [u8],
}

impl<'a> Weights<'a> {
    fn open(file: &'a [u8]) -> anyhow::Result<Self> {
        let body = file.strip_prefix(b"FSP1").context("ses izi modeli bozuk")?;
        let (len, body) = body.split_first_chunk::<4>().context("ses izi modeli eksik")?;
        let len = u32::from_le_bytes(*len) as usize;
        let head = serde_json::from_slice(body.get(..len).context("ses izi modeli eksik")?)?;
        Ok(Self { head, data: &body[len..] })
    }

    fn get(&self, name: &str) -> anyhow::Result<Vec<f32>> {
        let (at, n) = *self.head.tensors.get(name).with_context(|| format!("ses izi modelinde {name} yok"))?;
        let raw = self.data.get(at * 2..(at + n) * 2).context("ses izi modeli eksik")?;
        Ok(raw.chunks_exact(2).map(|b| from_half(u16::from_le_bytes([b[0], b[1]]))).collect())
    }

    fn sized(&self, name: &str, len: usize) -> anyhow::Result<Vec<f32>> {
        let v = self.get(name)?;
        anyhow::ensure!(v.len() == len, "ses izi modelinde {name}: {} sayı, beklenen {len}", v.len());
        Ok(v)
    }

    fn linear(&self, name: &str, inp: usize, out: usize) -> anyhow::Result<Linear> {
        Ok(Linear { w: self.sized(&format!("{name}.w"), inp * out)?, b: self.sized(&format!("{name}.b"), out)?, inp })
    }

    fn scale(&self, name: &str, c: usize) -> anyhow::Result<Scale> {
        Ok(Scale { w: self.sized(&format!("{name}.w"), c)?, b: self.sized(&format!("{name}.b"), c)? })
    }
}

fn from_half(h: u16) -> f32 {
    let (sign, exp, frac) = ((h as u32 & 0x8000) << 16, (h as u32 >> 10) & 0x1f, h as u32 & 0x3ff);
    match exp {
        0 => f32::from_bits(sign | 0x3380_0000) * frac as f32, // 2^-24'ün katı
        31 => f32::from_bits(sign | 0x7f80_0000 | frac << 13),
        _ => f32::from_bits(sign | (exp + 112) << 23 | frac << 13),
    }
}

/// `c = a·b` (a: m×k, b: k×n). Adımlar: ardışık satırlar ve sütunlar arasındaki uzaklık.
#[derive(Clone, Copy)]
struct View<'a> {
    x: &'a [f32],
    row: usize,
    col: usize,
}

impl<'a> View<'a> {
    fn rows(x: &'a [f32], width: usize) -> Self {
        Self { x, row: width, col: 1 }
    }
    fn turned(x: &'a [f32], width: usize) -> Self {
        Self { x, row: 1, col: width }
    }
    fn holds(&self, m: usize, n: usize) -> bool {
        (m - 1) * self.row + (n - 1) * self.col < self.x.len()
    }
}

fn gemm(m: usize, k: usize, n: usize, a: View, b: View, scale: f32, c: &mut [f32]) {
    assert!(m > 0 && k > 0 && n > 0 && a.holds(m, k) && b.holds(k, n) && c.len() >= m * n);
    // Güvenli: dizilerin sınırları yukarıda denetlendi.
    unsafe {
        matrixmultiply::sgemm(
            m, k, n, scale, a.x.as_ptr(), a.row as isize, a.col as isize, b.x.as_ptr(), b.row as isize, b.col as isize, 0.0,
            c.as_mut_ptr(), n as isize, 1,
        )
    }
}

/// Bütün konumlara aynı matris (1×1 evrişim).
struct Linear {
    w: Vec<f32>,
    b: Vec<f32>,
    inp: usize,
}

impl Linear {
    fn apply(&self, x: &[f32]) -> Vec<f32> {
        let n = x.len() / self.inp;
        let mut y = vec![0.0; self.b.len() * n];
        gemm(self.b.len(), self.inp, n, View::rows(&self.w, self.inp), View::rows(x, n), 1.0, &mut y);
        for (row, b) in y.chunks_exact_mut(n).zip(&self.b) {
            row.iter_mut().for_each(|v| *v += b);
        }
        y
    }
}

/// Kanal başına çarpan ve toplanan.
struct Scale {
    w: Vec<f32>,
    b: Vec<f32>,
}

impl Scale {
    fn apply(&self, x: &mut [f32]) {
        let n = x.len() / self.w.len();
        for ((row, w), b) in x.chunks_exact_mut(n).zip(&self.w).zip(&self.b) {
            row.iter_mut().for_each(|v| *v = *v * w + b);
        }
    }

    /// Her konumda kanallar üzerinden normalleştirme.
    fn layer_norm(&self, x: &mut [f32]) {
        let c = self.w.len();
        let n = x.len() / c;
        let (mut mean, mut dev) = (vec![0.0f32; n], vec![0.0f32; n]);
        for row in x.chunks_exact(n) {
            mean.iter_mut().zip(row).for_each(|(m, v)| *m += v);
        }
        mean.iter_mut().for_each(|m| *m /= c as f32);
        for row in x.chunks_exact(n) {
            dev.iter_mut().zip(&mean).zip(row).for_each(|((d, m), v)| *d += (v - m) * (v - m));
        }
        dev.iter_mut().for_each(|d| *d = 1.0 / (*d / c as f32 + 1e-6).sqrt());
        for ((row, w), b) in x.chunks_exact_mut(n).zip(&self.w).zip(&self.b) {
            row.iter_mut().zip(&mean).zip(&dev).for_each(|((v, m), d)| *v = (*v - m) * d * w + b);
        }
    }

    /// Kanal öbekleri ve bütün zaman üzerinden normalleştirme.
    fn group_norm(&self, x: &mut [f32], groups: usize) {
        let (len, n) = (x.len() / groups, x.len() / self.w.len());
        for g in x.chunks_exact_mut(len) {
            let mean = g.chunks_exact(n).map(|r| r.iter().sum::<f32>() as f64).sum::<f64>() / len as f64;
            let m = mean as f32;
            let var = g.chunks_exact(n).map(|r| r.iter().map(|v| (v - m) * (v - m)).sum::<f32>() as f64).sum::<f64>() / len as f64;
            let s = (1.0 / (var + 1e-5).sqrt()) as f32;
            g.iter_mut().for_each(|v| *v = (*v - m) * s);
        }
        self.apply(x);
    }
}

fn relu(x: &mut [f32]) {
    x.iter_mut().for_each(|v| *v = v.max(0.0));
}

/// e^x (en çok ~2 yüz binde bir hata); derleyici döngüyü vektörleştirebilsin diye dallanmasız.
#[inline(always)]
fn exp(x: f32) -> f32 {
    let x = x.clamp(-87.0, 87.0);
    let shift = 12_582_912.0f32; // 1,5·2^23: toplayınca en yakın tam sayıya yuvarlar
    let k = x * std::f32::consts::LOG2_E + shift;
    let n = k - shift;
    let r = x - n * 0.693_145_75 - n * 1.428_606_8e-6;
    let p = 1.0 + r * (1.0 + r * (0.5 + r * (0.166_666_67 + r * (0.041_666_67 + r * 0.008_333_334))));
    f32::from_bits(p.to_bits().wrapping_add(k.to_bits() << 23))
}

#[inline(always)]
fn tanh(x: f32) -> f32 {
    let e = exp(2.0 * x.clamp(-9.0, 9.0));
    (e - 1.0) / (e + 1.0)
}

/// Kesin GELU: x·Φ(x) (Abramowitz–Stegun 7.1.26, hata < 2e-7).
fn gelu(x: &mut [f32]) {
    for v in x {
        let z = v.abs() * std::f32::consts::FRAC_1_SQRT_2;
        let t = 1.0 / (1.0 + 0.327_591_1 * z);
        let tail = t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152 + t * 1.061_405_4)))) * exp(-z * z);
        // Φ(|x|) = 1 - tail/2
        let up = 1.0 - 0.5 * tail;
        *v *= if *v >= 0.0 { up } else { 1.0 - up };
    }
}

/// tanh'lı yaklaşık GELU (dikkat katmanının ileri beslemesi bununla eğitildi).
fn gelu_tanh(x: &mut [f32]) {
    x.iter_mut().for_each(|v| *v *= 0.5 * (1.0 + tanh(0.797_884_6 * (*v + 0.044_715 * *v * *v * *v))));
}

fn softmax(x: &mut [f32]) {
    let max = x.iter().copied().fold(f32::MIN, f32::max);
    x.iter_mut().for_each(|v| *v = exp(*v - max));
    let sum = 1.0 / x.iter().sum::<f32>();
    x.iter_mut().for_each(|v| *v *= sum);
}

/// `out += süzgeç ∗ x`: 3 örnek genişliğinde, kenarlarda sıfır.
fn add_conv3(out: &mut [f32], x: &[f32], w: &[f32]) {
    let t = out.len();
    let (a, b, c) = (w[0], w[1], w[2]);
    for (((o, l), m), r) in out[1..t - 1].iter_mut().zip(&x[..t - 2]).zip(&x[1..t - 1]).zip(&x[2..]) {
        *o += a * l + b * m + c * r;
    }
    out[0] += b * x[0] + c * x[1];
    out[t - 1] += a * x[t - 2] + b * x[t - 1];
}

/// Bir kanalın 3×3 evrişimi (`[frekans × zaman]`).
fn conv3x3(out: &mut [f32], x: &[f32], w: &[f32], t: usize) {
    let f = x.len() / t;
    for (r, out) in out.chunks_exact_mut(t).enumerate() {
        for (k, w) in w.chunks_exact(3).enumerate() {
            if let Some(s) = (r + k).checked_sub(1).filter(|s| *s < f) {
                add_conv3(out, &x[s * t..(s + 1) * t], w);
            }
        }
    }
}

/// Kanal başına ayrı 3×3 evrişim.
fn depthwise3x3(x: &[f32], w: &[f32], t: usize) -> Vec<f32> {
    let len = x.len() / (w.len() / 9);
    let mut y = vec![0.0; x.len()];
    for ((y, x), w) in y.chunks_exact_mut(len).zip(x.chunks_exact(len)).zip(w.chunks_exact(9)) {
        conv3x3(y, x, w, t);
    }
    y
}

/// Kanal başına ayrı, zamanda `k` örnek genişliğinde evrişim (kenarlarda sıfır).
fn depthwise(x: &[f32], w: &Scale, t: usize) -> Vec<f32> {
    let k = w.w.len() / w.b.len();
    let mut y = vec![0.0; x.len()];
    for (((y, x), w), b) in y.chunks_exact_mut(t).zip(x.chunks_exact(t)).zip(w.w.chunks_exact(k)).zip(&w.b) {
        y.fill(*b);
        for (i, w) in w.iter().enumerate() {
            // y[j] += w·x[j + i - k/2]
            let (from, to) = (i.saturating_sub(k / 2), (k / 2).saturating_sub(i));
            if from.max(to) < t {
                let n = t - from.max(to);
                y[to..to + n].iter_mut().zip(&x[from..from + n]).for_each(|(y, x)| *y += w * x);
            }
        }
    }
    y
}

/// `[kanal × frekans × zaman]` → `[(frekans·kanal) × zaman]`.
fn to_1d(x: &[f32], c: usize, f: usize, t: usize) -> Vec<f32> {
    let mut y = Vec::with_capacity(x.len());
    for r in 0..f {
        for ch in 0..c {
            let at = (ch * f + r) * t;
            y.extend_from_slice(&x[at..at + t]);
        }
    }
    y
}

/// `to_1d`'nin tersi; önceki katmanların çıktılarını ağırlıklı toplayarak.
fn mix_to_2d(maps: &[Vec<f32>], w: &[f32], c: usize, f: usize, t: usize) -> Vec<f32> {
    let mut y = vec![0.0; c * f * t];
    for (map, w) in maps.iter().zip(w.chunks_exact(c * f)) {
        for r in 0..f {
            for ch in 0..c {
                let (src, dst) = (r * c + ch, (ch * f + r) * t);
                let w = w[src];
                y[dst..dst + t].iter_mut().zip(&map[src * t..(src + 1) * t]).for_each(|(y, x)| *y += w * x);
            }
        }
    }
    y
}

/// Artık blok: iki kez kanal başına 3×3 evrişim ve kanalları karıştıran 1×1.
struct Residual {
    dw1: Vec<f32>,
    pw1: Linear,
    norm: Scale,
    dw2: Vec<f32>,
    pw2: Linear,
}

impl Residual {
    fn apply(&self, x: Vec<f32>, t: usize) -> Vec<f32> {
        let mut y = self.pw1.apply(&depthwise3x3(&x, &self.dw1, t));
        relu(&mut y);
        self.norm.apply(&mut y);
        let mut y = self.pw2.apply(&depthwise3x3(&y, &self.dw2, t));
        y.iter_mut().zip(&x).for_each(|(y, x)| *y = (*y + x).max(0.0));
        y
    }
}

/// Zaman bağlamı: daraltılmış kanallarda geniş evrişimler ve dikkat.
struct Context1d {
    reduce: Linear,
    norm: Scale,
    convs: Vec<(Scale, Linear)>,
    heads: usize,
    qkv: [Linear; 3],
    out: Linear,
    norm1: Scale,
    ff1: Linear,
    ff2: Linear,
    norm2: Scale,
    expand: Linear,
}

impl Context1d {
    fn apply(&self, x: &mut [f32], t: usize) {
        let mut h = self.reduce.apply(x);
        self.norm.layer_norm(&mut h);
        for (dw, pw) in &self.convs {
            let mut y = depthwise(&h, dw, t);
            gelu(&mut y);
            add(&mut h, &pw.apply(&y));
        }
        let y = self.attention(&h, t);
        add(&mut h, &y);
        self.norm1.layer_norm(&mut h);
        let mut y = self.ff1.apply(&h);
        gelu_tanh(&mut y);
        let y = self.ff2.apply(&y);
        add(&mut h, &y);
        self.norm2.layer_norm(&mut h);
        add(x, &self.expand.apply(&h));
    }

    fn attention(&self, h: &[f32], t: usize) -> Vec<f32> {
        let [q, k, v] = [0, 1, 2].map(|i| self.qkv[i].apply(h));
        let d = h.len() / t / self.heads;
        let mut score = vec![0.0; t * t];
        let mut y = vec![0.0; h.len()];
        for (((y, q), k), v) in y.chunks_exact_mut(d * t).zip(q.chunks_exact(d * t)).zip(k.chunks_exact(d * t)).zip(v.chunks_exact(d * t)) {
            gemm(t, d, t, View::turned(q, t), View::rows(k, t), (d as f32).sqrt().recip(), &mut score);
            score.chunks_exact_mut(t).for_each(softmax);
            gemm(d, t, t, View::rows(v, t), View::turned(&score, t), 1.0, y);
        }
        self.out.apply(&y)
    }
}

fn add(x: &mut [f32], y: &[f32]) {
    x.iter_mut().zip(y).for_each(|(x, y)| *x += y);
}

struct Stage {
    /// Önceki katmanların kanal başına ağırlıkları.
    mix: Vec<f32>,
    /// Bu bölümün başındaki kanal ve frekans sayısı, frekans adımı, girdiden bu yana toplam zaman adımı.
    c: usize,
    f: usize,
    sf: usize,
    stt: usize,
    down: Scale,
    blocks: Vec<Residual>,
    project: Option<Linear>,
    context: Context1d,
    norm: Scale,
}

impl Stage {
    fn apply(&self, maps: &[Vec<f32>], t: usize, groups: usize) -> Vec<f32> {
        let x = mix_to_2d(maps, &self.mix, self.c, self.f, t);
        let (f, short) = (self.f / self.sf, t / self.stt);
        let mut x = self.shrink(&x, t);
        for b in &self.blocks {
            x = b.apply(x, short);
        }
        if let Some(p) = &self.project {
            x = p.apply(&x);
        }
        let mut x = to_1d(&x, self.c * self.sf, f, short);
        self.context.apply(&mut x, short);
        let mut y = Vec::with_capacity(self.c * self.f * t);
        for row in x.chunks_exact(short) {
            row.iter().for_each(|v| y.extend(std::iter::repeat_n(*v, self.stt)));
        }
        self.norm.group_norm(&mut y, groups);
        y
    }

    /// Adımı genişliğine eşit, kanal başına evrişim: frekansı `sf`, zamanı `stt` kat küçültür.
    fn shrink(&self, x: &[f32], t: usize) -> Vec<f32> {
        let (f, short) = (self.f / self.sf, t / self.stt);
        let per = self.down.b.len() / self.c;
        let mut y = vec![0.0; self.down.b.len() * f * short];
        for (o, y) in y.chunks_exact_mut(f * short).enumerate() {
            y.fill(self.down.b[o]);
            let x = &x[o / per * self.f * t..];
            let w = &self.down.w[o * self.sf * self.stt..];
            for (r, y) in y.chunks_exact_mut(short).enumerate() {
                for i in 0..self.sf {
                    let x = &x[(r * self.sf + i) * t..][..t];
                    let w = &w[i * self.stt..][..self.stt];
                    y.iter_mut().zip(x.chunks_exact(self.stt)).for_each(|(y, x)| *y += x.iter().zip(w).map(|(x, w)| x * w).sum::<f32>());
                }
            }
        }
        y
    }
}

pub struct Net {
    mel: Mel,
    groups: usize,
    stem: Scale,
    stem_norm: Scale,
    stem_group: Scale,
    stages: Vec<Stage>,
    mix: Vec<f32>,
    head: Linear,
    /// Dikkatli özet: `att1` çerçeveye, `att_all` bütün kaydın ortalaması ve sapmasına uygulanır.
    att1: Linear,
    att_all: Linear,
    att2: Linear,
    out: Linear,
    /// Zaman uzunluğu bunun katı olmalı.
    stride: usize,
}

impl Net {
    pub fn open(file: &[u8]) -> anyhow::Result<Self> {
        let w = Weights::open(file)?;
        let Header { c, f, heads, .. } = w.head;
        let (cf, mut ch, mut fr, mut stt) = (c * f, c, f, 1);
        let mut stages = vec![];
        for (i, s) in w.head.stages.iter().enumerate() {
            let name = |n: &str| format!("s{i}.{n}");
            let start = (ch, fr);
            stt *= s.st;
            (ch, fr) = (ch * s.sf, fr / s.sf);
            let wide = ch * s.exp;
            let blocks = (0..s.blocks)
                .map(|b| {
                    let name = |n: &str| format!("s{i}.r{b}.{n}");
                    Ok(Residual {
                        dw1: w.sized(&name("dw1"), wide * 9)?,
                        pw1: w.linear(&name("pw1"), wide, wide)?,
                        norm: w.scale(&name("norm"), wide)?,
                        dw2: w.sized(&name("dw2"), wide * 9)?,
                        pw2: w.linear(&name("pw2"), wide, wide)?,
                    })
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let hidden = w.get(&name("ln.w"))?.len();
            let mlp = w.get(&name("ff1.b"))?.len();
            let square = |n: &str| w.linear(&name(n), hidden, hidden);
            let convs = w.head.kernels.iter().enumerate().map(|(k, size)| {
                let dw = Scale { w: w.sized(&name(&format!("c{k}.dw.w")), hidden * size)?, b: w.sized(&name(&format!("c{k}.dw.b")), hidden)? };
                Ok((dw, square(&format!("c{k}.pw"))?))
            });
            stages.push(Stage {
                mix: w.sized(&name("mix"), (i + 1) * cf)?,
                c: start.0,
                f: start.1,
                sf: s.sf,
                stt,
                down: Scale { w: w.sized(&name("down.w"), wide * s.sf * stt)?, b: w.sized(&name("down.b"), wide)? },
                blocks,
                project: if s.exp > 1 { Some(w.linear(&name("project"), wide, ch)?) } else { None },
                context: Context1d {
                    reduce: w.linear(&name("reduce"), cf, hidden)?,
                    norm: w.scale(&name("ln"), hidden)?,
                    convs: convs.collect::<anyhow::Result<Vec<_>>>()?,
                    heads,
                    qkv: [square("q")?, square("k")?, square("v")?],
                    out: square("o")?,
                    norm1: w.scale(&name("ln1"), hidden)?,
                    ff1: w.linear(&name("ff1"), hidden, mlp)?,
                    ff2: w.linear(&name("ff2"), mlp, hidden)?,
                    norm2: w.scale(&name("ln2"), hidden)?,
                    expand: w.linear(&name("expand"), hidden, cf)?,
                },
                norm: w.scale(&name("gn"), cf)?,
            });
        }
        let last = w.get("head.b")?.len() * fr;
        let dim = w.get("out.b")?.len();
        let neck = w.get("att1.b")?.len();
        Ok(Self {
            mel: Mel::new(f),
            groups: c,
            stem: Scale { w: w.sized("stem.w", c * 9)?, b: w.sized("stem.b", c)? },
            stem_norm: w.scale("stem.ln", c)?,
            stem_group: w.scale("stem.gn", cf)?,
            mix: w.sized("mix", (stages.len() + 1) * cf)?,
            stages,
            head: w.linear("head", ch, last / fr)?,
            att1: w.linear("att1", last, neck)?,
            att_all: Linear { w: w.sized("att_all.w", 2 * last * neck)?, b: vec![0.0; neck], inp: 2 * last },
            att2: w.linear("att2", neck, last)?,
            out: w.linear("out", 2 * last, dim)?,
            stride: stt,
        })
    }

    /// Konuşmanın ses izi (uzunluğu 1 olan vektör). `audio`: 16 kHz, tek kanal. Çok kısa kayıtta `None`.
    pub fn embed(&self, audio: &[f32]) -> Option<Vec<f32>> {
        let (mel, frames) = self.mel.log_mel(audio);
        let t = frames / self.stride * self.stride;
        if t < 4 * self.stride {
            return None;
        }
        let (c, f) = (self.groups, mel.len() / frames);
        let mel: Vec<f32> = mel.chunks_exact(frames).flat_map(|r| &r[..t]).copied().collect();
        let mut x = vec![0.0; c * f * t];
        for ((y, w), b) in x.chunks_exact_mut(f * t).zip(self.stem.w.chunks_exact(9)).zip(&self.stem.b) {
            y.fill(*b);
            conv3x3(y, &mel, w, t);
        }
        self.stem_norm.layer_norm(&mut x);
        let mut x = to_1d(&x, c, f, t);
        self.stem_group.group_norm(&mut x, c);
        let mut maps = vec![x];
        for s in &self.stages {
            let y = s.apply(&maps, t, c);
            maps.push(y);
        }
        let ch = self.head.inp;
        let x = self.head.apply(&mix_to_2d(&maps, &self.mix, ch, c * f / ch, t));
        drop(maps);
        let mut v = self.out.apply(&self.summary(&x, t));
        let norm = v.iter().map(|v| v * v).sum::<f32>().sqrt().recip();
        v.iter_mut().for_each(|v| *v *= norm);
        v.iter().all(|v| v.is_finite()).then_some(v)
    }

    /// Kanalların dikkatle ağırlıklandırılmış ortalaması ve sapması.
    fn summary(&self, x: &[f32], t: usize) -> Vec<f32> {
        let mut all = vec![];
        let means: Vec<f32> = x.chunks_exact(t).map(|r| r.iter().sum::<f32>() / t as f32).collect();
        all.extend(&means);
        all.extend(x.chunks_exact(t).zip(&means).map(|(r, m)| {
            (r.iter().map(|v| (v - m) * (v - m)).sum::<f32>() / (t - 1) as f32 + 1e-7).sqrt()
        }));
        let mut a = self.att1.apply(x);
        for (row, b) in a.chunks_exact_mut(t).zip(self.att_all.apply(&all)) {
            row.iter_mut().for_each(|v| *v = tanh(*v + b));
        }
        let mut a = self.att2.apply(&a);
        let (mut mean, mut dev) = (vec![], vec![]);
        for (a, x) in a.chunks_exact_mut(t).zip(x.chunks_exact(t)) {
            softmax(a);
            let m: f32 = a.iter().zip(x).map(|(a, x)| a * x).sum();
            let s: f32 = a.iter().zip(x).map(|(a, x)| a * x * x).sum();
            mean.push(m);
            dev.push((s - m * m).max(1e-7).sqrt());
        }
        mean.extend(dev);
        mean
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_functions() {
        for (h, v) in [(0x3c00u16, 1.0f32), (0xc000, -2.0), (0x3555, 0.333_251_95), (0x0001, 5.960_464_5e-8), (0x7bff, 65504.0), (0x8000, 0.0)] {
            assert_eq!(from_half(h), v);
        }
        for i in -400..400 {
            let x = i as f32 * 0.05;
            assert!((exp(x) / x.exp() - 1.0).abs() < 2e-5, "{x}: {} {}", exp(x), x.exp());
            assert!((tanh(x) - x.tanh()).abs() < 1e-5, "{x}");
        }
        assert_eq!(exp(f32::MIN), exp(-87.0));
        // GELU(1) = 0,841345; GELU(-1) = -0,158655
        let mut g = [1.0, -1.0, 0.0, 3.0];
        gelu(&mut g);
        for (a, b) in g.iter().zip([0.841_344_7, -0.158_655_25, 0.0, 2.995_950_5]) {
            assert!((a - b).abs() < 1e-5, "{a} {b}");
        }
    }

    #[test]
    fn convolutions() {
        // Zamanda evrişim, tanımıyla aynı (kenarlarda sıfır; süzgeç kayıttan uzun da olabilir).
        let x: Vec<f32> = (0..20).map(|i| (i * i % 7) as f32 - 2.0).collect();
        for k in [3usize, 7, 23] {
            let w = Scale { w: (0..2 * k).map(|i| (i % 5) as f32 - 1.5).collect(), b: vec![0.5, -1.0] };
            let y = depthwise(&x, &w, 10);
            for c in 0..2 {
                for t in 0..10i32 {
                    let mut want = w.b[c];
                    for i in 0..k as i32 {
                        let s = t + i - k as i32 / 2;
                        if (0..10).contains(&s) {
                            want += w.w[c * k + i as usize] * x[c * 10 + s as usize];
                        }
                    }
                    assert!((y[c * 10 + t as usize] - want).abs() < 1e-4, "k={k} c={c} t={t}");
                }
            }
        }
        // 3×3: tek noktalık girdi süzgecin kendisini (ters çevrilmiş) verir.
        let mut x = vec![0.0; 25];
        x[12] = 1.0;
        let w: Vec<f32> = (1..=9).map(|i| i as f32).collect();
        let y = depthwise3x3(&x, &w, 5);
        assert_eq!([y[6], y[7], y[8], y[11], y[12], y[13], y[16], y[17], y[18]], [9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0]);
        assert_eq!(y.iter().sum::<f32>(), 45.0);
    }

    /// Özgün programın aynı ağırlıklarla aynı yapay ses için verdiği iz (`scripts/ses_izi_modeli.py` yazar).
    #[cfg(not(no_model))]
    #[test]
    fn matches_the_reference_implementation() {
        let net = Net::open(include_bytes!("../model/ses-izi.bin")).unwrap();
        let want: Vec<f32> = serde_json::from_str(include_str!("../model/ses-izi.json")).unwrap();
        // Betikteki yapay ses: iki sesli ve biraz gürültü.
        let mut seed = 1u32;
        let audio: Vec<f32> = (0..20000)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let t = i as f32 / 16000.0;
                0.3 * (2.0 * std::f32::consts::PI * 180.0 * t).sin() * (1.0 + (9.0 * t).sin())
                    + 0.1 * (2.0 * std::f32::consts::PI * 1330.0 * t).sin()
                    + 0.02 * ((seed >> 16) as f32 / 32768.0 - 1.0)
            })
            .collect();
        let got = net.embed(&audio).unwrap();
        let far = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(got.len() == want.len() && far < 2e-3, "en büyük fark {far}\n{got:?}\n{want:?}");
        assert!(net.embed(&audio[..1500]).is_none());
        assert!(Net::open(b"FSP1\x02\0\0\0{}").is_err());
    }
}
