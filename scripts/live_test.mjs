// Canlı sohbetin akışını sanal saatle dener: mikrofon, konuşma tanıma, model ve hoparlör taklit edilir; ui/js/views/live.js
// gerçektir. Dakikalarca süren konuşmalar saniyeler içinde denenir.
//   node scripts/live_test.mjs [adında geçen sözcük] [--dok]
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { fileURLToPath, pathToFileURL } from 'node:url';
import path from 'node:path';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const only = process.argv.slice(2).find((a) => !a.startsWith('--'));
const verbose = process.argv.includes('--dok');

// ---------------------------------------------------------------- sanal saat
const FRAME = 1024 / 48; // ms
let T = 1000;
let timers = [];
let timerId = 1;
const immediate = setImmediate;
const flush = () => new Promise((r) => immediate(r));
const addTimer = (fn, ms, every) => { timers.push({ id: ++timerId, at: T + Math.max(0, ms || 0), fn, every }); return timerId; };
globalThis.setTimeout = (fn, ms) => addTimer(fn, ms, 0);
globalThis.setInterval = (fn, ms) => addTimer(fn, ms, ms);
globalThis.clearTimeout = globalThis.clearInterval = (id) => { timers = timers.filter((t) => t.id !== id); };
Object.defineProperty(globalThis, 'performance', { value: { now: () => T }, configurable: true });
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });
globalThis.requestAnimationFrame = () => 0;
globalThis.cancelAnimationFrame = () => {};

// ---------------------------------------------------------------- ekran taklidi
class El {
  constructor(tag, attrs = {}, kids = []) {
    Object.assign(this, { tag, attrs, kids: [], text: '', dataset: {}, scrollTop: 0, scrollHeight: 0, style: { setProperty() {} } });
    this.cls = new Set(String(attrs?.class || '').split(' ').filter(Boolean));
    this.classList = { add: (c) => this.cls.add(c), remove: (c) => this.cls.delete(c), toggle: (c, on) => (on ?? !this.cls.has(c) ? this.cls.add(c) : this.cls.delete(c)), contains: (c) => this.cls.has(c) };
    this.append(...kids);
  }
  append(...k) { for (const x of k.flat(9)) if (x != null && x !== false) { this.kids.push(x); if (x instanceof El) x.parent = this; } }
  prepend(...k) { this.append(...k); }
  replaceChildren(...k) { this.kids = []; this.append(...k); }
  remove() { if (this.parent) this.parent.kids = this.parent.kids.filter((x) => x !== this); }
  set textContent(t) { this.kids = [String(t)]; }
  get textContent() { return this.kids.map((k) => (k instanceof El ? k.textContent : String(k))).join(''); }
  set innerHTML(t) { this.kids = t ? [String(t)] : []; }
  get innerHTML() { return this.textContent; }
  all(f, out = []) { if (f(this)) out.push(this); for (const k of this.kids) if (k instanceof El) k.all(f, out); return out; }
  addEventListener() {}
}
const panel = new El('div');
globalThis.document = { addEventListener() {}, removeEventListener() {}, getElementById: () => panel, activeElement: null };
globalThis.window = {};

// ---------------------------------------------------------------- taklit parçalar
let sim;
const stored = { 'live.introduced': true };
class Mic {
  constructor() { this.rate = 48000; }
  async start(cb) { sim.onFrame = cb; }
  setMuted(m) { sim.muted = m; }
  stop() { sim.onFrame = null; }
  get label() { return sim.mic; }
}
class Player {
  constructor() { this.queue = []; this.playing = null; this.gen = 0; sim.player = this; }
  get busy() { return !!this.playing || this.queue.length > 0; }
  async enqueue(clip, { start, end } = {}) {
    const { gen } = this;
    await wait(5);
    if (gen !== this.gen) return;
    this.queue.push({ clip, start, end });
    if (!this.playing) this.next();
  }
  next() {
    const it = this.queue.shift();
    if (!it) { this.playing = null; this.onIdle?.(); return; }
    this.playing = it;
    it.rec = { at: T, end: 0, text: it.clip.text, clip: it.clip.keep, cut: false };
    sim.audio.push(it.rec);
    const ms = 300 + it.clip.text.length * 55;
    if (sim.echo) speak(it.clip.text, T + sim.echoLag, { who: 'feride', db: sim.echo, ms });
    it.start?.();
    this.onStart?.();
    setTimeout(() => { if (this.playing !== it) return; it.rec.end = T; it.end?.(); this.next(); }, ms);
  }
  stop() {
    this.gen++;
    this.queue = [];
    this.ducked = false;
    if (this.playing) { this.playing.rec.end = T; this.playing.rec.cut = true; }
    this.playing = null;
    sim.track = sim.track.filter((s) => s.who !== 'feride');
  }
  duck(on) { if (on !== !!this.ducked) sim.ducks.push([Math.round(T), on]); this.ducked = on; }
  chime() { return 0; }
  level() { return -20; }
  close() { this.stop(); }
}
async function rpc(method, p) {
  if (method === 'voice.status') return { installed: sim.installed, ...(sim.canSeparate && { speaker: { enrolled: sim.enrolled } }) };
  if (method === 'voice.speak') { await wait(p.keep ? 1 : sim.ttsMs); return { text: p.text, keep: !!p.keep }; }
  if (method === 'voice.transcribe') return transcribe(p);
  if (method === 'voice.who') { sim.probes++; await wait(100); return { who: speaker(p.audio, true) }; }
  if (method === 'voice.warmup') return { voices: { female: true } };
  await wait(3);
  return sim.rpc?.(method, p) ?? {};
}
async function transcribe({ audio, purpose, who, check, doubt }) {
  const job = { at: T, purpose, check, ms: Math.round(audio.length * FRAME), end: 0 };
  sim.stt.push(job);
  if ((purpose === 'early' || purpose === 'check') && sim.gpuBusy) { await wait(2); throw new Error('meşgul'); }
  const seen = new Map();
  for (const f of audio) if (f.w) seen.set(f.w, (seen.get(f.w) || 0) + 1);
  const words = [...seen].filter(([w, n]) => n >= w.frames * 0.5).map(([w]) => w);
  await wait(sim.sttMs + audio.length * FRAME * 0.02);
  job.end = T;
  let text = words.map((w) => w.text).join(' ');
  if (sim.garble && words.length && words.length < 3 && words.every((w) => w.who === 'feride')) text = 'evet'; // başı kesik yankı
  if (text) { text = text[0].toLocaleUpperCase('tr') + text.slice(1); if (!/[.!?,…]$/.test(text)) text += '.'; }
  // Kalabalığın sözü gerçekte sözsüz bir uğultudan uydurulmuştur: bu ancak dil denetimi istenirse anlaşılır.
  const alone = audio[0] instanceof Float32Array; // söz gürültüden ayrılmış (bkz. crest)
  const turkish = check && words.length && !sim.noLanguage ? Math.min(...words.map((w) => (w.who === 'kalabalık' ? 0 : alone ? w.alone : w.turkish))) : undefined;
  const ambient = /\b(the|you|have)\b/i.test(text) || turkish < (doubt === 'keep' ? 0.005 : words.length > 2 ? 0.05 : doubt === 'drop' ? 0.02 : 0.005); // bkz. voice.rs
  return {
    engine: 'gpu', turkish, ...(ambient ? { text: '', ambient: text } : { text }),
    ...(who && S.settings.voice.only_me && sim.enrolled && { who: speaker(audio, false) }),
  };
}
/** Ses ayırmanın taklidi: kısa kayıtta emin olamaz; uzun kayıtta kullanıcının sesi bir yerde yeterince duyulduysa tanır. */
function speaker(audio, probe) {
  const heard = audio.filter((f) => f.w);
  const mine = heard.filter((f) => f.w.who === 'ben').length * FRAME;
  const all = heard.length * FRAME;
  if (all < (probe ? 600 : 700) || heard.some((f) => f.w.who === 'benzer')) return 'unsure';
  if (mine >= (probe ? 0.65 * all : 1000)) return 'me';
  return mine <= 0.25 * all ? 'other' : 'unsure';
}
const Chat = {
  currentId: () => 's1',
  hasHistory: () => false,
  isRunning: () => !!sim.run,
  isSpeaking: () => false,
  prepare() {},
  newChat() { sim.log = []; },
  stopRun() { endRun('cancelled'); },
  async steerText(text, { aside = false } = {}) {
    if (!sim.run) return false;
    await wait(3);
    if (!sim.run) return false;
    sim.log.push({ role: 'steer', text, aside });
    sim.run.steer.push(text);
    return true;
  },
  answerApproval(id, a, via) {
    sim.answers.push({ id, a, via });
    const { run } = sim;
    if (run?.approval !== id) return;
    run.approval = null;
    emit({ kind: 'approval_resolved', id });
    run.resume(a);
  },
  /** agent::withdraw gibi: araç çalıştıysa mesaj geri alınmaz. */
  async withdrawLast(turn) {
    await wait(4);
    if (turn !== sim.turn || sim.log.some((m) => m.turn === turn && m.role !== 'user' && m.role !== 'assistant')) return false;
    if (sim.run) endRun('cancelled');
    sim.log = sim.log.filter((m) => m.turn !== turn);
    sim.turn--;
    return true;
  },
  async sendText(text, { amend = 0, aside = false } = {}) {
    if (sim.run && !amend) return false;
    if (amend) {
      if (!(await Chat.withdrawLast(amend))) return false;
      sim.amends++;
    } else await wait(4);
    const turn = ++sim.turn;
    sim.log.push({ role: 'user', text, turn, ...(aside && { aside }) });
    startRun(text, turn, aside);
    return turn;
  },
};
function emit(ev) { setTimeout(() => Live.onAgentEvent(ev), 1); }
async function startRun(text, turn, aside) {
  const run = sim.run = { turn, steer: [], resume: null };
  const live = () => sim.run === run;
  emit({ kind: 'start' });
  const plan = sim.model(text, aside);
  await wait(plan.think ?? sim.thinkMs);
  if (plan.tool && live()) {
    sim.log.push({ role: 'tool', text: plan.tool, turn });
    emit({ kind: 'tool_start', id: 't', name: 'x', summary: plan.tool });
    if (plan.approval && live()) {
      run.approval = plan.approval;
      emit({ kind: 'approval', id: plan.approval, reason: 'Deneme', summary: plan.tool });
      const a = await new Promise((r) => { run.resume = r; });
      if (!live()) return;
      sim.log.push({ role: 'approval', text: a, turn });
    }
    await wait(plan.toolMs ?? 1500);
    if (live()) emit({ kind: 'tool_end', id: 't', ok: true });
  }
  let say = plan.say ?? 'Tamam, bunu yapıyorum.';
  for (;;) {
    while (run.steer.length && live()) { emit({ kind: 'steer', text: run.steer.shift() }); say = 'Peki, öyle yapıyorum.'; }
    if (!live()) return;
    for (const w of say.split(/(?<= )/)) { await wait(sim.tokenMs); if (!live()) return; emit({ kind: 'content', text: w }); }
    sim.log.push({ role: 'assistant', text: say, turn });
    if (!run.steer.length) break;
  }
  endRun('completed');
}
function endRun(reason) {
  const { run } = sim;
  if (!run) return;
  sim.run = null;
  run.resume?.('stop');
  emit({ kind: 'done', reason, unsent: run.steer });
}
const S = { settings: { voice: { voice: 'female', wake_word: false, only_me: false }, model: { selected: 'm' }, provider: { kind: 'local' } }, model: { state: 'ready', model_name: 'm' }, rpc: { call: rpc } };
globalThis.__sim = {
  S,
  renderStatusbar() {}, saveSettings: async () => {},
  h: (tag, attrs, ...kids) => new El(tag, attrs || {}, kids), icon: () => null, basename: (p) => p, confirmBox: async () => { sim.asked++; return false; },
  toast: (t) => sim.toasts.push(t), store: (k, v) => (v === undefined ? stored[k] : (stored[k] = v)),
  Mic, Player, encodeWav: (frames) => frames.slice(), bytesToB64: (x) => x, levelDb: (f) => f.db, voicing: (f) => ({ v: f.v, st: null }),
  joinClips: (clips, rate, gap) => clips.flatMap((c, i) => (i ? [...Array(Math.round(gap / FRAME)).fill(quiet), ...c] : c)),
  softEdges: (frames) => frames,
  loadNet: async () => { if (sim.noVad) throw new Error('yok'); return {}; },
  /** Gerçeği gibi: olasılık sesin iki çerçeve arkasından gelir. */
  Vad: class { constructor() { this.reset(); } reset() { this.q = [0, 0]; } push(f) { this.q.push(f.speech ?? 0); return this.q.shift(); } },
  introduce: async (opt) => { sim.introduced.push(opt); await wait(30000); if (!sim.introduceOk) return null; sim.enrolled = S.settings.voice.only_me = true; return { mic: sim.mic }; },
  Chat, Think: { currentLevel: () => 'medium', LEVELS: [['minimal'], ['medium']], levelPatch: () => ({}), levelLabel: (x) => x },
};
const src = readFileSync(path.join(root, 'ui/js/views/live.js'), 'utf8')
  .replace(/^import \{([^}]*)\} from '([^']*)';/gm, (_, names, from) => (from.endsWith('/voicecmd.js')
    ? `import {${names}} from '${pathToFileURL(path.join(root, 'ui/js/voicecmd.js')).href}';` : `const {${names}} = globalThis.__sim;`))
  .replace(/^import \* as (\w+) from '[^']*';/gm, 'const $1 = globalThis.__sim.$1;');
