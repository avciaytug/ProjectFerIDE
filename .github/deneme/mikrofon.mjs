// Feride'nin kendi sesiyle söylenen sözlerden sahte mikrofon kaydı üretir: 48 kHz mono WAV.
import fs from 'node:fs';
const [, , inst, out] = process.argv;
const i = JSON.parse(fs.readFileSync(inst, 'utf8'));
const ws = new WebSocket(`ws://127.0.0.1:${i.port}/ws?token=${i.token}&events=none`);
await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
let n = 0; const wait = new Map();
ws.onmessage = (m) => { const d = JSON.parse(m.data); wait.get(d.id)?.(d); };
const call = (method, params = {}) => new Promise((r) => { wait.set(++n, r); ws.send(JSON.stringify({ id: n, method, params })); });
const t0 = Date.now(); const w = await call('voice.warmup'); console.log('SES motorlar', JSON.stringify(w).slice(0, 300), Math.round((Date.now() - t0) / 1000), 'sn');
const RATE = 48000; const parts = []; const quiet = (s) => parts.push(Float32Array.from({ length: s * RATE }, () => (Math.random() - 0.5) * 0.0006));
async function say(text) {
  const r = await call('voice.speak', { text }); if (r.error) throw new Error(r.error);
  const b = Buffer.from(r.result, 'base64'); let o = 12, rate = 0, ch = 1, bits = 16, data;
  while (o < b.length) { const id = b.toString('ascii', o, o + 4), len = b.readUInt32LE(o + 4); if (id === 'fmt ') { ch = b.readUInt16LE(o + 10); rate = b.readUInt32LE(o + 12); bits = b.readUInt16LE(o + 22); } if (id === 'data') data = b.subarray(o + 8, o + 8 + len); o += 8 + len + (len & 1); }
  const k = data.length / (bits / 8) / ch; const src = Float32Array.from({ length: k }, (_, x) => (bits === 16 ? data.readInt16LE(x * 2 * ch) / 32768 : data.readFloatLE(x * 4 * ch)));
  const m = Math.floor((k * RATE) / rate); parts.push(Float32Array.from({ length: m }, (_, x) => { const p = (x * rate) / RATE, a = Math.floor(p); return 0.7 * (src[a] + ((src[a + 1] ?? src[a]) - src[a]) * (p - a)); }));
  console.log(`SES "${text}" ${(k / rate).toFixed(2)} sn`);
}
quiet(20); await say('Hey Feride!'); quiet(7); await say('Bana kısaca merhaba der misin?'); quiet(75);
const total = parts.reduce((a, p) => a + p.length, 0); const buf = Buffer.alloc(44 + total * 2);
buf.write('RIFF', 0); buf.writeUInt32LE(36 + total * 2, 4); buf.write('WAVEfmt ', 8); buf.writeUInt32LE(16, 16); buf.writeUInt16LE(1, 20); buf.writeUInt16LE(1, 22); buf.writeUInt32LE(RATE, 24); buf.writeUInt32LE(RATE * 2, 28); buf.writeUInt16LE(2, 32); buf.writeUInt16LE(16, 34); buf.write('data', 36); buf.writeUInt32LE(total * 2, 40);
let o = 44; for (const p of parts) for (const v of p) { buf.writeInt16LE(Math.round(Math.max(-1, Math.min(1, v)) * 32767), o); o += 2; }
fs.writeFileSync(out, buf); console.log('SES kayıt', (total / RATE).toFixed(0), 'sn'); process.exit(0);
