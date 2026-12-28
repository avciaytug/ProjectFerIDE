// Ajan paneli: sohbet, araç kartları, onaylar, yapılacaklar, ses.
import { S, placementLabel, saveSettings } from '../app.js';
import { h, icon, toast, renderMarkdown, basename, store, confirmBox, copyText, fmtBytes, modal } from '../util.js';
import { Mic, encodeWav, bytesToB64 } from '../audio.js';
import * as Editor from './editor.js';
import * as Sessions from './sessions.js';
import * as Live from './live.js';
import * as Think from '../thinking.js';

let root;
let msgsEl;
let todosEl;
let titleEl;
let input;
let sendBtn;
let attachRow;
let session = store('session') || null;
let meta = null;
let running = false;
let attachments = []; // dataURL
let live = null; // canlı tur durumu
let checkpoints = [];
let dictation = null; // { mic, frames }
let footEl = null;
let lastUsage = null; // son turun toplam kullanımı
let modelCache = null;
// Uzun sohbetlerde önce yalnızca son kısım çizilir; eskiler yukarı kaydırınca gelir.
const PAGE = 80;
let firstRow = 0; // ekrandaki ilk kaydın sohbet dosyasındaki sırası
let earlierEl = null;
let earlierBusy = false;
let loadSeq = 0; // sohbet değişince artar: geç gelen eski yanıtlar yok sayılır
let stale = false; // olay kaçırıldı: tur bitince sohbet yeniden yüklenir
let amending = false; // geri alınan turun son olayı (`done`) bekleniyor (bkz. amendLast)

export const currentId = () => session;
/** Açık sohbette daha önce konuşuldu mu (yeni sohbette modelin işleyeceği bir geçmiş yok)? */
export const hasHistory = () => !!session && (meta?.turns || 0) > 1;

export function init(el) {
  root = el;
  root.innerHTML = '';
  titleEl = h('div', { class: 'title grow' }, 'Yeni sohbet');
  const head = h('div', { class: 'chat-head' },
    icon('sparkles'), titleEl,
    h('button', { class: 'icon-btn', title: 'Sohbet geçmişi', onclick: () => import('../app.js').then((a) => a.showSide('sessions')) }, icon('chat')),
    h('button', { class: 'icon-btn', title: 'Yeni sohbet (Ctrl+Shift+N)', onclick: newChat }, icon('plus')));
  msgsEl = h('div', { id: 'messages' });
  todosEl = h('div', { class: 'todos hidden' });
  input = h('textarea', { rows: 2, placeholder: 'Feride\'ye yaz… (Enter gönderir, Shift+Enter yeni satır, görsel yapıştırabilirsin)' });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); send(); }
  });
  input.addEventListener('input', () => { autosize(); if (input.value.length < 3) prepare(); });
  input.addEventListener('paste', (e) => {
    for (const item of e.clipboardData?.items || []) {
      if (item.type.startsWith('image/')) { e.preventDefault(); addImage(item.getAsFile()); }
    }
  });
  const fileIn = h('input', { type: 'file', accept: 'image/*', multiple: true, class: 'hidden' });
  fileIn.addEventListener('change', () => { for (const f of fileIn.files) addImage(f); fileIn.value = ''; });
  attachRow = h('div', { class: 'attach-row hidden' });
  sendBtn = h('button', { class: 'send-btn', title: 'Gönder', onclick: () => (running ? stop() : send()) }, icon('send'));
  const micBtn = h('button', { class: 'icon-btn mic', title: 'Sesle yaz: konuş, bitince tekrar bas (ses paketi gerekir)', onclick: () => toggleMic(micBtn) }, icon('mic'));
  const liveBtn = h('button', { class: 'live-start', title: 'Canlı sesli sohbet (Ctrl+Shift+V)', onclick: () => Live.open() }, icon('waves'), h('span', {}, 'Canlı'));
  footEl = h('div', { class: 'composer-foot' });
  const composer = h('div', { id: 'composer' },
    h('div', { class: 'chat-inner' },
      h('div', { class: 'composer-box', ondragover: (e) => e.preventDefault(), ondrop: onDrop },
        attachRow, input,
        h('div', { class: 'composer-tools' },
          h('button', { class: 'icon-btn', title: 'Görsel ekle', onclick: () => fileIn.click() }, icon('image')),
          micBtn, fileIn,
          h('span', { class: 'spacer' }),
          h('span', { class: 'muted tiny', id: 'composer-hint' }),
          liveBtn,
          sendBtn)),
      footEl));
  root.append(head, msgsEl, todosEl, composer);
  if (session) load(session); else renderEmpty();
  updateHint();
}

let prepared = { id: '', at: -1e9 };
/**
 * Sohbeti modele önceden hazırlatır (kullanıcı yazmaya başlayınca, model yüklenince, canlı sohbet açılınca), böylece yanıt
 * beklemeden başlar. Sohbet zaten modelin elindeyse FerIDE hiçbir şey yapmaz. `live`: canlı sohbet açık.
 */
export function prepare(live = false) {
  if (running || (!live && S.model?.state !== 'ready')) return;
  const now = performance.now();
  if (!live && prepared.id === session && now - prepared.at < 30000) return;
  prepared = { id: session, at: now };
  S.rpc.call('chat.prewarm', { session, live }).catch(() => {});
}

export function updateHint() {
  const el = document.getElementById('composer-hint');
  if (!el) return;
  const m = S.model;
  el.textContent = S.settings?.provider?.kind === 'openai' ? 'uzak model' : m?.state === 'ready' ? `${placementLabel(m.placement)} • ${ctxLabel(m)}` : '';
  renderFoot();
}

/** "128K", Otomatik bağlam büyütüldüyse "256K (oto)". */
export function ctxLabel(m) {
  const k = `${Math.round((m?.ctx || 0) / 1024)}K`;
  return m?.auto_ctx && m.base_ctx && m.ctx > m.base_ctx ? `${k} (oto)` : k;
}

// ---------------------------------------------------------------- alt çubuk: düşünme, model, kullanım
export function fmtTok(n) {
  if (n == null) return '–';
  if (n < 1000) return String(n);
  if (n < 10000) return `${(n / 1000).toFixed(1).replace('.', ',')}K`;
  return `${Math.round(n / 1000)}K`;
}

const fmtNum = (v, d = 1) => (v == null ? '–' : v.toFixed(d).replace('.', ','));

function usageTitle(u) {
  return [
    `Girdi (bağlam): ${u.input?.toLocaleString('tr-TR') ?? '–'} token${u.ctx ? ` / ${u.ctx.toLocaleString('tr-TR')}` : ''}`,
    u.steps > 1 ? `Bu turda işlenen toplam girdi: ${u.input_total?.toLocaleString('tr-TR')} token (${u.steps} model adımı)` : null,
    u.cached ? `Önbellekten gelen: ${u.cached.toLocaleString('tr-TR')} token` : null,
    `Çıktı: ${u.output?.toLocaleString('tr-TR') ?? '–'} token`,
    `Ortalama üretim hızı: ${fmtNum(u.tps)} token/sn`,
    u.prompt_tps ? `İstem işleme hızı: ${fmtNum(u.prompt_tps, 0)} token/sn` : null,
    u.gen_seconds ? `Üretim süresi: ${fmtNum(u.gen_seconds)} sn` : null,
  ].filter(Boolean).join('\n');
}