const dir = mkdtempSync(path.join(tmpdir(), 'feride-canli-'));
writeFileSync(path.join(dir, 'package.json'), '{"type":"module"}');
writeFileSync(path.join(dir, 'enroll.js'), 'export const open = globalThis.__sim.introduce;');
writeFileSync(path.join(dir, 'live.js'), src);
const Live = await import(pathToFileURL(path.join(dir, 'live.js')).href);
process.on('exit', () => rmSync(dir, { recursive: true, force: true }));

// ---------------------------------------------------------------- senaryo araçları
function reset(opt = {}) {
  sim = {
    track: [], log: [], audio: [], stt: [], toasts: [], answers: [], run: null, turn: 0, amends: 0, onFrame: null, muted: false, gpuBusy: false,
    sttMs: 120, ttsMs: 150, thinkMs: 600, tokenMs: 25, model: () => ({}), onlyMe: false, wake: false, probes: 0, ducks: [], mic: `mikrofon ${++mics}`,
    installed: true, asked: 0, introduced: [], introduceOk: true, canSeparate: true, enrolled: !!opt.onlyMe, echo: 0, echoLag: 60, ...opt,
  };
  Object.assign(S.settings.voice, { only_me: sim.onlyMe, wake_word: sim.wake });
}
let mics = 0;
const quiet = { db: -70, v: 0, w: null, speech: 0, p: 0 };
/** Konuşmanın düzeyi hecelerle dalgalanır (yoksa gürültü tabanı konuşmanın düzeyine çıkardı). */
const voice = (s) => { const dip = Math.abs(Math.cos(((T - s.at) / 170) * Math.PI)) ** 3; return { db: s.db - 22 * dip, v: dip < 0.6 ? s.v : 0.3, w: s.w, speech: T - s.at < (s.spike ?? 1e9) ? s.speech * (dip < 0.8 || s.spike ? 1 : 0.4) : 0.2 }; };
async function advance(ms) {
  for (const end = T + ms; T < end;) {
    T += FRAME;
    for (;;) {
      const due = timers.filter((t) => t.at <= T).sort((a, b) => a.at - b.at)[0];
      if (!due) break;
      if (due.every) due.at += due.every; else timers = timers.filter((t) => t !== due);
      due.fn();
      await flush();
    }
    sim.track = sim.track.filter((s) => T < s.end);
    // Hoparlörden kaçan ses, Feride'nin sesi kısılınca (bkz. duck) düşer.
    const level = (s) => s.db - (s.who === 'feride' && sim.player.ducked ? 15 : 0);
    const seg = sim.track.filter((s) => T >= s.at).map((s) => ({ ...s, db: level(s) })).sort((a, b) => b.db - a.db)[0];
    sim.onFrame?.(sim.muted ? { ...quiet, db: -100 } : seg ? voice(seg) : { ...quiet, ...sim.noise?.(T) });
    await flush();
  }
}
/** Kullanıcı (ya da `who`) şimdi konuşmaya başlar; söz bitene kadar ilerler. */
async function say(text, opt) {
  await advance(speak(text, T, opt) - T);
  return T;
}
/** Sözü zaman çizelgesine koyar (`ms` verilirse o süreye sığdırır); bittiği anı döndürür. */
function speak(text, at, { who = 'ben', db = -28, speech = 0.995, ms = 0, turkish = 0.99, alone = turkish } = {}) {
  const words = text.split(' ').map((t) => ({ t, ms: 140 + 55 * t.replace(/\W/gu, '').length }));
  const fit = ms ? ms / words.reduce((n, w) => n + w.ms + 45, 0) : 1;
  for (const { t, ms: len } of words) {
    const w = { text: t, who, turkish, alone, frames: Math.floor((len * fit) / FRAME) };
    sim.track.push({ at, end: at + len * fit, w, db, v: 0.85, who, speech });
    at += (len + 45) * fit;
  }
  return at;
}
/** Oyun sesi gibi, titreşimli ama söz olmayan bir ses; `speech`: konuşma algılamanın verdiği en yüksek olasılık (konuşmaya benzeyen gürültüde kısa sürer). */
function bang(at, ms, { db = -34, speech = 0.25 } = {}) {
  sim.track.push({ at, end: at + ms, w: null, db, v: 0.7, speech, spike: speech >= 0.4 ? 90 : ms });
  return at + ms;
}
const TV = ['akşam haberlerine hoş geldiniz', 'bugün ülke genelinde yağmur bekleniyor', 'ankara ile istanbul arasında yeni bir tren hattı açıldı',
  'uzmanlar vatandaşları uyarıyor', 'maçın ilk yarısı golsüz bitti', 'piyasalar güne yükselişle başladı', 'köprüde trafik durma noktasına geldi'];
/** Televizyon `ms` boyunca aralıksız konuşur (cümleler arasında kısa duraklar). */
function television(ms, db) {
  let at = T;
  for (let i = 0; at < T + ms; i++) at = speak(TV[i % TV.length], at, { who: 'tv', db }) + 150 + (i * 137) % 350;
}
async function open(opt, app = Live) {
  reset(opt);
  app.close();
  app.open();
  await advance(400);
}
const low = (t) => t.toLocaleLowerCase('tr');
const users = () => sim.log.filter((m) => m.role === 'user').map((m) => m.text);
const answers = () => sim.audio.filter((a) => !a.clip);
const skips = () => panel.all((e) => e.cls.has('live-skip'));
const guard = () => panel.all((e) => e.cls.has('live-guard'))[0].textContent;
const heard = () => panel.all((e) => e.cls.has('live-you'))[0].textContent;

let failed = 0;
let ran = 0;
const check = (ok, what) => { if (!ok) { failed++; console.log(`  HATA: ${what}`); } else if (verbose) console.log(`  tamam: ${what}`); };
async function scenario(name, fn) {
  if (only && !name.includes(only)) return;
  ran++;
  if (verbose) console.log(name);
  const before = failed;
  try { await fn(); } catch (e) { failed++; console.log(`  HATA: ${e.stack}`); }
  Live.close();
  await advance(100);
  if (failed > before) console.log(`↑ ${name}\n  mesajlar ${JSON.stringify(sim.log)}\n  ses ${JSON.stringify(sim.audio.map((a) => [Math.round(a.at), a.text, a.cut]))}`);
}

