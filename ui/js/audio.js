// Ses yardımcıları: mikrofon (ham PCM), WAV kodlama, sıralı ses çalar.
// Kayıtlar 16 kHz mono WAV olarak gönderilir; böylece STT sunucusu ffmpeg olmadan da çözebilir.

export class Mic {
  constructor() {
    this.stream = null;
    this.ctx = null;
    this.node = null;
    this.rate = 48000;
    /** Mikrofon bağlantısı kesilince (ör. kulaklık çıkarıldı) çağrılır. */
    this.onEnded = null;
  }

  /** Mikrofonu açar; her ~20 ms'de `onFrame(Float32Array)` çağrılır. */
  async start(onFrame) {
    this.stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 },
    });
    this.stream.getAudioTracks().forEach((t) => { t.onended = () => { if (this.stream) this.onEnded?.(); }; });
    this.ctx = new AudioContext();
    this.rate = this.ctx.sampleRate;
    const src = this.ctx.createMediaStreamSource(this.stream);
    const sink = this.ctx.createGain();
    sink.gain.value = 0; // grafiğin işlenmesi için hedefe bağlı ama sessiz
    sink.connect(this.ctx.destination);
    try {
      await this.ctx.audioWorklet.addModule('js/pcm-worklet.js');
      this.node = new AudioWorkletNode(this.ctx, 'feride-pcm-tap');
      this.node.port.onmessage = (e) => onFrame(e.data);
    } catch {
      // Eski WebView: ScriptProcessor yedeği.
      this.node = this.ctx.createScriptProcessor(1024, 1, 1);
      this.node.onaudioprocess = (e) => onFrame(new Float32Array(e.inputBuffer.getChannelData(0)));
    }
    // 80 Hz yüksek geçiren süzgeç: bazı dahili mikrofonların (ör. AMD SoundWire) eklediği DC kaymasını
    // ve uğultuyu siler. Aksi halde ses düzeyi hiç düşmez, konuşmanın bittiği algılanamaz ve Whisper bozulur.
    const hp = this.ctx.createBiquadFilter();
    hp.type = 'highpass';
    hp.frequency.value = 80;
    hp.Q.value = 0.707;
    src.connect(hp);
    hp.connect(this.node);
    this.node.connect(sink);
    if (this.ctx.state === 'suspended') await this.ctx.resume();
  }

  setMuted(m) {
    this.stream?.getAudioTracks().forEach((t) => { t.enabled = !m; });
  }

  /** Kullanılan mikrofonun adı. */
  get label() { return this.stream?.getAudioTracks()[0]?.label || ''; }

  stop() {
    this.stream?.getTracks().forEach((t) => t.stop());
    if (this.node?.port) this.node.port.onmessage = null; // kuyrukta kalan ses parçaları işlenmesin
    try { this.node?.disconnect(); } catch { /* */ }
    this.ctx?.close().catch(() => {});
    this.stream = null;
    this.ctx = null;
    this.node = null;
  }
}

/** Parçanın ses düzeyi (dBFS, sessizlik ≈ -100). */
export function levelDb(frame) {
  let sum = 0;
  for (let i = 0; i < frame.length; i++) sum += frame[i] * frame[i];
  const rms = Math.sqrt(sum / Math.max(1, frame.length));
  return rms > 0 ? 20 * Math.log10(rms) : -100;
}

/**
 * Ses çerçevesinin insan sesine benzerliği (0..1): 70–400 Hz aralığındaki en güçlü özilinti. Konuşmanın ünlüleri gibi
 * perdeli seslerde yüksek (çoğunlukla 0,6–0,95), uğultu, hışırtı ve tıkırtı gibi gürültüde düşüktür (~0,2).
 * `prev`: önceki çağrının döndürdüğü `st` (iki çerçeve birlikte incelenir; kalın sesler için gerekir).
 */
export function voicing(frame, rate, prev) {
  const step = Math.max(1, Math.round(rate / 8000));
  const fs = rate / step;
  const n = Math.floor(frame.length / step);
  const cur = new Float32Array(n);
  let last = prev ? prev.last : 0;
  for (let i = 0; i < n; i++) {
    let s = 0;
    for (let j = 0; j < step; j++) s += frame[i * step + j];
    s /= step;
    cur[i] = s - last; // fark: alçak frekanslı uğultu atılır
    last = s;
  }
  let x = cur;
  if (prev) {
    x = new Float32Array(prev.buf.length + n);
    x.set(prev.buf);
    x.set(cur, prev.buf.length);
  }
  const N = x.length;
  const minLag = Math.floor(fs / 400);
  const maxLag = Math.min(Math.ceil(fs / 70), N - 40);
  const P = new Float64Array(N + 1);
  for (let i = 0; i < N; i++) P[i + 1] = P[i] + x[i] * x[i];
  let best = 0;
  for (let k = minLag; k <= maxLag; k++) {
    let c = 0;
    for (let i = 0; i + k < N; i++) c += x[i] * x[i + k];
    const d = Math.sqrt((P[N - k] - P[0]) * (P[N] - P[k]));
    if (d > 1e-12 && c / d > best) best = c / d;
  }
  return { v: best, st: { buf: cur, last } };
}