function statsEl(u, seconds, text) {
  if (!u) return null;
  // Hoparlör: yanıtı sesli okur (çalarken basılırsa susturur).
  const say = text && text.trim()
    ? h('button', { class: 'btn sm ghost speak-btn', title: 'Yanıtı sesli oku (okurken basınca susar)', onclick: (e) => { e.stopPropagation(); if (isSpeaking()) audioEl.pause(); else speak(text); } }, icon('volume'))
    : null;
  return h('div', { class: 'turn-stats', title: usageTitle(u) },
    h('span', {}, '↑ ', h('b', {}, fmtTok(u.input)), ' girdi'),
    h('span', {}, '↓ ', h('b', {}, fmtTok(u.output)), ' çıktı'),
    h('span', {}, icon('zap'), h('b', {}, fmtNum(u.tps)), ' token/sn'),
    seconds ? h('span', {}, `${fmtNum(seconds, seconds < 10 ? 1 : 0)} sn`) : null,
    say);
}

/** Alt çubuğu yeniden çizer (ör. düşünce seviyesi sesle değişince). */
export function refreshFoot() {
  renderFoot();
}

function renderFoot() {
  if (!footEl) return;
  footEl.innerHTML = '';
  // Düşünce seviyesi: aç/kapa değil, kademeli (Ayarlar > Model'de bütçe de seçilebilir).
  const level = Think.currentLevel(S.settings);
  const think = h('select', {
    class: `pill mode-pick think-pick ${level !== 'minimal' ? 'on' : ''}`,
    title: `Düşünce seviyesi: model yanıtlamadan önce ne kadar düşünsün. Yüksek seviye daha isabetli ama daha yavaştır.\nŞu an: ${Think.LEVELS.find((l) => l[0] === level)?.[2] || ''}\n\n${Think.HINTS}`,
    onchange: async (e) => {
      const v = e.target.value;
      await saveSettings(Think.levelPatch(v)).catch(() => {});
      toast(`Düşünce seviyesi: ${Think.levelLabel(v)}`);
      renderFoot();
    },
  }, Think.LEVELS.map(([v, l, d]) => h('option', { value: v, selected: v === level, title: d }, `Düşünce: ${l}`)));

  const remote = S.settings?.provider?.kind === 'openai';
  const st = S.model?.state || 'idle';
  const dot = remote ? 'ok' : { ready: 'ok', starting: 'warn', stopping: 'warn', failed: 'err' }[st] || '';
  let name;
  if (remote) name = S.settings.provider.model || 'Uzak model';
  else if (S.model?.model_name && st !== 'idle') name = S.model.model_name;
  else name = S.settings?.model?.selected ? basename(S.settings.model.selected).replace(/\.gguf$/i, '') : 'Model seç';
  const picker = h('button', { class: 'pill model-pick', title: 'Model seç', onclick: (e) => modelMenu(e.currentTarget) },
    h('span', { class: `dot ${dot}` }), h('span', { class: 'nowrap name' }, name),
    st === 'starting' && !remote ? h('span', { class: 'muted' }, 'yükleniyor…') : null, icon('chevD'));

  // [değer, etiket, açıklama] — açıklamalar (eskiden Ayarlar'daki "İzin modu" bölümündeydi) üzerine gelince görünür.
  const MODES = [
    ['plan', 'Plan (salt okunur)', 'İnceler, araştırır, plan sunar; hiçbir şeyi değiştirmez.'],
    ['ask', 'Her işlemde sor', 'Okuma dışındaki her işlem için onay ister.'],
    ['auto_edit', 'Düzenlemelere izin ver', 'Çalışma alanındaki dosya değişikliklerine izin verir; komutları sorar. (Önerilen)'],
    ['full_auto', 'Tam otonom', 'Hiçbir şey sorulmaz; yalnızca para harcatan işlemler (ödeme, satın alma), hesap silme ve kimlik numarası girişi her seferinde sorulur. Yıkıcı komutlar, FerIDE ayarları, sistem ve kimlik bilgisi klasörleri ile yerel ağ istekleri yine korunur.'],
  ];
  const curMode = S.settings?.agent?.permission_mode || 'auto_edit';
  const curDesc = MODES.find((m) => m[0] === curMode)?.[2] || '';
  const mode = h('select', {
    class: `pill mode-pick mode-${curMode}`,
    title: `İzin modu: ajanın neleri sormadan yapabileceği (görev sürerken de değiştirilebilir).\nŞu an: ${curDesc}\n\nHer modda geçerli korumalar: disk biçimlendirme, sistem klasörünü ya da gölge kopyaları silme gibi komutlar engellenir; ajan FerIDE'nin kendi ayar ve sır dosyalarını değiştiremez; .ssh/.aws gibi klasörlere yazma, başlangıç klasörleri ve yerel ağ adresleri her zaman onaya tabidir; ajanın değiştirdiği her dosyanın önceki hâli saklanır ve sohbetten geri alınabilir.`,
    onchange: async (e) => {
      const v = e.target.value;
      await saveSettings({ agent: { permission_mode: v } }).catch(() => {});
      toast(`İzin modu: ${MODES.find((m) => m[0] === v)?.[1] || v}`);
      renderFoot();
    },
  }, MODES.map(([v, l, d]) => h('option', { value: v, selected: v === curMode, title: d }, l)));

  footEl.append(think, picker, mode, h('span', { class: 'spacer' }));
  const u = lastUsage;
  if (u) {
    const pct = u.ctx && u.input ? Math.min(100, Math.round((u.input / u.ctx) * 100)) : null;
    footEl.append(h('span', { class: 'foot-stats', title: usageTitle(u) },
      h('span', {}, '↑', fmtTok(u.input)), h('span', {}, '↓', fmtTok(u.output)),
      u.tps ? h('span', {}, `${fmtNum(u.tps)} t/s`) : null,
      pct != null ? h('span', { class: 'ctxbar', title: `Bağlam doluluğu %${pct}` }, h('i', { style: { width: `${pct}%` } })) : null));
  }
}

async function modelMenu(anchor) {
  document.querySelectorAll('.menu').forEach((m) => m.remove());
  const menu = h('div', { class: 'menu model-menu' }, h('div', { class: 'status-line' }, icon('loader', 'spin'), 'Modeller yükleniyor…'));
  document.body.append(menu);
  const place = () => {
    const r = anchor.getBoundingClientRect();
    menu.style.left = `${Math.max(8, Math.min(r.left, innerWidth - menu.offsetWidth - 8))}px`;
    menu.style.bottom = `${innerHeight - r.top + 6}px`;
  };
  place();
  const off = (e) => {
    if (e.type === 'keydown' ? e.key === 'Escape' : !menu.contains(e.target) && !anchor.contains(e.target)) {
      menu.remove();
      document.removeEventListener('mousedown', off);
      document.removeEventListener('keydown', off);
    }
  };
  setTimeout(() => { document.addEventListener('mousedown', off); document.addEventListener('keydown', off); }, 0);
  try {
    modelCache = (await S.rpc.call('models.list')).models;
  } catch (e) { modelCache = modelCache || []; toast(e.message, 'err'); }
  if (!menu.isConnected) return;
  menu.innerHTML = '';
  const remote = S.settings?.provider?.kind === 'openai';
  const runningPath = S.model?.state !== 'idle' ? S.model?.model_path : null;
  const pick = async (m) => {
    menu.remove();
    if (running) { toast('Ajan çalışırken model değiştirilemez; önce durdurun.', 'warn'); return; }
    if (remote) await saveSettings({ provider: { kind: 'local' } }).catch(() => {});
    if (runningPath === m.path && S.model?.state === 'ready') return;
    try {
      await S.rpc.call('models.start', { model: m.path });
      toast(`${m.name} yükleniyor…`);
    } catch (e) { toast(e.message, 'err'); }
  };
  if (remote) {
    menu.append(h('div', { class: 'mi sel' }, h('span', { class: 'dot ok' }), h('div', { class: 'grow' }, h('div', {}, S.settings.provider.model || 'Uzak model'), h('div', { class: 'tiny muted' }, 'OpenAI uyumlu uç nokta'))));
    menu.append(h('div', { class: 'sep' }));
  }
  menu.append(h('div', { class: 'mh' }, 'Yerel modeller'));
  if (!modelCache.length) menu.append(h('div', { class: 'tiny muted', style: { padding: '6px 10px' } }, 'Henüz model yok.'));
  for (const m of modelCache) {
    const isRun = !remote && runningPath === m.path;
    const isSel = !remote && S.settings?.model?.selected === m.path;
    menu.append(h('div', { class: `mi ${isSel ? 'sel' : ''}`, title: m.path, onclick: () => pick(m) },
      h('span', { class: `dot ${isRun ? (S.model.state === 'ready' ? 'ok' : 'warn') : ''}` }),
      h('div', { class: 'grow', style: { minWidth: 0 } },
        h('div', { class: 'nowrap' }, m.name),
        h('div', { class: 'tiny muted' }, [fmtBytes(m.size_bytes), m.quant, m.mmproj ? 'görsel ✓' : null].filter(Boolean).join(' · '))),
      isSel ? icon('check') : null));
  }
  menu.append(h('div', { class: 'sep' }));
  if (!remote && (S.model?.state === 'ready' || S.model?.state === 'starting')) {
    menu.append(h('div', { class: 'mi', onclick: () => { menu.remove(); S.rpc.call('models.stop'); } }, icon('stop'), 'Modeli durdur (belleği boşalt)'));
  }
  menu.append(h('div', { class: 'mi', onclick: () => { menu.remove(); import('./models.js').then((x) => x.open()); } }, icon('cpu'), 'Model Merkezi…'));
  place();
}