// ---------------------------------------------------------------- söz sırası
const HALVES = [
  ['yarın sabah için', 'bana bir alarm kur'], ['bana bir hikâye anlat ama', 'çok uzun olmasın'], ['masaüstündeki dosyaları', 'tarihe göre sırala'],
  ['ben şimdi şey', 'yarın Ankara\'ya gideceğim'], ['önce dosyayı açıp', 'içindeki hataları düzelt'], ['bu projenin toplam maliyeti', 'ne kadar olur'],
  ['geçen hafta yazdığımız raporun', 'son halini göster'], ['eve gelince', 'bana süt almamı hatırlat'],
];
await scenario('duraklama: yarım cümle tek mesaj olur, arada yanıt başlamaz', async () => {
  for (const gap of [1000, 1500, 2000]) {
    for (const [a, b] of HALVES) {
      await open();
      await say(a);
      const from = T;
      await advance(gap);
      const early = answers().filter((x) => x.at >= from).length;
      await say(b);
      await advance(4000);
      check(users().length === 1 && low(users()[0]).includes(b.split(' ')[0]), `${gap} ms, "${a} … ${b}" → ${JSON.stringify(users())}`);
      check(early === 0, `${gap} ms, "${a}": arada yanıt başlamamalı`);
      check(answers().length > 0, `${gap} ms, "${a}": yanıt seslendirilmeli`);
    }
  }
});
await scenario('duraklama: bitmiş görünen söz sürerse yine tek mesaj olur', async () => {
  for (const gap of [1000, 1400]) {
    await open();
    await say('bana bir hikâye anlat');
    await advance(gap);
    await say('içinde kedi de olsun');
    await advance(4000);
    check(users().length === 1 && /kedi/.test(users()[0]) && /hikâye/.test(users()[0]), `${gap} ms → ${JSON.stringify(users())}`);
    check(sim.log.length === 2, `geçmişte tek mesaj ve tek yanıt kalmalı: ${JSON.stringify(sim.log)}`);
  }
});
await scenario('duraklama: üç parça', async () => {
  await open({ thinkMs: 1500 });
  await say('bana bir hikâye anlat');
  await advance(1300);
  await say('içinde kedi olsun');
  await advance(1300);
  await say('kısa olsun');
  await advance(5000);
  check(users().length === 1 && /hikâye.*kedi.*kısa/i.test(users()[0]), JSON.stringify(users()));
});
await scenario('duraklama: bitmiş cümleye gecikmeden yanıt verilir', async () => {
  for (const t of ['yarın hava nasıl olacak?', 'bana bir fıkra anlat', 'evet', 'saat kaç', 'masaüstündeki raporu oku']) {
    await open();
    const end = await say(t);
    await advance(4000);
    const first = answers()[0]?.at - end;
    check(first < 800 + 600 + 150 + 250, `"${t}": yanıt ${Math.round(first)} ms sonra`);
  }
  // Yüklemsiz söz: yanıt en çok MAYBE_MS bekletilir.
  await open();
  const end = await say('İstanbul hava durumu');
  await advance(4000);
  check(answers()[0].at - end < 2400, `yüklemsiz söz: ${Math.round(answers()[0].at - end)} ms`);
});
await scenario('duraklama: yarım cümle hiç tamamlanmazsa yine gönderilir', async () => {
  await open();
  const end = await say('yarın sabah için');
  await advance(6000);
  check(users().length === 1 && answers()[0].at - end < 4000, JSON.stringify(users()));
});
await scenario('duraklama: aradaki tıkırtılar cümleyi bölmez', async () => {
  await open({ noise: (t) => (Math.floor(t / 400) % 2 && t % 400 < 60 ? { db: -40, v: 0.1, w: null } : null) });
  await say('yarın sabah için');
  await advance(1500);
  await say('alarm kur');
  await advance(6000);
  check(users().length === 1, JSON.stringify(users()));
});
await scenario('duraklama: ekran kartı meşgulken (erken çeviri yok) de tek mesaj', async () => {
  for (const gap of [1000, 1500, 2000]) {
    await open({ gpuBusy: true, sttMs: 300 });
    await say('yarın sabah için');
    await advance(gap);
    await say('bana bir alarm kur');
    await advance(5000);
    check(users().length === 1, `${gap} ms → ${JSON.stringify(users())}`);
  }
});
await scenario('duraklama: yanıt yeni başlamışken söylenen kısa devam da birleşir', async () => {
  for (const b of ['iki milyon', 'şu sarı köpeğin adı ne olsun', 'sıra']) {
    await open({ thinkMs: 200 });
    await say('bana ülkenin nüfusunu söyle');
    await advance(1700);
    check(answers().length > 0, 'yanıt başlamış olmalı');
    await say(b);
    await advance(5000);
    check(users().length === 1 && low(users()[0]).includes(b), `"${b}" → ${JSON.stringify(users())}`);
  }
});
await scenario('araya girme: Feride konuşurken söylenen ilk sözcük kaybolmaz', async () => {
  await open({ model: () => ({ say: 'Bir varmış bir yokmuş, evvel zaman içinde uzun mu uzun bir masal varmış. Bu masal bitmek bilmezmiş.' }) });
  await say('bana bir masal anlat');
  await advance(5000);
  await say('kısa kes de şu hava durumuna bak', { db: -26 });
  await advance(4000);
  check(users().length === 2 && low(users()[1]).startsWith('kısa kes'), JSON.stringify(users()));
});
await scenario('araya girme: sorunun sonuna denk gelen kısa karşılık kaybolmaz', async () => {
  for (const early of [100, 250, 400, 550]) {
    await open({ thinkMs: 200, model: () => ({ say: 'İstersen bunu masaüstüne de kaydedebilirim, ne dersin?' }) });
    await say('bana bir liste yap');
    while (!answers().length) await advance(50);
    await advance(300 + answers()[0].text.length * 55 - early);
    await say('olur');
    await advance(3000);
    check(users().length === 2 && low(users()[1]).startsWith('olur'), `${early} ms önce → ${JSON.stringify(users())}`);
  }
});
await scenario('araya girme: yanıt duyulduktan sonra söylenen yeni mesajdır', async () => {
  await open({ model: () => ({ say: 'Bir varmış bir yokmuş. Evvel zaman içinde uzun mu uzun bir masal varmış. Bu masal bitmek bilmezmiş.' }) });
  await say('bana bir masal anlat');
  await advance(5500);
  check(answers().length > 0 && !answers()[0].cut, 'yanıt okunuyor');
  await say('dinozorlu bir masal istiyorum');
  await advance(4000);
  check(users().length === 2, JSON.stringify(users()));
});
await scenario('araya girme: araç çalışırken söylenen ek talimattır', async () => {
  await open({ model: () => ({ tool: 'internette ara', toolMs: 4000 }) });
  await say('bugünkü haberleri araştır');
  await advance(2200);
  await say('yalnızca spor haberleri olsun');
  await advance(7000);
  check(users().length === 1 && sim.log.some((m) => m.role === 'steer' && /spor/.test(m.text)), JSON.stringify(sim.log));
  check(sim.amends === 0, 'geri alma olmamalı');
});
await scenario('yankı: gecikmeli hoparlörden gelen kendi sesi mesaj olmaz, sözü yarım kalmaz', async () => {
  const tale = 'Bir varmış bir yokmuş. Uzak bir ülkede küçük bir kız yaşarmış. Bir gün ormanda yaşlı bir adamla karşılaşmış. Ertesi sabah kocaman bir ağaç büyümüş.';
  let i = 0;
  for (const echoLag of [60, 180, 300]) {
    for (const echo of [-50, -40, -34, -28]) {
      await open({ onlyMe: ++i % 2 > 0 });
      Object.assign(sim, { echoLag, model: (t) => ({ say: /masal/i.test(t) ? tale : 'Tamam.' }) });
      await say('bana bir masal anlat', { db: -24 });
      sim.echo = echo;
      if (i % 3) for (let at = T + 200 * i; at < T + 18000;) at = bang(at, 200 + ((at * 7) % 500), { db: -36, speech: 0.3 }) + 500 + ((at * 13) % 900);
      await advance(22000);
      const said = answers().filter((x) => !x.cut).map((x) => x.text).join(' ');
      const where = `${echo} dB, ${echoLag} ms`;
      check(users().length === 1, `${where}: kendi sesi mesaj oldu ${JSON.stringify(users())}`);
      check(tale.split(/(?<=\.) /).every((x) => said.includes(x)), `${where}: sözü yarım kaldı ${said}`);
    }
  }
});
await scenario('yankı: soru biter bitmez verilen kısa yanıt yankı sanılmaz', async () => {
  for (const [ask, reply] of [['Kırmızı mı olsun, mavi mi?', 'mavi'], ['Alarmı sekize kuruyorum, olur mu?', 'olur']]) {
    for (const gap of [0, 100, 250, 600]) {
      await open({ echoLag: 100, model: (t) => ({ say: /alarm/i.test(t) ? ask : 'Tamam.' }) });
      await say('bana bir alarm kur');
      sim.echo = -46;
      while (!answers().at(-1)?.end) await advance(FRAME);
      await advance(gap);
      await say(reply, { db: -24 });
      await advance(4000);
      check(low(users().at(-1)).includes(reply), `${gap} ms sonra "${reply}": ${JSON.stringify(users())}`);
    }
  }
});
await scenario('komutlar: dur ve sus hemen uygulanır, önceki mesaja eklenmez', async () => {
  await open({ thinkMs: 5000 });
  await say('bana bir masal anlat');
  await advance(1500);
  await say('dur');
  await advance(1600);
  check(!sim.run && users().length === 1, `durmalı: ${JSON.stringify(sim.log)}`);
  await say('saat kaç');
  await advance(7000);
  check(users().length === 2 && users()[1] === 'Saat kaç.', `komuttan sonraki söz ayrı mesajdır: ${JSON.stringify(users())}`);
});
await scenario('onay: evet beklemeden izin verir', async () => {
  await open({ model: () => ({ tool: 'dosyayı sil', approval: 'o1', toolMs: 300 }) });
  await say('eski dosyayı sil');
  await advance(6000);
  const end = await say('evet');
  await advance(1200);
  check(sim.answers[0]?.a === 'allow' && T - end < 1300, JSON.stringify(sim.answers));
  await advance(3000);
});
/** İzin sorusu sorulmuş bir sohbet; soru okunup bitene kadar ilerler. */
async function asked(opt) {
  await open({ model: () => ({ tool: 'dosyayı sil', approval: 'o1', toolMs: 300 }), ...opt });
  await say('şu eski dosyayı sil');
  await advance(6500);
  while (sim.player.busy) await advance(FRAME);
  check(sim.run?.approval === 'o1', `izin sorulmuş olmalı: ${JSON.stringify(answers().at(-1))}`);
}
const allowed = () => sim.answers.some((a) => a.a === 'allow');
const asks = () => answers().filter((a) => /nlayamadım|seçemedim/.test(a.text)).length;
await scenario('onay: anlaşılmayan yanıtta en çok üç kez sorulur, sonraki "evet" yine geçerlidir', async () => {
  await asked();
  for (let i = 1; i <= 5; i++) {
    await say('şimdi tam olarak bilemedim');
    await advance(9000);
    check(asks() === Math.min(i, 3), `${i}. yanıttan sonra ${asks()} kez sorulmuş`);
  }
  check(/^Yine anlayamadım/.test(answers().at(-1).text), answers().at(-1).text);
  await say('evet');
  await advance(1500);
  check(allowed(), JSON.stringify(sim.answers));
  await advance(3000);
});
await scenario('onay: kalabalık yinelenen soruyu yarıda kesse de soru en çok üç kez duyulur', async () => {
  for (const gap of [700, 1500, 2500]) {
    await asked();
    await say('şimdi tam olarak bilemedim');
    for (let i = 0; i < 8; i++) {
      await advance(gap);
      await say('... ... ...', { who: 'kalabalık', ms: 1200, db: -24 });
      await advance(900);
    }
    await advance(9000);
    check(sim.audio.some((a) => a.cut), `${gap}: gürültü hiç kesmemiş`);
    check(asks() >= 1 && asks() <= 3 && !allowed(), `${gap}: ${asks()} kez duyuldu`);
    await say('evet');
    await advance(1500);
    check(allowed(), `${gap}: ${JSON.stringify(sim.answers)}`);
    await advance(3000);
  }
});
await scenario('onay: yazıya dökülemeyen yanıttan sonra soru yinelenir, gürültüden sonra yinelenmez', async () => {
  await asked();
  bang(T, 900, { speech: 0.25 });
  await advance(8000);
  check(asks() === 0, 'gürültü yanıt sayılmamalı');
  await say('...', { ms: 500, speech: 0.8 });
  await advance(2000);
  check(asks() === 0, 'hemen sorulmamalı');
  await advance(6000);
  check(asks() === 1, `${asks()} kez sorulmuş`);
  // Kullanıcı bu arada konuşursa soru yinelenmez.
  await say('...', { ms: 500, speech: 0.8 });
  await advance(1800);
  await say('evet');
  await advance(1500);
  check(asks() === 1 && allowed(), JSON.stringify([asks(), sim.answers]));
  check(!sim.audio.some((a) => /Hâlâ/.test(a.text)), 'izin beklenen süre iş süresi sayılmamalı');
  await advance(3000);
});
await scenario('onay: yabancı "yes" ve dili kuşkulu "evet" izin vermez', async () => {
  for (const turkish of [0.001, 0.009, 0.04]) {
    await asked();
    for (let i = 0; i < 2; i++) {
      await say('evet', { turkish });
      await advance(9000);
    }
    check(!allowed() && asks() === 2, `${turkish}: ${JSON.stringify([sim.answers, asks()])}`);
    await say('evet izin veriyorum');
    await advance(1500);
    check(allowed(), `${turkish}: ${JSON.stringify(sim.answers)}`);
    await advance(3000);
  }
});
await scenario('onay: kalabalıkta kuşkulu kalan "evet" gürültüden ayrılınca anlaşılırsa sayılır, yabancı "yes" sayılmaz', async () => {
  for (const [turkish, alone, ok] of [[0.02, 0.3, true], [0.02, 0.03, false], [0.001, 0.3, false]]) {
    await asked();
    const n = sim.stt.length;
    await say('evet', { turkish, alone });
    await advance(2500);
    check(allowed() === ok, `${turkish}, ayrılınca ${alone}: ${JSON.stringify([sim.answers, sim.stt.slice(n).map((j) => j.text)])}`);
    await advance(6000);
  }
});
await scenario('onay: diline bakılamayan "evet" ancak yinelenince sayılır', async () => {
  await asked({ noLanguage: true });
  await say('evet');
  await advance(9000);
  check(!allowed() && asks() === 1, JSON.stringify([sim.answers, asks()]));
  await say('evet');
  await advance(1500);
  check(allowed(), JSON.stringify(sim.answers));
  await advance(3000);
});
await scenario('onay: Feride\'nin sorusunun gecikmeli yankısı izin sayılmaz', async () => {
  for (const echo of [-50, -40, -30, -20]) {
    for (const echoLag of [90, 150, 300, 450, 560, 640]) {
      await asked({ echo, echoLag, garble: true });
      await advance(8000);
      check(!sim.answers.length && users().length === 1, `${echo} dB, ${echoLag} ms: ${JSON.stringify([sim.answers, users()])}`);
      await say('evet', { db: -24 });
      await advance(1500);
      check(allowed(), `${echo} dB, ${echoLag} ms: ${JSON.stringify(sim.answers)}`);
      await advance(3000);
    }
  }
});
await scenario('araya girme: Feride konuşurken söylenen kısa söz yankı sanılmaz', async () => {
  const tale = 'Bir varmış bir yokmuş. Uzak bir ülkede küçük bir kız yaşarmış. Bir gün ormanda yaşlı bir adamla karşılaşmış.';
  // Ses ayırma açıkken Feride, konuşanı tanıyana kadar kısık sesle sürdürür. `echo`: sesi mikrofona da geliyor.
  for (const [onlyMe, echo] of [[false, 0], [true, 0], [false, -40], [true, -32]]) {
    for (const at of [300, 900, 1700, 2600]) {
      const where = `${onlyMe ? 'yalnız o' : 'herkes'}, yankı ${echo} dB, ${at} ms`;
      for (const reply of ['yok gerek kalmadı', 'başka bir masal anlat', 'hayır onu istememiştim']) {
        await open({ onlyMe, model: (t) => ({ say: /masal/i.test(t) ? tale : 'Tamam.' }) });
        await say('bana bir masal anlat');
        sim.echo = echo;
        while (!sim.player.busy) await advance(FRAME);
        await advance(at);
        await say(reply, { db: -26 });
        await advance(5000);
        check(low(users().at(-1)).includes(reply.split(' ')[0]), `${where}, "${reply}": ${JSON.stringify(users())}`);
      }
      if (echo) continue; // iki ses karışınca "evet" net çıkmaz, soru yinelenir
      await asked({ onlyMe });
      await say('şimdi tam olarak bilemedim');
      while (!sim.player.busy) await advance(FRAME);
      await advance(at);
      await say('evet izin veriyorum', { db: -26 });
      await advance(2500);
      check(allowed(), `${where}, izin: ${JSON.stringify(sim.answers)}`);
      await advance(3000);
    }
  }
});
await scenario('yankı: Feride\'nin sesi mikrofona kaçarken de "dur" ve "sus" hemen susturur', async () => {
  const story = 'Bir varmış bir yokmuş, uzak bir köyde yaşlı bir değirmenci yaşarmış. Değirmenci her sabah gün doğmadan kalkar, dereye iner ve suyun sesini dinlermiş. '
    + 'Bir gün derenin kenarında parlayan küçük bir taş bulmuş. Taşı eline aldığında içinden ince bir ışık yükselmiş.';
  for (const echo of [-44, -38]) {
    for (const word of ['dur', 'sus', 'feride dur artık']) {
      for (const at of [900, 2600, 4300, 6000]) {
        await open({ echo: -100, model: () => ({ say: story }) });
        await say('bana bir masal anlat');
        sim.echo = echo;
        while (!sim.player.busy) await advance(FRAME);
        await advance(at);
        await say(word, { db: -24 });
        await advance(1100);
        check(!sim.player.busy && users().length === 1, `${word}, yankı ${echo} dB, ${at} ms: ${JSON.stringify([users(), sim.stt.slice(-3).map((j) => j.text)])}`);
      }
    }
  }
});
await scenario('yankı: sonu yanlış yazılan kendi sesi mesaj olmaz', async () => {
  for (const answer of ['Tamam, kapattım.', 'Alarmı sekize kuruyorum, olur mu?']) {
    for (const echo of [-46, -34]) {
      for (const echoLag of [350, 450, 640]) {
        await open({ echoLag, garble: true, model: () => ({ say: answer }) });
        await say('bana bir alarm kur');
        sim.echo = echo;
        await advance(9000);
        check(users().length === 1, `${answer} ${echo} dB, ${echoLag} ms: ${JSON.stringify(users())}`);
      }
    }
  }
});

