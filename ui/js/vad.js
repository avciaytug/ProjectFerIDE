// Konuşma algılama: her 32 ms'lik parçanın insan konuşması olma olasılığı. Uğultu, tıkırtı, müzik ve oyun sesleri yazıya
// çevrilmeden bununla elenir (bkz. views/live.js). Silero VAD v6 ağının (MIT, bkz. vendor/silero-vad.LICENSE) düz JavaScript
// hesabıdır: parça başına bir milisaniyenin altında sürer, ses hiçbir yere gönderilmez. Ağırlık dosyasını
// scripts/konusma_modeli.py üretir.

const RATE = 16000;
const CHUNK = 512;
const CONTEXT = 64; // önceki parçanın sonu
const FFT = 256;
const HOP = 128;
const BINS = FFT / 2 + 1;
const STEPS = 4; // bir parçadaki Fourier penceresi sayısı

/** Ağırlık dosyasındaki parçalar, sırayla: evrişimlerde çıkış × zaman × giriş. */
const parts = {
  w1: 128 * 3 * BINS, b1: 128, w2: 64 * 3 * 128, b2: 64, w3: 64 * 3 * 64, b3: 64, w4: 128 * 3 * 64, b4: 128,
  wi: 512 * 128, wh: 512 * 128, b: 512, wo: 128, bo: 1,
};

/** 16 bitlik kayan noktalı sayılar → Float32Array. */
function halves(buf) {
  const v = new DataView(buf);
  const out = new Float32Array(buf.byteLength / 2);
  for (let i = 0; i < out.length; i++) {
    const h = v.getUint16(i * 2, true);
    const e = (h >> 10) & 31;
    const m = h & 1023;
    out[i] = (h & 0x8000 ? -1 : 1) * (e ? 2 ** (e - 15) * (1 + m / 1024) : 2 ** -14 * (m / 1024));
  }
  return out;
}

/** Ağırlık dosyasının içeriğinden (ArrayBuffer) ağı kurar. */
export function parseNet(buf) {
  const all = halves(buf);
  const net = {};
  let at = 0;
  for (const [k, n] of Object.entries(parts)) { net[k] = all.subarray(at, at + n); at += n; }
  if (at !== all.length) throw new Error('konuşma algılama dosyası bozuk');
  return net;
}

let loading = null;
/** Ağı bir kez yükler. */
export function loadNet() {
  loading ||= fetch('vendor/silero-vad.bin').then((r) => { if (!r.ok) throw new Error(`HTTP ${r.status}`); return r.arrayBuffer(); }).then(parseNet)
    .catch((e) => { loading = null; throw e; });
  return loading;
}

const hann = Float64Array.from({ length: FFT }, (_, i) => 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / FFT));
const cos = Float64Array.from({ length: FFT / 2 }, (_, i) => Math.cos((2 * Math.PI * i) / FFT));
const sin = Float64Array.from({ length: FFT / 2 }, (_, i) => -Math.sin((2 * Math.PI * i) / FFT));
const reversed = Uint8Array.from({ length: FFT }, (_, i) => { let r = 0; for (let b = 0; b < 8; b++) if (i & (1 << b)) r |= 128 >> b; return r; });
const re = new Float64Array(FFT);
const im = new Float64Array(FFT);

/** `x`'in `from`'dan başlayan penceresinin genlik tayfı `out[to…]`'ya yazılır. */
function spectrum(x, from, out, to) {
  for (let i = 0; i < FFT; i++) { re[reversed[i]] = x[from + i] * hann[i]; im[i] = 0; }
  for (let half = 1; half < FFT; half *= 2) {
    const step = FFT / 2 / half;
    for (let s = 0; s < FFT; s += 2 * half) {
      for (let k = 0; k < half; k++) {
        const a = s + k;
        const b = a + half;
        const r = re[b] * cos[k * step] - im[b] * sin[k * step];
        const q = re[b] * sin[k * step] + im[b] * cos[k * step];
        re[b] = re[a] - r; im[b] = im[a] - q;
        re[a] += r; im[a] += q;
      }
    }
  }
  for (let k = 0; k < BINS; k++) out[to + k] = Math.sqrt(re[k] * re[k] + im[k] * im[k]);
}