function autosize() {
  input.style.height = 'auto';
  input.style.height = `${Math.min(260, input.scrollHeight)}px`;
}

/** Görsel ekler. Büyük görseller küçültülür: model zaten küçülterek görür; her adımda onlarca MB gönderilmesin. */
async function addImage(file) {
  if (!file) return;
  const MAX_SIDE = 2048;
  try {
    const bmp = await createImageBitmap(file);
    const k = Math.min(1, MAX_SIDE / Math.max(bmp.width, bmp.height));
    if (k < 1 || file.size > 1.5 * 1024 * 1024 || !/^image\/(png|jpeg|webp|gif)$/.test(file.type)) {
      const c = h('canvas', { width: Math.max(1, Math.round(bmp.width * k)), height: Math.max(1, Math.round(bmp.height * k)) });
      const g = c.getContext('2d');
      g.fillStyle = '#fff'; // saydam alanlar JPEG'de siyah olmasın
      g.fillRect(0, 0, c.width, c.height);
      g.imageSmoothingQuality = 'high';
      g.drawImage(bmp, 0, 0, c.width, c.height);
      attachments.push(c.toDataURL('image/jpeg', 0.92));
      renderAttachments();
      return;
    }
  } catch {
    // Tarayıcının açamadığı biçim: olduğu gibi gönderilir.
    if (file.size > 15 * 1024 * 1024) { toast('Görsel çok büyük (en fazla 15 MB).', 'warn'); return; }
  }
  const r = new FileReader();
  r.onload = () => { attachments.push(r.result); renderAttachments(); };
  r.readAsDataURL(file);
}

function onDrop(e) {
  e.preventDefault();
  for (const f of e.dataTransfer?.files || []) {
    if (f.type.startsWith('image/')) addImage(f);
  }
}

function renderAttachments() {
  attachRow.innerHTML = '';
  attachRow.classList.toggle('hidden', !attachments.length);
  attachments.forEach((src, i) => attachRow.append(h('div', { class: 'att' }, h('img', { src }), h('span', { class: 'x', onclick: () => { attachments.splice(i, 1); renderAttachments(); } }, '×'))));
}

export function focusComposer() { input?.focus(); }

export function mention(path) {
  const rel = S.info?.workspace && path.startsWith(S.info.workspace) ? path.slice(S.info.workspace.length + 1) : path;
  input.value += `${input.value && !input.value.endsWith(' ') ? ' ' : ''}\`${rel.replace(/\\/g, '/')}\` `;
  autosize();
  input.focus();
}

export const isRunning = () => running;
export function stopRun() { return stop(); }
/** Görev sürerken söylenen (canlı sohbet) ek talimat: ajan bir sonraki adımda görür. Görev yoksa `false`. */
export async function steerText(text, { aside = false } = {}) {
  if (!running || !session) return false;
  const note = steerEl(text, true);
  if (live) live.block.body.insertBefore(note, live.status);
  else msgsEl.append(note);
  scrollBottom(true);
  try {
    await S.rpc.call('chat.steer', { session, text, aside });
    return true;
  } catch {
    note.remove();
    return false;
  }
}
export function answerApproval(id, answer, via) {
  return S.rpc.call('chat.approve', { session, id, answer, via }).catch((e) => toast(e.message, 'err'));
}

function setRunning(r) {
  running = r;
  if (input) {
    input.dataset.ph ??= input.placeholder;
    input.placeholder = r ? 'Görev sürerken ek talimat yazabilirsiniz; ajan bir sonraki adımda dikkate alır (Enter)…' : input.dataset.ph;
  }
  sendBtn.classList.toggle('stop', r);
  sendBtn.title = r ? 'Durdur' : 'Gönder';
  sendBtn.innerHTML = '';
  sendBtn.append(icon(r ? 'stop' : 'send'));
}

function renderEmpty() {
  msgsEl.innerHTML = '';
  showEarlier(0);
  const ex = (t) => h('div', { class: 'card', style: { padding: '9px 12px' }, onclick: () => { input.value = t; autosize(); input.focus(); } }, h('p', { style: { color: 'var(--fg-2)' } }, t));
  msgsEl.append(h('div', { class: 'chat-inner' }, h('div', { style: { padding: '30px 6px 10px', textAlign: 'center' } },
    h('div', { class: 'hero-setup', style: { padding: '10px 0' } }, h('img', { class: 'logo', src: 'img/logo.svg', alt: '', style: { width: '48px', height: '48px', borderRadius: '11px' } })),
    h('h3', { style: { margin: '4px 0' } }, 'Merhaba, ben Feride.'),
    h('div', { class: 'muted small' }, 'Bu bilgisayarda, verilerin dışarı çıkmadan çalışırım. Ne yapalım?')),
    h('div', { class: 'col', style: { gap: '6px', marginTop: '12px' } },
      ex('Bu projenin yapısını incele ve kısa bir özet çıkar.'),
      ex('Çalışma alanındaki hataları bul ve düzelt; sonunda testleri çalıştır.'),
      ex('Masaüstündeki rapor.pdf dosyasını oku ve 5 maddede özetle.'),
      ex('Bugünün yapay zeka haberlerini araştır ve kaynaklarıyla özetle.'))));
  titleEl.textContent = 'Yeni sohbet';
  todosEl.classList.add('hidden');
}

export function newChat() {
  if (running) { toast('Önce çalışan görevi durdurun ya da bitmesini bekleyin.', 'warn'); }
  loadSeq++;
  amending = false;
  live = null;
  session = null;
  meta = null;
  checkpoints = [];
  store('session', null);
  renderEmpty();
  setRunning(false);
  input?.focus();
  Sessions.refresh();
}

export async function reloadCurrent() { if (session) load(session); }

/** Olay kaçırıldı (bağlantı yavaşladı): ekrandaki tur eksik olabilir. */
export function markStale() { stale = true; }