// ---------------------------------------------------------------- gürültü ve yazıya çevirme sırası
/** `n` gürültü parçası: onda dördü konuşmaya hiç benzemez, dördü belirsizdir, ikisi benzer. */
function bangs(n, chances = [0.05, 0.25, 0.7, 0.05, 0.3, 0.05, 0.2, 0.6, 0.05, 0.15]) {
  let at = T;
  for (let i = 0; i < n; i++) at = bang(at, 300 + (i * 97) % 300, { speech: chances[i % chances.length] }) + 900 + (i * 61) % 400;
  return at;
}
const jobs = () => sim.stt.filter((x) => x.purpose !== 'early');
await scenario('gürültü: 60 parçanın arasındaki söz en çok iki çeviri süresinde yazıya dökülür', async () => {
  for (const sttMs of [300, 2500]) {
    for (let shift = 0; shift < 5; shift++) {
      await open({ sttMs, gpuBusy: sttMs > 1000 });
      const to = bangs(60);
      await advance(38000 + shift * 700);
      const end = await say('yarın ankarada hava nasıl olacak');
      while (!/hava nasıl/.test(heard()) && T < end + 20000) await advance(20);
      const took = Math.max(...sim.stt.map((x) => (x.end || x.at) - x.at));
      check(T - end <= Math.max(2 * took, 800 + took) + 60, `çeviri ${sttMs} ms, ${shift}: ${Math.round(T - end)} ms sonra (en uzun çeviri ${Math.round(took)} ms)`);
      await advance(700);
      check(users().length === 1, 'metin çıkınca mesaj da gitmeli');
      await advance(to - T + 5000);
      check(users().length === 1 && /Yarın ankarada hava nasıl olacak/.test(users()[0]), JSON.stringify(users()));
      check(jobs().length < 40, `çeviri sayısı ${jobs().length}`);
      check(sim.stt.every((x) => x.ms <= 25500), 'kayıt 25 saniyeyi aşmamalı');
      check(answers().length > 0 && !sim.audio.some((a) => a.cut), 'yanıt gürültüyle kesilmemeli');
    }
  }
});
await scenario('gürültü: konuşmaya benzemeyen ses hiç çevrilmez, belirsiz ses seyrek çevrilir', async () => {
  await open();
  bangs(60, [0.05]);
  await advance(90000);
  check(sim.stt.length === 0, `konuşmaya benzemeyen: ${sim.stt.length} çeviri`);
  await open({ wake: true });
  bangs(60, [0.25]);
  await advance(90000);
  check(sim.stt.length <= 20 && users().length === 0, `belirsiz: ${sim.stt.length} çeviri`);
  S.settings.voice.wake_word = false;
});
await scenario('gürültü: sessiz odada kısık söylenen yine mesaj olur', async () => {
  await open();
  const end = await say('yarın hava nasıl olacak', { speech: 0.25, db: -48 });
  await advance(3000);
  check(users().length === 1 && answers()[0].at - end < 2600, `${JSON.stringify(users())} ${Math.round(answers()[0]?.at - end)}`);
});
await scenario('gürültü: yanıtı iki kez boş yere kestikten sonra Feride susmaz, kullanıcının sözü yine geçer', async () => {
  const story = 'Bir varmış bir yokmuş, uzak bir ülkede küçük bir kız yaşarmış. Bir gün ormanda yaşlı bir adamla karşılaşmış. Adam ona parlak bir tohum vermiş. '
    + 'Ertesi sabah bahçede kocaman bir ağaç büyümüş. Ağacın dallarında altın renkli kuşlar ötermiş. Köydeki herkes bu kuşları görmeye gelmiş. Kış gelince kuşlar uçmuş. '
    + 'Küçük kız çok üzülmüş, her sabah pencereden göğe bakmış. Bahar olunca kuşların hepsi geri dönmüş. O günden sonra köyde kimse üzülmemiş, herkes mutlu yaşamış.';
  for (const onlyMe of [false, true]) {
    await open({ onlyMe, model: (t) => ({ say: /masal/i.test(t) ? story : 'Tamam.' }) });
    await say('bana uzun bir masal anlat');
    while (!sim.player.busy) await advance(FRAME);
    for (let i = 0; i < 4; i++) { await advance(1500); await say('... ... ...', { who: 'kalabalık', ms: 1500, db: -24 }); await advance(2200); }
    const cuts = sim.audio.filter((a) => a.cut).length;
    check(cuts === (onlyMe ? 0 : 2) && sim.player.busy && users().length === 1, `${cuts} kez kesildi ${JSON.stringify(users())}`);
    await say('yarın ankarada hava nasıl olacak');
    await advance(4000);
    check(users().length === 2 && /hava nasıl/.test(users()[1]), JSON.stringify(users()));
    check(answers().at(-1).text === 'Tamam.', answers().at(-1).text);
  }
});
await scenario('gürültü: Feride\'nin sözünü belirsiz ses kesmez; "dur" gürültüde de keser', async () => {
  const story = 'Bir varmış bir yokmuş, evvel zaman içinde uzun mu uzun bir masal varmış. Bu masal bitmek bilmezmiş. Dinleyen uyurmuş.';
  await open({ model: () => ({ say: story }) });
  await say('bana bir masal anlat');
  await advance(2500);
  let at = T;
  for (let i = 0; i < 10; i++) at = bang(at, 600, { db: -24, speech: 0.2 }) + 500;
  await advance(at - T + 1500);
  check(sim.audio.every((a) => !a.cut) && answers().length > 1, `kesilmemeli: ${JSON.stringify(sim.audio)}`);
  await open({ model: () => ({ say: story }), sttMs: 1200 });
  await say('bana bir masal anlat');
  await advance(4000);
  bangs(12);
  await advance(900);
  check(sim.player.busy, 'masal okunmalı');
  const from = await say('dur', { db: -24 });
  await advance(3200);
  check(!sim.player.busy || /Durdurdum/.test(answers().at(-1).text), `susmalı: ${JSON.stringify(answers().at(-1))} ${Math.round(T - from)}`);
});
await scenario('gürültü: kalabalık hiç susmazken de "dur" ve "sus" hemen susturur, komut mesaj olarak yinelenmez', async () => {
  const story = 'Bir varmış bir yokmuş, uzak bir ülkede bir kız yaşarmış. Bir gün ormanda yaşlı bir adamla karşılaşmış. Adam ona bir tohum vermiş. '
    + 'Ertesi sabah bahçede bir ağaç büyümüş. Ağacın dallarında kuşlar ötermiş. Köydeki herkes bu kuşları görmeye gelmiş.';
  for (const onlyMe of [false, true]) {
    for (const lead of [300, 1100, 3000]) { // gürültü başlayalı ne kadar oldu
      for (const cmd of ['dur', 'sus', 'dur bir dakika', 'feride dur artık']) {
        await open({ onlyMe, model: () => ({ say: story }) });
        await say('bana bir masal anlat');
        while (!sim.player.busy) await advance(FRAME);
        await advance(1200);
        bang(T, 12000, { db: -34, speech: 0.3 });
        await advance(lead);
        check(sim.player.busy && !sim.audio.some((a) => a.cut), `${lead} ms: kalabalık sözünü kesmemeli`);
        const end = await say(cmd, { db: -23 });
        await advance(900);
        const at = sim.audio.find((a) => a.cut)?.end;
        await advance(5000);
        const last = answers().at(-1);
        check(at - end < 800 && (last.cut || last.text === 'Durdurdum.'), `"${cmd}", ${lead} ms: ${Math.round(at - end)} ms, sonra ${JSON.stringify(last)}`);
        check(users().length === 1, `"${cmd}", ${lead} ms: ${JSON.stringify(users())}`);
      }
    }
  }
});
await scenario('gürültü: sürekli müzikte söylenen söz ayrılır, müzik mesaj olmaz', async () => {
  await open();
  bang(T, 60000, { db: -36, speech: 0.2 });
  await advance(9000);
  const end = await say('bana yarın için bir alarm kur');
  await advance(6000);
  check(users().length === 1 && /alarm kur/.test(users()[0]), JSON.stringify(users()));
  check(answers()[0]?.at - end < 3500, `yanıt ${Math.round(answers()[0]?.at - end)} ms sonra`);
  const own = sim.stt.filter((x) => x.end > end - 500)[0];
  check(own.ms < 9000, `dakikalarca müzik değil, sözün çevresi çevrilmeli: ${own.ms} ms`);
  await advance(40000);
  check(users().length === 1, JSON.stringify(users()));
});
await scenario('sıra: çeviri sürerken söylenen parçalar tek kayıtta, sırasıyla gider', async () => {
  await open({ sttMs: 3000, gpuBusy: true });
  await say('önce dosyayı açıp');
  await advance(1000);
  await say('içindeki hataları düzelt');
  await advance(1000);
  await say('sonra bana haber ver');
  await advance(9000);
  check(jobs().length === 2, `iki çeviri yetmeli: ${JSON.stringify(sim.stt)}`);
  check(users().length === 1 && /dosyayı açıp.*hataları düzelt.*haber ver/i.test(users()[0]), JSON.stringify(users()));
});
await scenario('sıra: izin yanıtı tek başına çevrilir, belirsiz sesten izin sayılmaz', async () => {
  const ask = async (opt) => {
    await open({ model: () => ({ tool: 'dosyayı sil', approval: 'o1', toolMs: 300 }), ...opt });
    await say('şu eski dosyayı sil');
    await advance(11000);
  };
  await ask({ sttMs: 2500, gpuBusy: true });
  bang(T, 500, { speech: 0.7 });
  await advance(1500);
  await say('evet');
  await advance(7000);
  check(sim.answers[0]?.a === 'allow', `izin verilmeli: ${JSON.stringify(sim.answers)}`);
  check(sim.stt.at(-1).ms < 2200, `başka sesle birleşmemeli: ${sim.stt.at(-1).ms} ms`);
  await advance(3000);
  await ask({});
  await say('evet', { speech: 0.25 });
  await advance(2500);
  check(!sim.answers.length && /Sesini tam seçemedim/.test(answers().at(-1).text), `belirsiz sesle verilmemeli: ${JSON.stringify(sim.answers)}`);
  await advance(7000);
  await say('evet');
  await advance(1500);
  check(sim.answers[0]?.a === 'allow', JSON.stringify(sim.answers));
  await advance(3000);
});
const CROWD = { who: 'kalabalık', speech: 0.8 };
await scenario('ortam: kalabalık uğultusundan uydurulan söz mesaj olmaz, sonuncusu ekranda kalır ve gönderilebilir', async () => {
  await open();
  await say('şarkı söylüyor bunlar', CROWD);
  await advance(4000);
  await say('tamam bu ne', CROWD);
  await advance(4000);
  check(!users().length && !answers().length, `mesaj olmamalı, Feride konuşmamalı: ${JSON.stringify([users(), answers().map((a) => a.text)])}`);
  check(skips().length === 1 && /Ortamdan gelen bir ses sandım, iletmedim: Tamam bu ne/.test(skips()[0].textContent), skips().map((x) => x.textContent).join('|'));
  await say('yarın hava nasıl olacak');
  await advance(4000);
  check(users().length === 1 && /Yarın hava nasıl/.test(users()[0]), JSON.stringify(users()));
  skips()[0].all((e) => e.tag === 'button')[0].attrs.onclick();
  await advance(3000);
  check(users().length === 2 && /Tamam bu ne/.test(users()[1]) && !skips().length, `gönder: ${JSON.stringify(users())}`);
});
await scenario('ortam: karşılıklı konuşmada net söz dil denetimiyle bekletilmez; ilk söz ve uzaktan söylenen denetlenir', async () => {
  await open();
  for (const [text, opt, checked] of [['yarın hava nasıl olacak', {}, true], ['bana bir fıkra anlat', {}, false], ['bir tane daha anlat', { speech: 0.7 }, true]]) {
    await say(text, opt);
    await advance(4000);
    check(low(users().at(-1)).startsWith(text) && sim.stt.at(-1).check === checked, `${text}: ${JSON.stringify([users(), sim.stt.at(-1)])}`);
  }
  check(users().length === 3, JSON.stringify(users()));
});
await scenario('ortam: ilk ses ya da uzun sessizlikten sonra başlayan film Türkçe söz sanılmaz', async () => {
  await open();
  await say('teşekkür ederim', { turkish: 0 }); // "Thank you so much for watching"
  await advance(3000);
  check(!users().length, JSON.stringify(users()));
  await open();
  await say('yarın hava nasıl olacak');
  await advance(40000);
  await say('hadi benimle bakım', { turkish: 0 });
  await advance(3000);
  check(users().length === 1, JSON.stringify(users()));
});
await scenario('ortam: gürültüde kuşkulu tek sözcük elenir, Feride\'nin sorusuna yanıtsa geçer', async () => {
  for (const ask of [false, true]) {
    await open({ model: () => ({ say: ask ? 'Yarın mı, bugün mü?' : 'Tamam.' }) });
    await say('have you seen my brother', { turkish: 0 });
    await advance(3000);
    await say('bana bir alarm kur');
    await advance(6000);
    await say('yarın', { speech: 0.8, turkish: 0.007 });
    await advance(3000);
    check(users().length === (ask ? 2 : 1), `${ask}: ${JSON.stringify(users())}`);
  }
});
await scenario('ortam: kalabalıktan gelen "evet" izin vermez, Feride yeniden sorar', async () => {
  for (const opt of [CROWD, { speech: 0.8, turkish: 0.015 }]) {
    await open({ model: () => ({ tool: 'dosyayı sil', approval: 'o1', toolMs: 300 }) });
    await say('şu eski dosyayı sil');
    await advance(11000);
    await say('evet', opt);
    await advance(2500);
    check(!sim.answers.length && /Sesini tam seçemedim/.test(answers().at(-1).text), `izin verilmemeli: ${JSON.stringify([sim.answers, answers().at(-1).text])}`);
    await advance(7000);
    await say('evet');
    await advance(1500);
    check(sim.answers[0]?.a === 'allow', JSON.stringify(sim.answers));
    await advance(3000);
  }
});
await scenario('ortam: tanınan kullanıcının kuşkulu cümlesi elenmez; tek sözcüğü elenir, izin yanıtı yinelenir', async () => {
  for (const onlyMe of [false, true]) {
    await open({ onlyMe });
    await say('biz de ağaçların altına oturduk', { speech: 0.8, turkish: 0.001 });
    await advance(4000);
    check(users().length === (onlyMe ? 1 : 0) && skips().length === (onlyMe ? 0 : 1), `${onlyMe}: ${JSON.stringify([users(), skips().map((x) => x.textContent)])}`);
  }
  await say('teşekkürler', { speech: 0.8, turkish: 0.001, ms: 1200 });
  await advance(4000);
  check(users().length === 1 && skips().length === 1, JSON.stringify([users(), skips().map((x) => x.textContent)]));
  await open({ onlyMe: true, model: () => ({ tool: 'dosyayı sil', approval: 'o1', toolMs: 300 }) });
  await say('şu eski dosyayı sil');
  await advance(11000);
  await say('evet sana izin veriyorum', { speech: 0.8, turkish: 0.001 });
  await advance(2500);
  check(!sim.answers.length && /Sesini tam seçemedim/.test(answers().at(-1).text), JSON.stringify([sim.answers, answers().at(-1).text]));
});
await scenario('ortam: uğultuyla aynı kayıtta çevrilen gerçek söz elenmez', async () => {
  await open({ sttMs: 4000, gpuBusy: true });
  await say('merhaba feride nasılsın');
  await advance(900);
  await say('şarkı söylüyor bunlar', CROWD);
  await advance(900);
  await say('yarın hava nasıl olacak');
  await advance(15000);
  check(sim.stt.at(-1).ms > 3000 && !sim.stt.at(-1).check, `birlikte çevrilmeli: ${JSON.stringify(sim.stt)}`);
  check(/hava nasıl olacak/.test(users().at(-1)) && !skips().length, JSON.stringify([users(), skips().map((x) => x.textContent)]));
});
await scenario('ortam: yabancı konuşma duyulduktan sonra net sözlerin de diline bakılır', async () => {
  await open();
  await say('have you seen my brother', { turkish: 0 });
  await advance(3000);
  await say('hadi benimle bakım', { turkish: 0 }); // yabancı bir cümleden böyle Türkçe söz de çıkıyor
  await advance(3000);
  check(!users().length && !answers().length, JSON.stringify(users()));
  await say('yarın hava nasıl olacak');
  await advance(5000);
  check(users().length === 1 && sim.stt.at(-1).check, JSON.stringify([users(), sim.stt.at(-1)]));
  await advance(600000);
  for (const text of ['bana bir fıkra anlat', 'bir tane daha anlat']) { await say(text); await advance(5000); }
  check(users().length === 3 && !sim.stt.at(-1).check, JSON.stringify([users(), sim.stt.at(-1)]));
});
await scenario('ortam: dili kuşkulu söz bir dakika içinde yinelenince kabul edilir', async () => {
  await open();
  for (const wait of [70000, 20000, 5000]) {
    await say('yarın hava nasıl olacak', { speech: 0.8, turkish: 0.02 });
    await advance(wait);
    check(users().length === (wait > 6000 ? 0 : 1), `${wait}: ${JSON.stringify(users())}`);
  }
});
await scenario('ortam: iki kez elenen kişiye Feride anlayamadığını söyler, gürültüye söylemez', async () => {
  await open();
  for (let i = 0; i < 2; i++) { await say('yarın hava nasıl olacak', { speech: 0.8, turkish: 0.001 }); await advance(2500); }
  await advance(6000);
  check(!users().length && answers().length === 1 && /^Seni duydum ama anlayamadım/.test(answers()[0].text), JSON.stringify(answers()));
});
await scenario('ortam: "Hey Feride" uğultunun içinde de seslenme sayılır', async () => {
  await open();
  await say('hey feride yarın hava nasıl olacak', { speech: 0.8, turkish: 0.001 });
  await advance(4000);
  check(users().length === 1 && /^Yarın hava nasıl olacak/i.test(users()[0]) && !skips().length, JSON.stringify(users()));
});
await scenario('ortam: yabancı konuşmayla aynı kayda giren net söz tek başına yeniden çevrilir', async () => {
  await open({ sttMs: 4000, gpuBusy: true });
  await say('have you seen my brother', { turkish: 0 });
  await advance(900);
  await say('yarın hava nasıl olacak');
  await advance(900);
  await say('take the letter', { turkish: 0 });
  await advance(30000);
  check(users().length === 1 && /^Yarın hava nasıl olacak/.test(users()[0]), JSON.stringify([users(), sim.stt]));
});
await scenario('ortam: "dur" kalabalıkta da geçerlidir', async () => {
  for (const words of ['dur', 'feride dur', 'feride dur artık', 'sus']) {
    await open({ model: () => ({ say: 'Bir varmış bir yokmuş, evvel zaman içinde uzun mu uzun bir masal varmış. Bu masal bitmek bilmezmiş. Dinleyen uyurmuş.' }) });
    await say('bana uzun bir masal anlat');
    await advance(5000);
    check(sim.player.busy, `${words}: masal okunmalı`);
    await say(words, { speech: 0.8, turkish: 0.001 });
    await advance(6000);
    check(!skips().length && !answers().slice(-1).some((a) => /masal|uyurmuş/.test(a.text) && a.at > T - 5000), `${words}: ${JSON.stringify([answers().slice(-2), skips().map((x) => x.textContent)])}`);
  }
});
await scenario('sıra: belirsiz ses, ondan sonraki sözden geç çevrilirse o söze karışmaz', async () => {
  await open({ sttMs: 2500, gpuBusy: true });
  bang(T, 500, { speech: 0.3 });
  await advance(1500);
  await say('haydi gidelim artık', { speech: 0.2, db: -40 });
  await advance(900);
  await say('bana bir fıkra anlat');
  await advance(15000);
  check(users().length === 1 && users()[0] === 'Bana bir fıkra anlat.', JSON.stringify(users()));
  check(skips().length === 1 && /Bunu tam duyamadım, iletmedim: Haydi gidelim/.test(skips()[0].textContent), skips().map((x) => x.textContent).join('|'));
});
await scenario('sıra: başkasının sözleri beklerken kullanıcınınki öne geçer, karışmaz', async () => {
  await open({ onlyMe: true, sttMs: 2500, gpuBusy: true });
  await say('merhaba feride nasılsın bugün bakalım');
  await advance(15000);
  sim.log.length = 0;
  await say('akşam haberlerine hoş geldiniz efendim', { who: 'tv', db: -36 });
  await advance(1000);
  await say('bugün ülke genelinde yağmur bekleniyor', { who: 'tv', db: -36 });
  await advance(1000);
  await say('uzmanlar vatandaşları uyarıyor dikkat edin', { who: 'tv', db: -36 });
  await advance(1000);
  const end = await say('bana bir fıkra anlat lütfen');
  while (!users().length && T < end + 20000) await advance(20);
  check(users()[0] === 'Bana bir fıkra anlat lütfen.' && T - end < 800 + 2 * 2700, `${Math.round(T - end)} ms ${JSON.stringify(users())}`);
  await advance(9000);
  check(users().length === 1 && /vatandaşları/.test(skips().map((x) => x.textContent).join('|')), `${JSON.stringify(users())} ${skips().map((x) => x.textContent)}`);
});
await scenario('sıra: "Hey Feride" gürültüde de duyulur, gürültü denetimleri seyrektir', async () => {
  for (const speech of [0.95, 0.3]) {
    reset({ wake: true, sttMs: 1500 });
    Live.syncStandby();
    await advance(500);
    bangs(40);
    await advance(30000);
    const from = await say('hey feride', { speech });
    while (!Live.isActive() && T < from + 20000) await advance(20);
    check(T - from < (speech > 0.5 ? 450 + 2 * 1800 : 12000), `${speech}: ${Math.round(T - from)} ms sonra uyandı`);
    check(sim.stt.length < 26, `${sim.stt.length} denetim`);
    S.settings.voice.wake_word = false;
    Live.close();
    Live.syncStandby();
    await advance(200);
  }
});
await scenario('konuşma algılama yüklenemezse her ses eskisi gibi çevrilir', async () => {
  const { error } = console;
  console.error = () => {};
  await open({ noVad: true });
  console.error = error;
  await say('yarın sabah için');
  await advance(1500);
  await say('bana bir alarm kur');
  await advance(4000);
  check(users().length === 1 && /sabah için bana bir alarm kur/i.test(users()[0]), JSON.stringify(users()));
  await say('dur');
  await advance(2000);
  check(users().length === 1, JSON.stringify(users()));
});