/** Parçaları tek kayıtta toplar; kalan DC'yi çıkarır, tepe düzeyini ~-3 dBFS'e getirir (en fazla 30 kat: gürültü aşırı büyümesin). */
function leveled(chunks) {
  let total = 0;
  for (const c of chunks) total += c.length;
  const src = new Float32Array(total);
  let off = 0;
  for (const c of chunks) { src.set(c, off); off += c.length; }
  let mean = 0;
  for (let i = 0; i < src.length; i++) mean += src[i];
  mean /= Math.max(1, src.length);
  let peak = 0;
  for (let i = 0; i < src.length; i++) { src[i] -= mean; const a = Math.abs(src[i]); if (a > peak) peak = a; }
  const gain = peak > 1e-4 ? Math.min(30, 0.7 / peak) : 1;
  if (gain > 1.05 || gain < 0.95) for (let i = 0; i < src.length; i++) src[i] *= gain;
  return src;
}

/** Kayıtları aralarına `gapMs` sessizlik koyup birleştirir. Her biri ayrı ayrı düzeylenir: kısık söylenen, yükseğin yanında kaybolmaz. */
export function joinClips(clips, rate, gapMs) {
  const gap = new Float32Array(Math.round((rate * gapMs) / 1000));
  return clips.flatMap((c, i) => (i ? [gap, leveled(c)] : [leveled(c)]));
}

/** İlk `lead` parçada sesi yavaşça açar, son `tail` parçada yavaşça kısar. */
export function softEdges(frames, lead, tail) {
  const gain = (i) => Math.min(1, lead ? i / lead : 1, tail ? (frames.length - i) / tail : 1);
  return frames.map((f, i) => {
    const [a, b] = [gain(i), gain(i + 1)];
    return a === 1 && b === 1 ? f : f.map((v, k) => v * (a + ((b - a) * k) / f.length));
  });
}

/** Float32 parçaları 16 kHz mono 16-bit WAV'a çevirir; kısık kayıtları duyulur düzeye getirir. */
export function encodeWav(chunks, srcRate, dstRate = 16000) {
  const src = leveled(chunks);
  // Kutu filtresiyle yeniden örnekleme (örtüşmeyi azaltır; konuşma için yeterli).
  const ratio = srcRate / dstRate;
  const outLen = Math.floor(src.length / ratio);
  const pcm = new Int16Array(outLen);
  for (let i = 0; i < outLen; i++) {
    const a = Math.floor(i * ratio);
    const b = Math.max(a + 1, Math.floor((i + 1) * ratio));
    let s = 0;
    for (let j = a; j < b && j < src.length; j++) s += src[j];
    const v = Math.max(-1, Math.min(1, s / (b - a)));
    pcm[i] = v < 0 ? v * 0x8000 : v * 0x7fff;
  }
  const buf = new ArrayBuffer(44 + pcm.length * 2);
  const dv = new DataView(buf);
  const str = (o, s) => { for (let i = 0; i < s.length; i++) dv.setUint8(o + i, s.charCodeAt(i)); };
  str(0, 'RIFF');
  dv.setUint32(4, 36 + pcm.length * 2, true);
  str(8, 'WAVE');
  str(12, 'fmt ');
  dv.setUint32(16, 16, true);
  dv.setUint16(20, 1, true); // PCM
  dv.setUint16(22, 1, true); // mono
  dv.setUint32(24, dstRate, true);
  dv.setUint32(28, dstRate * 2, true);
  dv.setUint16(32, 2, true);
  dv.setUint16(34, 16, true);
  str(36, 'data');
  dv.setUint32(40, pcm.length * 2, true);
  new Int16Array(buf, 44).set(pcm);
  return new Uint8Array(buf);
}

export function bytesToB64(u8) {
  let s = '';
  for (let i = 0; i < u8.length; i += 0x8000) s += String.fromCharCode.apply(null, u8.subarray(i, i + 0x8000));
  return btoa(s);
}