export async function load(id) {
  const seq = ++loadSeq;
  let data;
  try { data = await S.rpc.call('chat.load', { id, last: PAGE }); } catch (e) {
    if (seq === loadSeq) { toast(e.message, 'err'); newChat(); }
    return;
  }
  if (seq !== loadSeq) return; // bu arada başka bir sohbet açıldı
  session = id;
  store('session', id);
  meta = data.meta;
  checkpoints = data.checkpoints || [];
  stale = false;
  amending = false;
  titleEl.textContent = meta.title;
  msgsEl.innerHTML = '';
  live = null;
  const { frag, cards, usage } = buildMessages(data.messages, data.turn_base || 0);
  lastUsage = usage;
  if (data.messages.length) { showEarlier(data.first || 0); msgsEl.append(frag); } else renderEmpty();
  renderFoot();
  renderTodos(data.todos);
  setRunning(data.running);
  if (data.running) {
    live = newLiveBlock();
    live.status.append(icon('loader', 'spin'), 'Çalışıyor…');
    // Sohbet sonradan açıldı (ör. görevi Claude Code verdi): süren araç adımları canlı akışa bağlanır (bitince
    // işaretlenir), yanıt bekleyen onay kartları gösterilir.
    for (const [cid, c] of cards) { c.st.innerHTML = ''; c.st.append(icon('loader', 'spin')); live.cards.set(cid, c); }
    for (const a of data.approvals || []) showApproval(a);
  }
  Sessions.refresh();
  scrollBottom(true);
}

/** Ekrandan önceki mesajlar varsa listenin başına düğme koyar (yaklaşınca kendiliğinden yüklenir). */
function showEarlier(first) {
  firstRow = first;
  earlierEl?.remove();
  earlierEl = null;
  if (!first) return;
  earlierEl = h('button', { class: 'btn sm ghost earlier', onclick: loadEarlier }, icon('chat'), 'Önceki mesajları göster');
  msgsEl.prepend(earlierEl);
  earlierSeen.observe(earlierEl);
}
const earlierSeen = new IntersectionObserver((es) => { if (es.some((e) => e.isIntersecting && e.target === earlierEl)) loadEarlier(); });

async function loadEarlier() {
  if (earlierBusy || !earlierEl) return;
  earlierBusy = true;
  const seq = loadSeq;
  try {
    const d = await S.rpc.call('chat.load', { id: session, before: firstRow, last: PAGE });
    if (seq !== loadSeq || !earlierEl) return;
    const { frag } = buildMessages(d.messages, d.turn_base || 0);
    const [height, top] = [msgsEl.scrollHeight, msgsEl.scrollTop];
    // Tur ortadan bölünmüşse iki yarısı tek blokta birleşir.
    const next = earlierEl.nextElementSibling;
    const last = frag.lastElementChild;
    if (last?.classList.contains('assistant') && next?.classList.contains('assistant') && next !== live?.block.el) {
      last.lastElementChild.append(...next.lastElementChild.childNodes);
      next.remove();
    }
    earlierEl.after(frag);
    showEarlier(d.first || 0);
    msgsEl.scrollTop = top + (msgsEl.scrollHeight - height); // okunan yer yerinde kalsın
  } catch (e) { toast(e.message, 'err'); } finally { earlierBusy = false; }
}

// ---------------------------------------------------------------- geçmişi çiz
/** Kayıtları çizer. `turnNo`: bunlardan önceki tur sayısı. */
function buildMessages(messages, turnNo) {
  const frag = document.createDocumentFragment();
  let usage = null;
  let block = null;
  const cards = new Map();
  const inBlock = (el) => { if (block) block.body.append(el); else frag.append(el); };
  for (const m of messages) {
    if (m.role === 'compaction') {
      inBlock(compactionEl(m));
    } else if (m.role === 'note') {
      inBlock(noteEl(m.text));
    } else if (m.role === 'user' && m.auto) {
      inBlock(noteEl(AUTO_NOTE));
    } else if (m.role === 'user' && m.steer) {
      inBlock(steerEl(textOf(m.content), m.voice)); // görev sürerken yazılan ek talimat: yeni tur değil
    } else if (m.role === 'user') {
      turnNo += 1;
      block = null;
      frag.append(userBubble(m, turnNo));
    } else if (m.role === 'assistant') {
      if (!block) { block = assistantBlock(); frag.append(block.el); }
      if (m.reasoning) block.body.append(reasoningEl(m.reasoning));
      if (m.content) block.body.append(renderMarkdown(typeof m.content === 'string' ? m.content : ''));
      if (m.usage) { block.body.append(statsEl(m.usage, m.usage.seconds, typeof m.content === 'string' ? m.content : '')); usage = m.usage; }
      for (const tc of m.tool_calls || []) {
        let args = {};
        try { args = JSON.parse(tc.function.arguments || '{}'); } catch { /* */ }
        const [name, real] = realCall(tc.function.name, args);
        const c = toolCard(tc.id, name, summarize(name, real), false);
        cards.set(tc.id, c);
        block.body.append(c.el);
      }
    } else if (m.role === 'tool') {
      const c = cards.get(m.tool_call_id);
      if (c) { finishCard(c, isOkOutput(m.content), m.content, null); cards.delete(m.tool_call_id); }
    }
  }
  // cards: sonucu henüz kaydedilmemiş araç çağrıları (ajan çalışıyorsa sürüyorlar).
  return { frag, cards, usage };
}

const textOf = (c) => (Array.isArray(c) ? c.filter((p) => p.type === 'text').map((p) => p.text).join('\n') : c);

const steerEl = (text, voice) => h('div', { class: 'steer-note' }, h('b', {}, `Siz (${voice ? 'sesli, ' : ''}görev sürerken): `), text);

const AUTO_NOTE = 'Yanıt uzunluk sınırına takılıp yarıda kesildi; ajan kaldığı yerden devam etti.';

function noteEl(text) {
  return h('div', { class: 'status-line note' }, icon('info'), h('span', {}, text));
}

/** Bağlam sıkıştırma ayracı: geçmiş silinmez, model bundan sonra özeti ve son adımları görür. */
function compactionEl(c) {
  const what = c.kind === 'summary'
    ? 'Bağlam doldu; eski kısım bir çalışma özetiyle değiştirildi'
    : c.kind === 'quick'
      ? 'Uzun sohbet beklemeden açılsın diye eski kısmın yerine kısa bir dökümü geçti'
      : 'Bağlam doldu; eski araç çıktıları ve dosya içerikleri kısaltıldı';
  const nums = c.before && c.after ? ` (~${fmtTok(c.before)} → ~${fmtTok(c.after)} token)` : '';
  const end = c.kind === 'quick' ? 'Yazışmanın tamamı burada duruyor; Feride gerekince içinde arar.' : 'Görev kesintisiz sürdü.';
  return h('div', { class: 'compaction', title: 'Sohbet geçmişinin tamamı burada duruyor; model bundan sonra özeti ve son adımları görüyor. Görev durmadan devam etti.' },
    h('div', { class: 'line' }, icon('layers'), h('span', {}, `${what}${nums}. ${end}`)),
    c.summary ? h('details', {}, h('summary', {}, 'Özeti göster'), h('div', { class: 'sum' }, renderMarkdown(c.summary))) : null);
}

function isOkOutput(content) {
  const t = String(content || '');
  return !(t.startsWith('HATA') || t.startsWith('ENGELLENDİ') || t.startsWith('Kullanıcı bu işlemi reddetti') || /^çıkış kodu: (?!0\n)/.test(t));
}