// ---------------------------------------------------------------- yalnızca kullanıcıyı dinleme
await scenario('başkası: sözü mesaj olmaz, ekranda kalır, tek dokunuşla gönderilir', async () => {
  await open({ onlyMe: true });
  await say('bana bir fıkra anlat lütfen');
  await advance(5000);
  await say('akşam yemeğinde ne yapsak acaba', { who: 'eş' });
  await advance(3000);
  check(users().length === 1, `yalnızca kullanıcının sözü gitmeli: ${JSON.stringify(users())}`);
  check(skips().length === 1 && /Başka biri konuştu, yok saydım: Akşam yemeğinde/.test(skips()[0].textContent), skips().map((x) => x.textContent).join('|'));
  skips()[0].all((e) => e.tag === 'button')[0].attrs.onclick();
  await advance(3000);
  check(users().length === 2 && /yemeğinde/.test(users()[1]) && !skips().length, `gönder: ${JSON.stringify(users())}`);
});
await scenario('başkası: dur ve sus herkesten geçerlidir', async () => {
  for (const [t, tv] of [['dur', 0], ['sus', 0], ['dur', 1]]) {
    await open({ onlyMe: true, model: () => ({ say: 'Bir varmış bir yokmuş, evvel zaman içinde uzun mu uzun bir masal varmış. Bu masal bitmek bilmezmiş. Dinleyen uyurmuş.' }) });
    await say('bana uzun bir masal anlat');
    if (tv) television(20000, -44);
    await advance(5000);
    check(sim.player.busy, 'masal okunmalı');
    await say(t, { who: 'eş' });
    await advance(1500);
    check(!sim.player.busy || /Durdurdum/.test(answers().at(-1).text), `"${t}" susturmalı: ${JSON.stringify(answers().at(-1))}`);
  }
});
await scenario('başkası: kullanıcı hiç tanınmadıysa iki söz sonra süzgeç duraklar, tanınınca sürer', async () => {
  await open({ onlyMe: true });
  await say('bugün hava çok güzel olacak', { who: 'kısık ben' });
  await advance(2500);
  check(guard() === 'Yalnızca seni dinliyor' && !answers().length, 'ilk sözde duraklamamalı');
  await say('bugün hava nasıl olacak söylesene', { who: 'kısık ben' });
  await advance(9000);
  check(guard() === 'Herkesi dinliyor' && /herkesi dinliyorum/.test(answers()[0]?.text), `${guard()} ${JSON.stringify(answers())}`);
  check(users().length === 0 && skips().length === 2, 'ikisi de ekranda olmalı');
  await say('bugün hava nasıl olacak söylesene', { who: 'kısık ben' });
  await advance(5000);
  check(users().length === 1, `duraklatılmışken söz geçmeli: ${JSON.stringify(users())}`);
  await say('bana kısa bir masal anlatır mısın');
  await advance(4000);
  check(users().length === 2 && guard() === 'Yalnızca seni dinliyor', `tanınınca sürmeli: ${guard()}`);
});
await scenario('başkası: kullanıcı tanındıysa televizyon süzgeci duraklatmaz', async () => {
  await open({ onlyMe: true });
  await say('bana bir fıkra anlat lütfen');
  await advance(5000);
  television(60000, -30);
  await advance(64000);
  check(users().length === 1 && guard() === 'Yalnızca seni dinliyor', `${guard()} ${JSON.stringify(users())}`);
  check(skips().length >= 3, `televizyonun sözleri ekranda görünmeli: ${skips().length}`);
});
await scenario('başkası: ses bu mikrofonla tanıtıldıysa ya da önceki açılışta tanındıysa televizyon süzgeci duraklatmaz', async () => {
  Live.speakerChanged({ enrolled: true }, 'salon');
  const again = await import(`${pathToFileURL(path.join(dir, 'live.js')).href}?yeniden`); // uygulama yeniden açıldı
  for (const app of [Live, again]) {
    await open({ onlyMe: true, mic: 'salon' }, app);
    television(30000, -30);
    await advance(34000);
    check(!users().length && guard() === 'Yalnızca seni dinliyor' && skips().length >= 2, `${guard()} ${skips().length}`);
    app.close();
  }
});
await scenario('başkası: biri konuştuktan sonra kullanıcının alçalan sesi susmuş sayılmaz', async () => {
  // Cümlenin son sözcükleri çoğu zaman 6–10 dB alçalır; ötekinin sesi de kullanıcınınkinden bu kadar kısık olabilir.
  for (const other of [-33, -36, -40]) {
    for (const [gap, drop] of [[600, 6], [600, 9], [3000, 6], [20000, 9]]) {
      await open({ onlyMe: true });
      await say('bugün hava nasıl olacak acaba', { db: -28 });
      await advance(8000);
      await say('ben birazdan dışarı çıkıyorum haberin olsun', { who: 'anne', db: other });
      await advance(gap);
      const at = speak('masaüstündeki eski raporun', T, { db: -28 });
      await advance(speak('son halini göster', at + 45, { db: -28 - drop }) - T);
      await advance(6000);
      check(low(users().at(-1)) === 'masaüstündeki eski raporun son halini göster.', `öteki ${other} dB, ${gap} ms önce, ${drop} dB alçalıyor: ${JSON.stringify(users())}`);
    }
  }
});
await scenario('başkası: televizyon açıkken soru anlaşılır, yanıt kesilmez', async () => {
  for (const db of [-50, -44, -38, -34, -31]) {
    await open({ onlyMe: true });
    television(26000, db);
    await advance(6000);
    const end = await say('yarın ankarada hava nasıl olacak');
    await advance(9000);
    const said = low(users().join(' '));
    check(users().length === 1 && /yarın.*hava nasıl olacak/.test(said), `${db} dB: ${JSON.stringify(users())}`);
    const mine = said.split(' ').filter((w) => /yarın|ankarada|hava|nasıl|olacak/.test(w)).length;
    check(said.split(' ').length - mine <= (db < -36 ? 1 : 4), `${db} dB: televizyonun sözleri karışmamalı: "${said}"`);
    const a = answers().filter((x) => x.at > end);
    check(a.length > 0 && a[0].at - end < (db < -32 ? 2600 : 5500), `${db} dB: yanıt ${a.length ? Math.round(a[0].at - end) : 'yok'} ms sonra`);
    check(a.every((x) => !x.cut), `${db} dB: yanıt kesilmemeli: ${JSON.stringify(a)}`);
  }
});
await scenario('başkası: Feride\'nin sözünü kesmez; kullanıcı keser', async () => {
  const story = 'Bir varmış bir yokmuş, evvel zaman içinde uzun mu uzun bir masal varmış. Bu masal bitmek bilmezmiş. Dinleyen uyurmuş.';
  for (const who of ['eş', 'ben']) {
    await open({ onlyMe: true, model: () => ({ say: story }) });
    await say('bana bir masal anlat lütfen');
    await advance(4000);
    const n = answers().length;
    const from = T;
    await say(who === 'ben' ? 'şimdi kısa kes de hava durumuna bak' : 'akşam yemeğine misafir gelecek haberin olsun', { who, db: -26 });
    await advance(6000);
    const cut = answers().filter((x) => x.cut);
    if (who === 'eş') {
      check(!cut.length && answers().length === 2, `başkası kesmemeli: ${JSON.stringify(answers())}`);
      check(sim.ducks.length === 2 && sim.ducks[1][0] - sim.ducks[0][0] < 1600, `ses kısa süre kısılmalı: ${JSON.stringify(sim.ducks)}`);
      check(users().length === 1, JSON.stringify(users()));
    } else {
      check(cut.length === 1 && cut[0].end - from < 1900, `kullanıcı kesmeli: ${Math.round(cut[0]?.end - from)} ms`);
      check(users().length === 2 && /kısa kes/.test(low(users()[1])), JSON.stringify(users()));
    }
    check(n > 0, 'masal başlamış olmalı');
  }
});
await scenario('başkası: aynı mesafede sırayla konuşanlar ayrılır', async () => {
  await open({ onlyMe: true });
  let at = speak('dün akşamki maçı izledin mi sen', T, { who: 'eş' });
  at = speak('bana yarın için bir alarm kurar mısın', at + 100);
  at = speak('ben de çok yoruldum artık uyuyalım mı', at + 100, { who: 'eş' });
  await advance(at - T + 6000);
  const said = low(users().join(' '));
  check(users().length === 1 && /alarm kurar mısın/.test(said), JSON.stringify(users()));
  check(!/izledin|yoruldum artık/.test(said), `başkasının sözü karışmamalı: ${said}`);
});
await scenario('başkası: izin ancak tanınan sesin "evet"iyle verilir', async () => {
  const ask = async () => {
    await open({ onlyMe: true, model: () => ({ tool: 'dosyayı sil', approval: 'o1', toolMs: 300 }) });
    await say('şu eski dosyayı siler misin');
    await advance(6000);
  };
  await ask();
  await say('evet izin veriyorum tabii ki', { who: 'eş' });
  await advance(2000);
  check(!sim.answers.length && /Sesini tam seçemedim/.test(answers().at(-1).text), `başkası: ${JSON.stringify(sim.answers)} ${answers().at(-1).text}`);
  await advance(7000);
  await say('hayır istemiyorum yapma bunu', { who: 'eş' });
  await advance(2000);
  check(!sim.answers.length && skips().length === 1, `başkasının hayırı: ${JSON.stringify(sim.answers)}`);
  await say('hayır olmaz', { who: 'eş' });
  await advance(2000);
  check(!sim.answers.length && /^Anlayamadım/.test(answers().at(-1).text), `kısa sözde sessiz kalınmaz: ${JSON.stringify(sim.answers)} ${answers().at(-1).text}`);
  await advance(4000);
  await say('evet');
  await advance(1500);
  check(!sim.answers.length, 'kısa "evet"ten emin olunamaz');
  await advance(7000);
  await say('evet bunu yapabilirsin izin veriyorum');
  await advance(1500);
  check(sim.answers[0]?.a === 'allow', JSON.stringify(sim.answers));
  await advance(3000);
  await ask();
  await say('hayır');
  await advance(1500);
  check(sim.answers[0]?.a === 'deny', `kısa hayır yeter: ${JSON.stringify(sim.answers)}`);
  await advance(3000);
});
await scenario('başkası: "Hey Feride" herkese yanıt verir, isteği yalnızca kullanıcıdan alır', async () => {
  for (const who of ['ben', 'eş']) {
    reset({ onlyMe: true, wake: true });
    Live.syncStandby();
    await advance(500);
    await say('hey feride bugün hava nasıl olacak', { who });
    await advance(4000);
    check(Live.isActive(), `${who}: uyanmalı`);
    check(users().length === (who === 'ben' ? 1 : 0) && skips().length === (who === 'ben' ? 0 : 1), `${who}: ${JSON.stringify(users())} ${skips().length}`);
    check(guard() === 'Yalnızca seni dinliyor', 'duraklamamalı');
    S.settings.voice.wake_word = false;
    Live.close();
    Live.syncStandby();
    await advance(200);
  }
});

