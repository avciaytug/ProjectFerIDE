// Konuşma algılama (ui/js/vad.js) özgün Silero ağıyla aynı sonucu veriyor mu, kayıtlar doğru birleşiyor mu (ui/js/audio.js)?
// Ses formülle üretilir, içinde kayıt yoktur; beklenen olasılıkları özgün ağ (onnxruntime) aynı sese verdi.
//   node scripts/ses_test.mjs
import { readFileSync } from 'node:fs';
import { Vad, parseNet } from '../ui/js/vad.js';
import { encodeWav, joinClips, softEdges } from '../ui/js/audio.js';

const RATE = 48000;
const FRAME = 1024;

/** 20 çerçeve sessizlik, 70 çerçeve ünlüye benzeyen titreşim, sonra hışırtı ve tek ses. */
function sound() {
  const x = new Float32Array(150 * FRAME);
  let s = 12345;
  let phase = 0;
  for (let i = 0; i < x.length; i++) {
    s = (s * 48271) % 2147483647;
    const noise = s / 1073741824 - 1;
    const at = i / FRAME;
    let v = 0;
    if (at >= 20 && at < 90) {
      const u = (i - 20 * FRAME) / RATE;
      const f0 = 120 + 25 * Math.sin(2 * Math.PI * 0.9 * u) + 8 * Math.sin(2 * Math.PI * 5.1 * u);
      phase += f0 / RATE;
      const a = 0.5 + 0.5 * Math.sin(2 * Math.PI * 1.05 * u);
      const bump = (f, center, width) => Math.exp(-(((f - center) / width) ** 2));
      for (let k = 1; k < 28; k++) {
        const f = k * f0;
        v += (Math.sin(2 * Math.PI * k * phase) / k ** 0.7)
          * (bump(f, 300 + 450 * a, 110) + 0.6 * bump(f, 2200 - 1000 * a, 170) + 0.3 * bump(f, 2700, 240) + 0.05);
      }
      v *= 0.18 * Math.max(0, Math.sin(2 * Math.PI * 2.1 * u)) ** 0.6;
    }
    if (at >= 100 && at < 120) v += 0.08 * noise;
    if (at >= 125 && at < 145) v += 0.15 * Math.sin((2 * Math.PI * 440 * i) / RATE);
    x[i] = v + 0.0005 * noise;
  }
  return x;
}
const EXPECTED = [
  .021, .023, .012, .012, .011, .012, .012, .012, .010, .010, .009, .009, .010, .855, .964, .968, .980, .981, .985, .985,
  .973, .543, .495, .333, .057, .009, .005, .003, .713, .949, .979, .977, .981, .985, .983, .955, .192, .048, .008, .005,
  .003, .002, .002, .942, .987, .987, .990, .983, .984, .987, .960, .289, .157, .044, .009, .004, .002, .014, .889, .941,
  .060, .029, .016, .017, .012, .008, .036, .115, .084, .077, .078, .102, .122, .114, .112, .104, .141, .115, .101, .158,
  .070, .058, .034, .246, .117, .096, .086, .051, .048, .039, .031, .031, .050, .044, .037, .028, .109, .016, .012, .007,
];

let failed = 0;
const check = (ok, what) => { if (!ok) { failed++; console.log(`HATA: ${what}`); } };

const file = readFileSync(new URL('../ui/vendor/silero-vad.bin', import.meta.url));
const net = parseNet(file.buffer.slice(file.byteOffset, file.byteOffset + file.byteLength));
const x = sound();
const frames = Array.from({ length: x.length / FRAME }, (_, i) => x.slice(i * FRAME, (i + 1) * FRAME));

const vad = new Vad(net);
const run = vad.run.bind(vad);
const got = [];
vad.run = () => { const p = run(); got.push(p); return p; };
for (const f of frames) vad.push(f, RATE); // mikrofon gibi: 48 kHz, 1024 örneklik çerçeveler
const worst = Math.max(...EXPECTED.map((p, i) => Math.abs(p - got[i])));
check(got.length === EXPECTED.length && worst < 0.02, `özgün ağdan en çok ${worst.toFixed(3)} farklı`);
const again = got.slice();
got.length = 0;
vad.reset();
for (const f of frames) vad.push(f, RATE);
check(got.every((p, i) => p === again[i]), 'sıfırlanınca baştan başlamalı');

const pcm = (wav) => new Int16Array(wav.buffer, 44);
const peak = (a) => a.reduce((m, v) => Math.max(m, Math.abs(v)), 0) / 32768;
const loud = frames.slice(22, 40);
const soft = loud.map((f) => f.map((v) => v / 4));
const joined = pcm(encodeWav(joinClips([loud, soft], RATE, 300), RATE));
const n = pcm(encodeWav(loud, RATE)).length;
check(Math.abs(joined.length - (2 * n + 4800)) <= 2, `uzunluk: ${joined.length}, tek kayıt ${n}`);
check(peak(joined.slice(n + 8, n + 4790)) < 0.001, 'arada sessizlik olmalı');
check(peak(joined.slice(0, n)) > 0.6 && peak(joined.slice(n + 4800)) > 0.6, 'kısık kayıt da duyulur düzeye gelmeli');

const ones = Array.from({ length: 12 }, () => new Float32Array(FRAME).fill(1));
const soft2 = softEdges(ones, 4, 6).flatMap((f) => [f[0], f[FRAME - 1]]).map((v) => Math.round(v * 100));
check(soft2.join() === '0,25,25,50,50,75,75,100,100,100,100,100,100,83,83,67,67,50,50,33,33,17,17,0', `kenarlar yavaşça kısılmalı: ${soft2}`);
check(softEdges(ones, 0, 0).every((f, i) => f === ones[i]), 'kenar istenmezse ses değişmemeli');

console.log(failed ? `${failed} hata` : 'hepsi geçti');
process.exit(failed ? 1 : 0);