function userBubble(m, turnNo) {
  const text = textOf(m.content);
  const imgs = [];
  if (Array.isArray(m.content)) {
    for (const p of m.content) {
      if (p.type === 'image_url') imgs.push(h('img', { src: p.image_url.url }));
      else if (p.type === 'image_ref') imgs.push(refImage(p));
    }
  }
  const foot = h('div', { class: 'turn-foot', style: { justifyContent: 'flex-end' } },
    h('button', { class: 'btn sm ghost', title: 'Kopyala', onclick: () => copyText(text) }, icon('copy')));
  const el = h('div', { class: 'msg user' }, h('div', { class: 'bubble' }, m.voice ? icon('mic', 'voice-mark') : null, text), imgs.length ? h('div', { class: 'imgs' }, imgs) : null, foot);
  el.dataset.turn = turnNo;
  addUndo(el);
  return el;
}

/** Bu mesajın turunda ajan dosya değiştirdiyse "Değişiklikleri geri al" düğmesi. */
function addUndo(bubble) {
  const turn = Number(bubble.dataset.turn);
  const cp = checkpoints.find((c) => c.turn === turn);
  if (!cp || bubble.querySelector('.undo-btn')) return;
  bubble.querySelector('.turn-foot').append(h('button', { class: 'btn sm ghost undo-btn', title: `Bu mesajdan sonra ajanın değiştirdiği ${cp.files.length}+ dosyayı geri al`, onclick: () => revert(turn) }, icon('undo'), 'Değişiklikleri geri al'));
}

/** Büyük görseller geçmişle birlikte gelmez; ekrana yaklaşınca ayrıca istenir. */
function refImage(ref) {
  const el = h('img', { class: 'lazy', alt: 'Görsel', decoding: 'async' });
  lazyRefs.set(el, { id: session, n: ref.n, part: ref.part });
  lazySeen.observe(el);
  return el;
}
const lazyRefs = new WeakMap();
const lazySeen = new IntersectionObserver((es) => {
  for (const { isIntersecting, target } of es) {
    if (!isIntersecting) continue;
    lazySeen.unobserve(target);
    S.rpc.call('chat.image', lazyRefs.get(target)).then((src) => { target.src = src; target.classList.remove('lazy'); })
      .catch(() => { target.alt = 'Görsel yüklenemedi'; });
  }
}, { rootMargin: '200px' });

async function revert(turn) {
  const files = checkpoints.filter((c) => c.turn >= turn).flatMap((c) => c.files);
  const list = [...new Set(files)].slice(0, 20).map((f) => `• ${f}`).join('\n');
  if (!(await confirmBox('Değişiklikleri geri al', `Ajanın bu mesajdan sonra yaptığı dosya değişiklikleri geri alınacak:\n\n${list}`, 'Geri al', true))) return;
  try {
    const restored = await S.rpc.call('chat.revert', { id: session, turn });
    toast(`${restored.length} dosya geri alındı.`, 'ok');
    for (const p of restored) Editor.reloadIfOpen(p);
    load(session);
  } catch (e) { toast(e.message, 'err'); }
}

function assistantBlock() {
  const body = h('div');
  const el = h('div', { class: 'msg assistant' }, h('div', { class: 'who' }, h('img', { class: 'logo', src: 'img/logo-small.svg', alt: '' }), 'Feride'), body);
  return { el, body };
}

function reasoningEl(text) {
  const body = h('div', { class: 'body' }, text);
  const d = h('details', { class: 'reasoning' }, h('summary', {}, icon('brain'), 'Düşünce'), body);
  return Object.assign(d, { bodyEl: body });
}

const TOOL_LABEL = {
  read_file: 'Dosya okundu', write_file: 'Dosya yazıldı', edit_file: 'Dosya düzenlendi', list_directory: 'Klasör listelendi', glob: 'Dosya arandı',
  grep: 'İçerik arandı', run_command: 'Komut', web_search: 'Web araması', fetch_url: 'Sayfa okundu', todo_write: 'Yapılacaklar', use_skill: 'Skill',
  remember: 'Hafızaya kaydedildi', recall: 'Hafıza', spawn_agent: 'Alt ajan', read_document: 'Belge okundu', edit_document: 'Belge', open_in_system: 'Açıldı',
  save_skill: 'Skill kaydedildi', process: 'Arka plan işlemi', browser: 'Tarayıcı', uzmana_danis: 'Uzman model',
};

/** `mcp` aracıyla yapılan çağrı, canlı görünümdeki gibi asıl aracın adı ve parametreleriyle gösterilir. */
function realCall(name, a) {
  if (name !== 'mcp' || !a?.tool) return [name, a];
  return [`mcp__${String(a.tool).replace(/^mcp__/, '').replace(/[/.:]/, '__')}`, a.arguments || {}];
}

function summarize(name, a) {
  switch (name) {
    case 'run_command': return `$ ${a.command || ''}`;
    case 'read_file': case 'write_file': case 'edit_file': case 'read_document': case 'list_directory': return a.path || '.';
    case 'glob': return a.pattern;
    case 'grep': return `/${a.pattern}/ ${a.include || ''}`;
    case 'web_search': return a.query;
    case 'fetch_url': return a.url;
    case 'use_skill': return a.name;
    case 'spawn_agent': return a.task;
    case 'uzmana_danis': return a.gorev;
    case 'edit_document': return a.output_path;
    case 'browser': return [a.action, a.url, a.ref != null ? `[${a.ref}]` : '', a.text ? `"${a.text}"` : '', a.key, a.value ? `→ ${a.value}` : '', a.message].filter(Boolean).join(' ');
    default: return name.startsWith('mcp__') ? JSON.stringify(a).slice(0, 160) : '';
  }
}

function toolCard(id, name, summary, isRunning, sub = false) {
  const st = h('span', { class: 'st' }, isRunning ? icon('loader', 'spin') : '');
  const pre = h('pre');
  const label = name.startsWith('mcp__') ? `MCP ${name.slice(5).replace('__', ' → ')}` : (TOOL_LABEL[name] || name);
  const el = h('div', { class: `tool ${sub ? 'sub' : ''}` },
    h('div', { class: 'th', onclick: () => el.classList.toggle('open') }, icon(iconFor(name)), h('b', {}, label), h('span', { class: 'sum', title: summary }, summary || ''), st),
    h('div', { class: 'tb' }, pre));
  return { id, el, st, pre, name };
}

function iconFor(n) {
  if (n === 'browser') return 'globe';
  if (n === 'run_command' || n === 'process') return 'terminal';
  if (n.includes('search') || n === 'grep' || n === 'glob') return 'search';
  if (n.includes('write') || n.includes('edit')) return 'edit';
  if (n === 'spawn_agent') return 'layers';
  if (n === 'uzmana_danis') return 'cpu';
  if (n === 'remember' || n === 'recall') return 'brain';
  if (n.startsWith('mcp__')) return 'plug';
  if (n === 'use_skill' || n === 'save_skill') return 'sparkles';
  return 'file';
}

function finishCard(c, ok, output, ui) {
  c.st.innerHTML = '';
  c.st.append(ok ? h('span', { class: 'badge ok' }, icon('check')) : h('span', { class: 'badge err' }, 'hata'));
  c.pre.innerHTML = '';
  if (ui?.diff) {
    c.pre.classList.add('diff');
    for (const line of ui.diff.split('\n')) {
      const cls = line.startsWith('+') && !line.startsWith('+++') ? 'add' : line.startsWith('-') && !line.startsWith('---') ? 'del' : line.startsWith('@@') ? 'hunk' : '';
      c.pre.append(cls ? h('span', { class: cls }, line) : `${line}\n`);
    }
    if (ui.path) c.pre.prepend(h('div', { style: { marginBottom: '6px' } }, h('a', { href: '#', onclick: (e) => { e.preventDefault(); Editor.openFile(ui.path); } }, `Aç: ${basename(ui.path)}`)));
  } else {
    c.pre.textContent = output || '';
  }
  // Tarayıcı ekran görüntüsü: kartın başında küçük önizleme.
  if (ui?.image) c.pre.before(shotEl(ui.image, 'tool-shot'));
  if (!ok) c.el.classList.add('open');
}