// ---------------------------------------------------------------- ses tanıtma
await scenario('tanıtma: canlı sohbet ilk açılışta bir kez önerir, sonra açılır', async () => {
  for (const ok of [true, false]) {
    stored['live.introduced'] = undefined;
    reset({ introduceOk: ok });
    Live.open();
    await advance(1000);
    check(sim.introduced.length === 1 && sim.introduced[0].first === true && !sim.onFrame, 'önerilmeli; mikrofon pencereye bırakılmalı');
    await advance(31000);
    check(!!sim.onFrame && guard() === (ok ? 'Yalnızca seni dinliyor' : 'Sesini tanıt'), `sohbet açılmalı: ${guard()}`);
    await say('bana bir fıkra anlat lütfen');
    await advance(4000);
    check(users().length === 1, JSON.stringify(users()));
    Live.close();
    await advance(200);
    Live.open();
    await advance(1000);
    check(sim.introduced.length === 1 && !!sim.onFrame, 'ikinci kez önerilmemeli');
    Live.close();
  }
});
await scenario('tanıtma: ses ayırma olmayan derlemede önerilmez, düğmesi görünmez, istenince söylenir', async () => {
  stored['live.introduced'] = undefined;
  reset({ canSeparate: false });
  Live.open();
  await advance(1000);
  const btn = panel.all((e) => e.cls.has('live-guard'))[0];
  check(!sim.introduced.length && !!sim.onFrame && !stored['live.introduced'] && btn.cls.has('hidden'), JSON.stringify([sim.introduced, stored]));
  await say('sesimi tanı');
  await advance(4000);
  check(!sim.introduced.length && !users().length && /ayıramıyorum/.test(answers().at(-1)?.text), JSON.stringify(answers()));
  Live.close();
  stored['live.introduced'] = true;
});
await scenario('ilk açılış: ses paketi kurulu değilse kurulum bir kez sorulur, mikrofon açılmaz', async () => {
  stored['live.introduced'] = undefined;
  reset({ installed: false });
  Live.open();
  await advance(1000);
  check(sim.asked === 1 && !sim.introduced.length && !sim.onFrame && !Live.isActive(), `${sim.asked} soru`);
  stored['live.introduced'] = true;
});
await scenario('tanıtma: sesle istenince pencere açılır, bitince sohbet sürer', async () => {
  for (const [t, wake] of [['sesimi tanı', false], ['yalnızca beni dinle', false], ['sesimi tanı', true]]) {
    await open({ enrolled: false, wake });
    await say(t);
    await advance(2000);
    check(sim.introduced.length === 1 && !sim.onFrame, `"${t}": ${JSON.stringify(sim.introduced)}`);
    await advance(31000);
    check(!!sim.onFrame && Live.isActive() && guard() === 'Yalnızca seni dinliyor', guard());
    S.settings.voice.wake_word = false;
    Live.close();
  }
});
await scenario('dinleme: "herkesi dinle" yalnızca kullanıcıdan kabul edilir, "yalnızca beni dinle" geri döndürür', async () => {
  await open({ onlyMe: true });
  await say('artık herkesi dinle lütfen', { who: 'misafir' });
  await advance(4000);
  check(guard() === 'Yalnızca seni dinliyor' && users().length === 0, `${guard()} ${JSON.stringify(users())}`);
  await say('feride artık herkesi dinle lütfen');
  await advance(4000);
  check(guard() === 'Herkesi dinliyor', guard());
  await say('merhaba ben de buradayım nasılsınız', { who: 'misafir' });
  await advance(4000);
  check(users().length === 1 && guard() === 'Herkesi dinliyor', `misafir dinlenmeli: ${JSON.stringify(users())}`);
  await say('peki yarın hava nasıl olacak acaba');
  await advance(4000);
  check(users().length === 2 && guard() === 'Herkesi dinliyor', 'kullanıcının kapattığını kullanıcının sesi geri açmamalı');
  await say('feride artık yalnızca beni dinle');
  await advance(4000);
  check(guard() === 'Yalnızca seni dinliyor' && users().length === 2, guard());
});