function b64ToBuffer(b64) {
  const bin = atob(b64);
  const u8 = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
  return u8.buffer;
}

/**
 * Kısa bildirim sesi: wake (yükselen iki nota, "duydum"), ok (tek nota), bye (alçalan iki nota). Süresini (ms) döndürür.
 * Ses dosyası gerekmez; anında çalar.
 */
export function chime(ctx, kind = 'wake', dest = ctx.destination) {
  const notes = { wake: [[660, 0], [990, 0.09]], ok: [[880, 0]], bye: [[784, 0], [523, 0.11]] }[kind] || [[880, 0]];
  const t0 = ctx.currentTime + 0.01;
  for (const [f, dt] of notes) {
    const o = ctx.createOscillator();
    const g = ctx.createGain();
    o.type = 'sine';
    o.frequency.value = f;
    g.gain.setValueAtTime(0.0001, t0 + dt);
    g.gain.exponentialRampToValueAtTime(0.16, t0 + dt + 0.015);
    g.gain.exponentialRampToValueAtTime(0.0001, t0 + dt + 0.17);
    o.connect(g);
    g.connect(dest);
    o.start(t0 + dt);
    o.stop(t0 + dt + 0.19);
  }
  return Math.round((notes[notes.length - 1][1] + 0.2) * 1000);
}

/** WAV parçalarını sırayla, boşluksuz çalar; düzey ölçer ve araya girildiğinde susar. */
export class Player {
  constructor() {
    this.ctx = new AudioContext();
    this.analyser = this.ctx.createAnalyser();
    this.analyser.fftSize = 512;
    this.gain = this.ctx.createGain();
    this.analyser.connect(this.gain);
    this.gain.connect(this.ctx.destination);
    this.data = new Float32Array(this.analyser.fftSize);
    this.queue = [];
    this.playing = null;
    this.gen = 0;
    this.guard = 0;
    this.onIdle = null;
    this.onStart = null;
  }

  get busy() { return !!this.playing || this.queue.length > 0; }

  /** `start` ve `end`: bu parça çalmaya başlayınca ve sonuna kadar çalınınca çağrılır (kesilirse `end` çağrılmaz). */
  async enqueue(b64, { start, end } = {}) {
    const gen = this.gen;
    // Ses aygıtı yoksa `resume` hiç dönmeyebilir: sonsuza dek beklenmez.
    if (this.ctx.state === 'suspended') await Promise.race([this.ctx.resume(), new Promise((r) => setTimeout(r, 1500))]);
    const buf = await this.ctx.decodeAudioData(b64ToBuffer(b64));
    if (gen !== this.gen) return;
    this.queue.push({ buf, start, end });
    if (!this.playing) this.next();
  }

  next() {
    clearTimeout(this.guard);
    const item = this.queue.shift();
    if (!item) { this.playing = null; this.onIdle?.(); return; }
    const s = this.ctx.createBufferSource();
    s.buffer = item.buf;
    s.connect(this.analyser);
    const done = () => {
      if (this.playing !== s) return;
      item.end?.();
      this.next();
    };
    s.onended = done;
    this.playing = s;
    s.start();
    // Ses aygıtı giderse (kulaklık çıkarıldı, uyku) `ended` hiç gelmeyebilir: "konuşuyor" durumunda takılıp kalınmasın.
    this.guard = setTimeout(done, item.buf.duration * 1000 + 2500);
    item.start?.();
    this.onStart?.();
  }

  /** Sesi kısar ya da eski düzeyine getirir (biri konuşmaya başlayınca, kim olduğu anlaşılana dek). */
  duck(on) {
    this.gain.gain.setTargetAtTime(on ? 0.18 : 1, this.ctx.currentTime, 0.04);
  }

  stop() {
    this.gen++;
    this.queue = [];
    this.duck(false);
    clearTimeout(this.guard);
    const p = this.playing;
    this.playing = null;
    try { p?.stop(); } catch { /* */ }
  }

  /** Bildirim sesi (bkz. `chime`); küre animasyonu da tepki verir. */
  chime(kind) {
    if (this.ctx.state === 'suspended') this.ctx.resume().catch(() => {});
    try { return chime(this.ctx, kind, this.analyser); } catch { return 0; }
  }

  level() {
    if (!this.playing) return -100;
    this.analyser.getFloatTimeDomainData(this.data);
    return levelDb(this.data);
  }

  close() {
    this.stop();
    this.ctx.close().catch(() => {});
  }
}