function dot(w, wi, x, xi, n) {
  let a = 0;
  let b = 0;
  let c = 0;
  let d = 0;
  let i = 0;
  for (; i + 3 < n; i += 4) {
    a += w[wi + i] * x[xi + i];
    b += w[wi + i + 1] * x[xi + i + 1];
    c += w[wi + i + 2] * x[xi + i + 2];
    d += w[wi + i + 3] * x[xi + i + 3];
  }
  for (; i < n; i++) a += w[wi + i] * x[xi + i];
  return a + b + c + d;
}

/** 3 genişlikte evrişim ve ReLU: `x` [adım][giriş], `y` [adım][çıkış]; kenarlar sıfır sayılır. */
function conv(w, b, x, steps, inn, y, out, stride) {
  for (let t = 0, k = 0; t < steps; t += stride, k++) {
    const from = Math.max(0, t - 1);
    const n = (Math.min(steps, t + 2) - from) * inn;
    const skip = (from - (t - 1)) * inn;
    for (let o = 0; o < out; o++) y[k * out + o] = Math.max(0, b[o] + dot(w, o * 3 * inn + skip, x, from * inn, n));
  }
}

const sigmoid = (x) => 1 / (1 + Math.exp(-x));

/** Süren bir sesin konuşma olasılığı: `push` her mikrofon çerçevesiyle çağrılır. */
export class Vad {
  constructor(net) {
    this.net = net;
    this.x = new Float32Array(CONTEXT + CHUNK + CONTEXT);
    this.y0 = new Float32Array(STEPS * BINS);
    this.y1 = new Float32Array(STEPS * 128);
    this.y2 = new Float32Array(2 * 64);
    this.y3 = new Float32Array(64);
    this.y4 = new Float32Array(128);
    this.h = new Float32Array(128);
    this.c = new Float32Array(128);
    this.nh = new Float32Array(128);
    this.reset();
  }

  reset() {
    this.x.fill(0);
    this.h.fill(0);
    this.c.fill(0);
    this.n = this.sum = this.count = this.phase = this.p = 0;
  }

  /** Çerçeveyi ekler; son parçanın olasılığını (0..1) döndürür. Ses 16 kHz'e kutu süzgeciyle indirilir (bkz. encodeWav). */
  push(frame, rate) {
    const step = RATE / rate;
    for (let i = 0; i < frame.length; i++) {
      this.sum += frame[i];
      this.count++;
      this.phase += step;
      if (this.phase < 1 - 1e-9) continue;
      const v = this.sum / this.count;
      this.sum = this.count = 0;
      while (this.phase >= 1 - 1e-9) {
        this.phase -= 1;
        this.x[CONTEXT + this.n++] = v;
        if (this.n === CHUNK) { this.p = this.run(); this.n = 0; }
      }
    }
    return this.p;
  }

  run() {
    const { net, x, y0, y1, y2, y3, y4, h, c, nh } = this;
    const end = CONTEXT + CHUNK;
    for (let i = 0; i < CONTEXT; i++) x[end + i] = x[end - 2 - i]; // son: yansıma
    for (let t = 0; t < STEPS; t++) spectrum(x, t * HOP, y0, t * BINS);
    x.copyWithin(0, CHUNK, end);
    conv(net.w1, net.b1, y0, STEPS, BINS, y1, 128, 1);
    conv(net.w2, net.b2, y1, STEPS, 128, y2, 64, 2);
    conv(net.w3, net.b3, y2, 2, 64, y3, 64, 2);
    conv(net.w4, net.b4, y3, 1, 64, y4, 128, 1);
    const gate = (g, i) => net.b[g + i] + dot(net.wi, (g + i) * 128, y4, 0, 128) + dot(net.wh, (g + i) * 128, h, 0, 128);
    for (let i = 0; i < 128; i++) {
      c[i] = sigmoid(gate(128, i)) * c[i] + sigmoid(gate(0, i)) * Math.tanh(gate(256, i));
      nh[i] = sigmoid(gate(384, i)) * Math.tanh(c[i]);
    }
    h.set(nh);
    let s = net.bo[0];
    for (let i = 0; i < 128; i++) s += net.wo[i] * Math.max(0, h[i]);
    return sigmoid(s);
  }
}