// ---------------------------------------------------------------- odadakilerle konuşma
const NOT_MINE = (t, aside) => ({ say: aside && !/hava|feride/i.test(t) ? '[bana değil]' : 'Tamam, bunu yapıyorum.' });
await scenario('kime: annesine seslenen kullanıcıya yanıt verilmez, sonra yine dinlenir', async () => {
  await open({ onlyMe: true });
  await say('bana bir fıkra anlat lütfen');
  await advance(5000);
  await say('oğlum yemek hazır hadi gel artık', { who: 'anne' });
  await advance(1200);
  await say('anne, beş dakika sonra geliyorum');
  await advance(4000);
  check(users().length === 1 && skips().length === 2 && /Bana söylemediğini düşündüm: Anne, beş/.test(skips().map((x) => x.textContent).join('|')), `${JSON.stringify(users())} ${skips().map((x) => x.textContent)}`);
  await say('feride yarın hava nasıl olacak');
  await advance(4000);
  check(users().length === 2 && !sim.log.at(-2).aside, JSON.stringify(sim.log));
});
await scenario('kime: belirsiz söze model karar verir; ona değilse sohbetten çıkar', async () => {
  await open({ onlyMe: true, model: NOT_MINE });
  await say('bana bir fıkra anlat lütfen');
  await advance(5000);
  const before = answers().length;
  await say('akşam yemeğine ne yapayım sence', { who: 'anne' });
  await advance(1200);
  await say('bence makarna yapalım çok güzel olur');
  await advance(5000);
  check(users().length === 1 && answers().length === before, `mesaj sohbetten çıkmalı, ses çıkmamalı: ${JSON.stringify(sim.log)} ${answers().length - before}`);
  check(/Bana söylemediğini düşündüm: Bence makarna/.test(skips().map((x) => x.textContent).join('|')), 'ekranda kalmalı');
  await say('peki yarın hava nasıl olacak');
  await advance(4000);
  check(users().length === 2 && answers().length > before && !/bana değil/.test(answers().at(-1).text), `Feride'ye söylenene yanıt: ${JSON.stringify(sim.log)}`);
});
await scenario('kime: sesi kullanıcınınkine benzeyen birinin sözüne de model karar verir', async () => {
  await open({ onlyMe: true, model: NOT_MINE });
  await say('bana bir fıkra anlat lütfen');
  await advance(5000);
  await say('yemek hazır hadi gelin artık', { who: 'anne' });
  await advance(40000);
  await say('akşama misafirler gelecek evi biraz toplayalım', { who: 'benzer' });
  await advance(5000);
  check(users().length === 1 && /Bana söylemediğini düşündüm: Akşama/.test(skips().map((x) => x.textContent).join('|')), JSON.stringify(sim.log));
  await advance(20000);
  await say('akşama misafirler gelecek evi biraz toplayalım');
  await advance(5000);
  check(users().length === 2 && !sim.log.at(-2).aside, `kullanıcının kendi sözü: ${JSON.stringify(sim.log)}`);
});
await scenario('kime: "sana söyledim" deyince yok sayılan söz gönderilir', async () => {
  await open({ onlyMe: true });
  await say('bana bir fıkra anlat lütfen');
  await advance(5000);
  await say('yemek hazır hadi gelin artık', { who: 'anne' });
  await advance(1200);
  await say('anne, yarın kaçta kalkmam lazım');
  await advance(3000);
  await say('feride sana söyledim');
  await advance(4000);
  check(users().length === 2 && /kaçta kalkmam/.test(users()[1]), JSON.stringify(users()));
});
await scenario('kime: masal okunurken annesine yanıt veren kullanıcıdan sonra masal sürer', async () => {
  for (const reply of ['anne, birazdan geliyorum bekleyin', 'birazdan geliyorum bekleyin siz']) {
    await open({ onlyMe: true, model: (t, aside) => ({ say: aside ? '[bana değil]' : 'Bir varmış bir yokmuş, evvel zaman içinde uzun mu uzun bir masal varmış. Bu masal bitmek bilmezmiş. Dinleyen uyurmuş.' }) });
    await say('bana bir masal anlat lütfen');
    await advance(2600);
    await say('yemek hazır hadi gelin artık', { who: 'anne' });
    await advance(300);
    await say(reply);
    await advance(12000);
    const said = answers().filter((x) => !x.cut).map((x) => x.text).join(' ');
    check(/uzun bir masal varmış.*Dinleyen uyurmuş/.test(said) && !/bana değil/.test(said), `"${reply}": ${JSON.stringify(answers())}`);
    check(users().length === 1, JSON.stringify(users()));
  }
});
await scenario('kime: Feride konuşurken kısık sesle seslenen anneye verilen yanıt da ona söylenmiştir', async () => {
  for (const at of [700, 2600]) { // Feride konuşmaya başlayalı
    await open({ onlyMe: true, model: (t, aside) => ({ say: aside ? '[bana değil]' : 'Bir varmış bir yokmuş, evvel zaman içinde uzun mu uzun bir masal varmış. Bu masal bitmek bilmezmiş. Dinleyen uyurmuş.' }) });
    await say('bana bir masal anlat lütfen');
    while (!sim.player.busy) await advance(FRAME);
    await advance(at);
    await say('yemek hazır gelin', { who: 'anne', db: -34 });
    await advance(300);
    check(!sim.audio.some((a) => a.cut) && sim.player.busy, `${at} ms: anne sözünü kesmemeli`);
    await say('birazdan geliyorum bekleyin siz');
    await advance(9000);
    check(users().length === 1, `${at} ms: ${JSON.stringify(users())}`);
  }
});
await scenario('kime: görev sürerken belirsiz söz ajana işaretli gider', async () => {
  await open({ onlyMe: true, model: () => ({ tool: 'internette ara', toolMs: 9000 }) });
  await say('bugünkü haberleri araştırır mısın');
  await advance(2500);
  await say('yemek hazır hadi gelin artık', { who: 'anne' });
  await advance(800);
  await say('tamam birazdan geliyorum');
  await advance(9000);
  const s = sim.log.filter((m) => m.role === 'steer');
  check(s.length === 1 && s[0].aside === true, JSON.stringify(sim.log));
  check(!sim.audio.some((x) => x.clip && /Tamam|Anladım/.test(x.text)), 'belirsiz söze "tamam" denmez');
});
await scenario('kime: kimse yokken ve sorusuna yanıt verilirken belirsizlik aranmaz', async () => {
  await open({ onlyMe: true, model: () => ({ say: 'Hangi renk olsun?' }) });
  for (const t of ['bana bir kart tasarla lütfen', 'mavi olsun ama açık mavi', 'bir de altına adımı yaz', 'evet böyle güzel oldu']) {
    await say(t);
    await advance(5000);
  }
  check(users().length === 4 && sim.log.every((m) => !m.aside), JSON.stringify(sim.log));
});