function shotEl(src, cls) {
  return h('img', { class: cls, src, alt: 'Ekran görüntüsü', title: 'Büyütmek için tıklayın',
    onclick: () => modal({ title: 'Tarayıcı', wide: true, body: h('img', { src, style: { maxWidth: '100%' } }), actions: [{ label: 'Kapat' }] }) });
}

// ---------------------------------------------------------------- canlı akış
function newLiveBlock() {
  const b = assistantBlock();
  const status = h('div', { class: 'status-line' });
  b.body.append(status);
  msgsEl.append(b.el);
  const stats = h('div', { class: 'turn-stats-slot' });
  b.el.append(stats);
  return { block: b, status, stats, textEl: null, text: '', reasoningEl: null, cards: new Map(), approvals: new Map(), renderTimer: null };
}

function liveText() {
  if (!live.textEl) {
    live.text = '';
    live.textEl = h('div');
    live.block.body.insertBefore(live.textEl, live.status);
  }
  return live.textEl;
}

function flushText() {
  if (!live?.textEl) return;
  const t0 = performance.now();
  live.textEl.replaceChildren(renderMarkdown(live.text));
  live.drawMs = performance.now() - t0;
}

/** Metni düğümün sonuna ekler (uzun düşüncede her sözcükte bütün metin yeniden yazılmasın). */
function appendText(el, text) {
  if (el.lastChild?.nodeType === Node.TEXT_NODE) el.lastChild.appendData(text);
  else el.append(text);
}

const nearBottom = () => msgsEl.scrollHeight - msgsEl.scrollTop - msgsEl.clientHeight < 160;

function scrollBottom(force) {
  if (force || nearBottom()) msgsEl.scrollTop = msgsEl.scrollHeight;
}

/** Sık gelen olaylarda (her sözcük) sayfa düzeni kare başına en çok bir kez hesaplanır. */
let scrollRaf = 0;
function scrollSoon() {
  if (!scrollRaf) scrollRaf = requestAnimationFrame(() => { scrollRaf = 0; scrollBottom(); });
}

export function onAgentEvent(ev) {
  // Ön ısıtma ilerlemesi yalnızca canlı sohbete gider (sohbet akışında yanıt balonu açmaz). Yeni sohbette oturum
  // henüz yok; ön ısıtmayı yalnızca canlı sohbet başlattığı için oturuma bakılmaz.
  if (ev.kind === 'prewarm') { Live.onAgentEvent(ev); return; }
  if (ev.kind === 'todos' && ev.session === session) renderTodos(ev.todos);
  if (ev.session !== session) { otherSessionEvent(ev); return; }
  if (amending) {
    if (ev.kind === 'done') { amending = false; live?.block.el.remove(); live = null; }
    Live.onAgentEvent(ev);
    return;
  }
  if (!live && ev.kind !== 'done') live = newLiveBlock();
  handleEvent(ev);
  Live.onAgentEvent(ev);
}

function handleEvent(ev) {
  switch (ev.kind) {
    case 'start':
      if (ev.title_needed) setTimeout(syncInfo, 300);
      live.status.innerHTML = '';
      live.status.append(icon('loader', 'spin'), 'Düşünüyor…');
      break;
    case 'status':
      live.status.innerHTML = '';
      live.status.append(icon('loader', 'spin'), ev.text);
      break;
    case 'reasoning':
      if (!live.reasoningEl) { live.reasoningEl = reasoningEl(''); live.block.body.insertBefore(live.reasoningEl, live.status); }
      appendText(live.reasoningEl.bodyEl, ev.text);
      live.status.innerHTML = '';
      live.status.append(icon('brain'), 'Düşünüyor…');
      break;
    case 'discard':
      // Model takılıp aynı şeyi tekrar tekrar yazdı; o yazı atıldı (ajan yeniden deniyor).
      clearTimeout(live.renderTimer);
      live.renderTimer = null;
      live.textEl?.remove();
      live.textEl = null;
      live.text = '';
      live.reasoningEl?.remove();
      live.reasoningEl = null;
      break;
    case 'content':
      liveText();
      live.text += ev.text;
      // Uzun yanıtta çizim yavaşlar: aralığı ona göre açılır, ekran ve mikrofon hep akıcı kalır.
      if (!live.renderTimer) {
        const l = live;
        l.renderTimer = setTimeout(() => {
          if (live !== l) return;
          l.renderTimer = null;
          const near = nearBottom();
          flushText();
          if (near) scrollBottom(true);
        }, Math.min(1500, Math.max(70, 8 * (l.drawMs || 0))));
      }
      live.status.innerHTML = '';
      break;
    case 'tool_start': {
      flushText();
      live.textEl = null;
      live.reasoningEl = null;
      const c = toolCard(ev.id, ev.name, ev.summary, true, ev.sub);
      live.cards.set(ev.id, c);
      live.block.body.insertBefore(c.el, live.status);
      live.status.innerHTML = '';
      live.status.append(icon('loader', 'spin'), `${TOOL_LABEL[ev.name] || ev.name}…`);
      // Ajan tarayıcıyı kullanıyorsa ne yaptığı görünsün.
      if (ev.name === 'browser' && !ev.sub) import('./browser.js').then((b) => b.ensureOpen());
      break;
    }
    case 'tool_end': {
      const c = live.cards.get(ev.id);
      if (c) finishCard(c, ev.ok, ev.output, ev.ui);
      if (ev.ui?.path) Editor.reloadIfOpen(ev.ui.path);
      live.status.innerHTML = '';
      live.status.append(icon('loader', 'spin'), 'Devam ediyor…');
      break;
    }
    case 'compacted':
    case 'note':
      flushText();
      live.textEl = null;
      live.reasoningEl = null;
      live.block.body.insertBefore(ev.kind === 'note' ? noteEl(ev.text) : compactionEl(ev.compaction), live.status);
      break;
    case 'approval':
      showApproval(ev);
      break;
    case 'usage':
      if (ev.turn) {
        lastUsage = ev.turn;
        live.stats.innerHTML = '';
        live.stats.append(statsEl(ev.turn));
        renderFoot();
      }
      break;
    case 'approval_resolved': {
      const a = live.approvals.get(ev.id);
      if (a) a.remove();
      break;
    }
    case 'done':
      finishLive(ev);
      break;
    default:
      break;
  }
  if (ev.kind !== 'content') scrollSoon(); // yanıt metninde çizimden sonra kaydırılır
}

/** Başlığı ve geri alma düğmelerini günceller (tur bitince; geçmiş yeniden yüklenmez, ekran donmaz). */
async function syncInfo() {
  const id = session;
  if (!id) return;
  try {
    const d = await S.rpc.call('chat.info', { id });
    if (session !== id) return;
    meta = d.meta;
    checkpoints = d.checkpoints || [];
    titleEl.textContent = meta.title;
    msgsEl.querySelectorAll('.msg.user').forEach(addUndo);
  } catch { /* sohbet silinmiş olabilir */ }
}

/** Dışarıdan başlatılan görevlerin bildirimi (sohbet açık değilse). */
const ORIGINS = {
  'claude-code': 'Claude Code FerIDE\'ye bir görev verdi.',
  telegram: 'Telegram\'dan bir görev geldi.',
  schedule: 'Zamanlanmış bir görev başladı.',
};

/** Açık olmayan bir sohbetteki olaylar: onay istekleri ve dışarıdan (ör. Claude Code) verilen görevler kullanıcıya
 *  bildirilir; bildirime tıklanınca o sohbet açılır. */