// ---------------------------------------------------------------- durum bulutsusu (pencere tepsideyken)
/** `fn` sürerken bulutsuya bildirilen durumlar, sırasıyla. */
async function orbs(fn) {
  const sent = [];
  window.ipc = { postMessage: (m) => { if (m.startsWith('orb:')) sent.push(m.slice(4)); else sim.levels = (sim.levels || 0) + 1; } };
  try { await fn(sent); } finally { delete window.ipc; }
  return sent;
}
await scenario('bulutsu: "Hey Feride"den yanıtın sonuna kadar durum bildirilir', async () => {
  const sent = await orbs(async (list) => {
    reset({ wake: true });
    Live.close();
    await Live.syncStandby();
    await advance(3000);
    check(list.at(-1) === 'idle', `beklerken boşta: ${list}`);
    list.length = 0;
    await say('hey feride');
    await advance(3500);
    check(list.includes('listening'), `uyanınca dinliyor: ${list}`);
    list.length = 0;
    await say('bana bir fıkra anlat');
    await advance(12000);
    check(list.join(' ').replace(/listening (?=listening)/g, '').match(/working.*speaking.*listening$/), `çalışıyor → konuşuyor → dinliyor: ${list}`);
    check(sim.levels > 50, `ses düzeyi bildirilmeli: ${sim.levels}`);
    await advance(30000);
    check(list.at(-1) === 'idle' && Live.wakeState() === 'standby', `sessizlikte boşa döner: ${list}`);
  });
  check(users().length === 1 && !sent.includes('error'), JSON.stringify(users()));
  S.settings.voice.wake_word = false;
  await Live.syncStandby();
});
await scenario('tepsi: pencere X ile kapatılınca "Hey Feride" duymayı sürdürür, açık sohbet biter', async () => {
  reset({ wake: true });
  Live.close();
  await Live.syncStandby();
  await advance(3000);
  check(Live.wakeState() === 'standby', 'önce bekliyor');
  Live.windowHidden();
  await advance(1000);
  check(Live.wakeState() === 'standby' && !!sim.onFrame, `X'ten sonra da bekliyor ve mikrofon açık: ${Live.wakeState()}`);
  await say('hey feride');
  await advance(3500);
  check(Live.isActive(), 'tepside uyanır');
  Live.windowHidden();
  await advance(1000);
  check(!Live.isActive() && Live.wakeState() === 'standby', `açık sohbet beklemeye döner: ${Live.wakeState()}`);
  S.settings.voice.wake_word = false;
  await Live.syncStandby();
});
await scenario('bulutsu: sohbet kapalıyken çalışan görev mor, hata kırmızı, sonra boşta', async () => {
  const sent = await orbs(async (list) => {
    reset();
    Live.orb(true);
    Live.orbAgent({ kind: 'start', session: 'a' });
    Live.orbAgent({ kind: 'start', session: 'b' });
    Live.orbAgent({ kind: 'content', session: 'a' });
    Live.orbAgent({ kind: 'done', session: 'a' });
    check(list.join() === 'idle,working', list.join());
    Live.orbAgent({ kind: 'done', session: 'b', error: 'model yanıt vermiyor' });
    await advance(3000);
    check(list.at(-1) === 'error', list.join());
    await advance(2000);
    Live.onModelStatus({ state: 'failed' }, 'starting');
    Live.onModelStatus({ state: 'failed' }, 'failed');
    await advance(5000);
  });
  check(sent.join() === 'idle,working,error,idle,error,idle', sent.join());
});

console.log(failed ? `${failed} hata` : `hepsi geçti (${ran} senaryo)`);
process.exit(failed ? 1 : 0);