function otherSessionEvent(ev) {
  const open = () => { window.ipc?.postMessage('show'); window.focus(); load(ev.session); };
  const short = (t) => (t && t.length > 160 ? `${t.slice(0, 159)}…` : t || '');
  if (ev.kind === 'approval') {
    const title = ev.wait ? 'Başka bir sohbette ajan seni bekliyor' : 'Başka bir sohbette onay gerekiyor';
    toast(`${title}: ${short(ev.summary)}\nGörmek için tıklayın.`, 'warn', 20000, open);
    if ((S.hidden || document.hidden) && 'Notification' in window && Notification.permission === 'granted') {
      const n = new Notification(ev.wait ? 'FerIDE: ajan seni bekliyor' : 'FerIDE: onay gerekiyor', { body: short(ev.summary) });
      n.onclick = open;
    }
  } else if (ev.kind === 'start' && ORIGINS[ev.origin]) {
    toast(`${ORIGINS[ev.origin]} Görmek için tıklayın.`, '', 8000, open);
  }
}

function showApproval(ev) {
  // wait: ajan kullanıcının tarayıcıda bir işi yapmasını bekliyor (giriş, CAPTCHA, ödeme…) → "Devam et".
  // once: hassas işlem (ödeme, gönderme…) → "Bu sohbette hep izin ver" sunulmaz.
  const wait = !!ev.wait;
  const msgInput = h('input', { type: 'text', placeholder: wait ? 'Ajana not (isteğe bağlı)' : 'Reddederken not (isteğe bağlı): ör. "önce testleri çalıştır"', style: { width: '100%' } });
  const answer = (a) => S.rpc.call('chat.approve', { session, id: ev.id, answer: a, message: msgInput.value }).catch((e) => toast(e.message, 'err'));
  const acts = wait
    ? [h('button', { class: 'btn primary sm', onclick: () => answer('allow') }, icon('check'), 'Devam et'),
      h('button', { class: 'btn sm', onclick: () => import('./browser.js').then((b) => b.open()) }, icon('globe'), 'Tarayıcıyı göster'),
      h('button', { class: 'btn sm', title: 'Site hesap girişini engelliyorsa: tarayıcıyı aynı profille sıradan bir pencerede açar',
        onclick: () => S.rpc.call('browser.login', { url: '' }).then(() => toast('Giriş penceresi açıldı. Girişi yapıp pencereyi kapatın, sonra Devam et\'e basın.', 'ok', 8000)).catch((e) => toast(e.message, 'err')) },
      icon('login'), 'Hesaplarıma giriş yap'),
      h('button', { class: 'btn danger sm', onclick: () => answer('deny') }, 'Vazgeç')]
    : [h('button', { class: 'btn primary sm', onclick: () => answer('allow') }, icon('check'), 'İzin ver'),
      ev.once ? null : h('button', { class: 'btn sm', onclick: () => answer('session') }, 'Bu sohbette hep izin ver'),
      h('button', { class: 'btn danger sm', onclick: () => answer('deny') }, 'Reddet')];
  const el = h('div', { class: `approval ${wait ? 'wait' : ''} ${ev.once && !wait ? 'sensitive' : ''}` },
    h('div', { class: 'q' }, icon(wait ? 'hand' : 'shield'), wait ? 'Ajan seni bekliyor' : `Onay gerekiyor: ${ev.reason}`),
    h('div', { class: wait ? '' : 'mono small' }, ev.summary),
    ev.image ? shotEl(ev.image, 'approval-shot') : null,
    ev.preview ? diffPre(ev.preview) : null,
    h('div', { class: 'acts' }, acts),
    h('div', { style: { marginTop: '6px' } }, msgInput));
  live.approvals.set(ev.id, el);
  live.block.body.insertBefore(el, live.status);
  live.status.innerHTML = '';
  live.status.append(icon(wait ? 'hand' : 'shield'), wait ? 'Seni bekliyor' : 'Onayınız bekleniyor');
  if ((S.hidden || document.hidden) && 'Notification' in window && Notification.permission === 'granted') {
    new Notification(wait ? 'FerIDE: ajan seni bekliyor' : 'FerIDE: onay gerekiyor', { body: ev.summary });
  }
}

function diffPre(text) {
  const pre = h('pre', { class: 'diff' });
  for (const line of text.split('\n')) {
    const cls = line.startsWith('+') && !line.startsWith('+++') ? 'add' : line.startsWith('-') && !line.startsWith('---') ? 'del' : line.startsWith('@@') ? 'hunk' : '';
    pre.append(cls ? h('span', { class: cls }, line) : `${line}\n`);
  }
  return pre;
}

async function finishLive(ev) {
  setRunning(false);
  // Canlı sohbette geç kalan sesli talimat canlı sohbet tarafından yeni mesaj olarak gönderilir.
  if (ev.unsent?.length && input && !Live.isActive()) {
    input.value = [ev.unsent.join('\n'), input.value].filter(Boolean).join('\n');
    autosize();
    toast('Görev, ek talimatınız ajana ulaşmadan bitti; mesajınız kutuya geri kondu. Göndermek için Enter\'a basın.');
  }
  const reasons = { cancelled: 'Durduruldu.', max_steps: 'En fazla adım sayısına ulaşıldı. "Devam et" yazarak sürdürebilirsiniz.', loop: 'Ajan aynı işlemleri sonuç alamadan tekrarlayıp döngüye girdiği için durduruldu. Ne yapmasını istediğinizi yazarak yönlendirebilirsiniz.', repetition: 'Model takılıp aynı şeyi tekrar tekrar yazmaya başladığı için durduruldu (iki kez yeniden denendi). "Devam et" yazarak yeniden deneyebilirsiniz; sürerse başka bir model seçin.', length: 'Yanıt uzunluk sınırına ulaştı; "devam et" yazın.' };
  if (live) {
    clearTimeout(live.renderTimer);
    flushText();
    live.status.remove();
    for (const a of live.approvals.values()) a.remove();
    if (ev.usage) { lastUsage = ev.usage; live.stats.innerHTML = ''; live.stats.append(statsEl(ev.usage, ev.seconds, live.text)); renderFoot(); }
    if (ev.error) live.block.body.append(h('div', { class: 'error-box' }, ev.error));
    else if (reasons[ev.reason]) live.block.body.append(h('div', { class: 'status-line' }, icon('info'), reasons[ev.reason]));
    const finalText = live.text;
    live = null;
    if (S.settings?.voice?.auto_speak && finalText && !ev.error && !Live.isActive()) speak(finalText);
  }
  if (stale && !ev.error) setTimeout(() => { if (!running) reloadCurrent(); }, 150);
  else setTimeout(syncInfo, 150);
  if ((S.hidden || document.hidden) && 'Notification' in window && Notification.permission === 'granted') new Notification('FerIDE', { body: ev.error ? 'Görev hatayla bitti.' : 'Görev tamamlandı.' });
}

async function send() {
  const text = input.value.trim();
  if (!text) return;
  if (running) return steer(text);
  const images = attachments.slice();
  input.value = '';
  attachments = [];
  renderAttachments();
  autosize();
  if (!(await submit(text, images, false)) && !input.value) {
    // Gönderilemediyse yazılanı geri koy.
    input.value = text;
    attachments = images;
    renderAttachments();
    autosize();
  }
}

/** Görev sürerken yazılan ek talimat: ajan bir sonraki adımda görür (Skydive gibi araya girip yönlendirme). */
async function steer(text) {
  input.value = '';
  autosize();
  const note = steerEl(text, false);
  if (live) live.block.body.insertBefore(note, live.status);
  else msgsEl.append(note);
  scrollBottom(true);
  try {
    await S.rpc.call('chat.steer', { session, text });
  } catch (e) {
    note.remove();
    input.value = text;
    autosize();
    toast(e.message, 'err');
  }
}

/**
 * Canlı sesli sohbetten gelen metni gönderir. `amend`: metin, bu numaralı son turun mesajının yerine geçer. `aside`: söz
 * odadaki başka birine söylenmiş olabilir. Dönüş: başlayan turun numarası; gönderilemediyse `false`.
 */
export async function sendText(text, { voice = false, amend = 0, aside = false } = {}) {
  if (amend) return amendLast(text, amend, aside);
  if (running) return false;
  return submit(text, [], voice, aside);
}

const turnBubble = (turn) => [...msgsEl.querySelectorAll('.msg.user')].reverse().find((b) => Number(b.dataset.turn) === turn);
/** `el`den sonra gelenleri kaldırır (süren turun bloğu kalır). */
function removeAfter(el) {
  for (let n = el.nextElementSibling; n;) { const next = n.nextElementSibling; if (n !== live?.block.el) n.remove(); n = next; }
}
/** Mesaj geri alınamadı (araç çalışmaya başlamış): süren tur ekranda sürer. */
function keepTurn(was) {
  const going = was && amending;
  amending = false;
  setRunning(going);
  if (going) stale = true; else if (was) reloadCurrent(); // bu arada gelen olaylar ekrana işlenmedi
}

/** Son sesli mesaj Feride'ye söylenmemiş: mesaj ve yanıtı sohbetten çıkar. Dönüş: çıktı mı. */
export async function withdrawLast(turn) {
  const old = turnBubble(turn);
  if (!session || !old) return false;
  const was = running;
  const sid = session;
  amending = running;
  const r = await S.rpc.call('chat.withdraw', { session, turn }).catch(() => null);
  if (session !== sid) return !!r?.gone; // bu arada başka bir sohbet açıldı
  if (!r?.gone) { keepTurn(was); return false; }
  if (amending) live = null; // turun `done` olayı birazdan gelecek
  removeAfter(old);
  old.remove();
  setRunning(false);
  if (r.empty) newChat(); // o mesajla açılan sohbet boş kaldı ve silindi
  return true;
}

/** Kullanıcı, yanıtını duymadan sesli mesajını sürdürdü: mesaj ve hazırlanan yanıt yerini iki parçanın birleşimine bırakır. */
async function amendLast(text, turn, aside) {
  const old = turnBubble(turn);
  if (!session || !old) return false;
  const was = running;
  const sid = session;
  amending = running;
  setRunning(true);
  let r;
  try { r = await S.rpc.call('chat.send', { session, text, images: [], voice: true, amend: turn, aside }); } catch (e) { toast(e.message, 'err'); }
  if (session !== sid) return r?.turn || false; // bu arada başka bir sohbet açıldı
  if (!r || r.busy) { keepTurn(was); return false; } // söz ek talimat olarak verilir
  if (amending) live = null; // eski turun bloğu; yenisi `start` olayıyla açılır
  const bubble = userBubble({ content: text, voice: true }, r.turn);
  if (r.amended) {
    old.replaceWith(bubble);
    removeAfter(bubble);
  } else if (live) live.block.el.before(bubble);
  else msgsEl.append(bubble);
  scrollBottom(true);
  return r.turn;
}

async function submit(text, images, voice, aside = false) {
  if (S.settings?.provider?.kind !== 'openai' && S.model?.state !== 'ready' && S.model?.state !== 'starting' && !S.settings?.model?.selected) {
    toast('Önce Model Merkezi\'nden bir model seçin.', 'warn');
    import('./models.js').then((m) => m.open());
    return false;
  }
  if ('Notification' in window && Notification.permission === 'default') Notification.requestPermission().catch(() => {});
  if (!session) { msgsEl.innerHTML = ''; showEarlier(0); }
  const content = images.length ? [{ type: 'text', text }, ...images.map((u) => ({ type: 'image_url', image_url: { url: u } }))] : text;
  const bubble = userBubble({ content, voice }, 0);
  msgsEl.append(bubble);
  setRunning(true);
  live = newLiveBlock();
  live.status.append(icon('loader', 'spin'), 'Gönderiliyor…');
  scrollBottom(true);
  try {
    const r = await S.rpc.call('chat.send', { session, text, images, voice, aside });
    bubble.dataset.turn = r.turn;
    if (!session) { session = r.session; store('session', session); Sessions.refresh(); }
    return r.turn;
  } catch (e) {
    setRunning(false);
    if (live) { live.status.remove(); live.block.body.append(h('div', { class: 'error-box' }, e.message)); live = null; }
    return false;
  }
}

async function stop() {
  if (session) await S.rpc.call('chat.stop', { session }).catch(() => {});
}

function renderTodos(todos) {
  todosEl.innerHTML = '';
  if (!todos?.length) { todosEl.classList.add('hidden'); return; }
  todosEl.classList.remove('hidden');
  const done = todos.filter((t) => t.status === 'completed').length;
  const list = h('ul', {}, todos.map((t) => h('li', { class: t.status }, t.status === 'completed' ? icon('check') : t.status === 'in_progress' ? icon('loader', 'spin') : h('span', { style: { width: '16px', display: 'inline-block' } }, '○'), t.content)));
  const collapsed = store('todos.collapsed');
  if (collapsed) list.classList.add('hidden');
  todosEl.append(h('div', { class: 'th', onclick: () => { list.classList.toggle('hidden'); store('todos.collapsed', list.classList.contains('hidden')); } }, icon('check'), `Yapılacaklar ${done}/${todos.length}`), list);
}

// ---------------------------------------------------------------- ses
async function toggleMic(btn) {
  if (dictation) {
    const { mic, frames } = dictation;
    dictation = null;
    btn.classList.remove('rec');
    const rate = mic.rate;
    mic.stop();
    if (frames.length * 1024 < rate * 0.3) return; // çok kısa
    toast('Konuşma yazıya çevriliyor…', '', 2000);
    try {
      // 16 kHz mono WAV: STT sunucusu ffmpeg olmadan da çözer.
      // Sesle yazmada beklemek sorun değil: en doğru model.
      const text = await S.rpc.call('voice.transcribe', { audio: bytesToB64(encodeWav(frames, rate)), mime: 'audio/wav', quality: 'accurate' });
      if (text) input.value += (input.value && !input.value.endsWith(' ') ? ' ' : '') + text;
      autosize();
      input.focus();
    } catch (e) { toast(e.message, 'err', 8000); }
    return;
  }
  const mic = new Mic();
  const frames = [];
  try {
    await mic.start((f) => { if (frames.length < 60 * 50) frames.push(f); });
  } catch (e) { toast(`Mikrofona erişilemedi: ${e.message}`, 'err'); return; }
  dictation = { mic, frames };
  btn.classList.add('rec');
  S.rpc.call('voice.warmup').catch(() => {}); // kayıt sürerken STT'yi ısıt
}

let audioEl = null;
/** Yanıt sesli okunuyor mu ("Hey Feride" dinleyicisi Feride'nin kendi sesini uyandırma saymasın). */
export const isSpeaking = () => !!audioEl && !audioEl.paused && !audioEl.ended;
export async function speak(text) {
  try {
    const clean = text.replace(/```[\s\S]*?```/g, ' kod bloğu ').replace(/\[sesli\]\s*/gi, '').replace(/[#*_`>|]/g, '').slice(0, 3000);
    const b64 = await S.rpc.call('voice.speak', { text: clean });
    audioEl?.pause();
    audioEl = new Audio(`data:audio/wav;base64,${b64}`);
    audioEl.play();
  } catch (e) { toast(`Sesli yanıt: ${e.message}`, 'warn'); }
}

