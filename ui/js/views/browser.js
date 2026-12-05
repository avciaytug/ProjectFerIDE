// Tarayıcı paneli. İki motor:
// - Gömülü (Windows masaüstü penceresinde varsayılan): sekmeler FerIDE penceresinin içinde gerçek tarayıcı
//   görünümleridir. Bu panel yalnızca yerini bildirir (`browser.layout`); görünüm tam bu alana yerleşir ve kullanıcı
//   sayfayı doğrudan kullanır. Görünüm yerel bir pencere olduğundan HTML diyalogları ve menüleri onun altında kalırdı:
//   bunlar açıkken görünüm gizlenir.
// - Chrome (ayrı pencere): gerçek tarayıcının canlı görüntüsü gösterilir, fare ve klavye girdisi ona iletilir.
// "Kontrolü al" ajanı bekletir.
import { S } from '../app.js';
import { h, icon, toast } from '../util.js';
import * as Editor from './editor.js';

let root = null;
let st = null;
let frame = { w: 0, h: 0 };
let img = null;
let urlIn = null;
let bar = null;
let waitEl = null;
let overlay = null;
let stage = null;
let waitCard = null;
let unsubs = [];
let visible = false;

export function open() {
  const t = Editor.openPage('page:browser', 'Tarayıcı', 'globe', render);
  if (!t.onShow) {
    t.onShow = () => setVisible(true);
    t.onHide = () => setVisible(false);
    t.onClose = () => {
      setVisible(false);
      unsubs.forEach((u) => u());
      unsubs = [];
      root = null;
      sendLayout(true);
    };
  }
  setVisible(true);
  return t;
}

/** Ajan tarayıcıyı kullanmaya başlayınca paneli aç (zaten açıksa dokunma). */
export function ensureOpen() {
  if (!root?.isConnected) open();
}

function setVisible(on) {
  visible = on;
  if (root) S.rpc.call('browser.view', { on }).catch(() => {});
  queueLayout();
}

/** Gömülü motor mu? (Açık değilse ayarlara ve pencereye göre hangisinin açılacağı.) */
function embedded() {
  if (!st) return false;
  if (st.engine) return st.engine === 'embedded';
  return !!st.embedded_available && S.settings?.browser?.engine !== 'chrome';
}

const call = (m, p) => S.rpc.call(m, p).catch((e) => { toast(e.message, 'err', 6000); throw e; });
const nav = (action) => call('browser.nav', { action }).catch(() => {});

function login() {
  if (embedded()) {
    call('browser.login', { url: '' }).catch(() => {});
    toast('Hesaplarınıza bu paneldeki sayfada doğrudan girin; oturumlar FerIDE\'nin tarayıcısında kalır. Google, uygulama içi tarayıcılarda girişe izin vermiyor: Google hesabı gereken işler için Ayarlar → Tarayıcı\'dan "Ayrı pencerede (Chrome/Edge)" motorunu seçin.', 'ok', 12000);
    return;
  }
  call('browser.login', { url: '' }).then(() => toast('Giriş penceresi açıldı. Hesaplarınıza girin, sonra o pencereyi kapatın ya da "Girişi bitirdim"e basın.', 'ok', 8000)).catch(() => {});
}

function go() {
  const u = urlIn.value.trim();
  if (u) call('browser.open', { url: u }).catch(() => {});
}

// ---------------------------------------------------------------- gömülü görünümün yeri
let layoutQueued = false;
let lastLayout = '';

/** Üstte bir diyalog ya da menü var mı? (Yerel görünüm onları örterdi.) */
function covered() {
  return !!document.querySelector('.modal-back, .menu');
}

function queueLayout() {
  if (layoutQueued) return;
  layoutQueued = true;
  // requestAnimationFrame değil: pencere arkada kalınca (ör. başka bir pencere üstündeyken) durur.
  setTimeout(() => { layoutQueued = false; sendLayout(false); }, 30);
}

function sendLayout(forceHidden) {
  if (!st?.embedded_available) return;
  let msg = { hidden: true };
  if (!forceHidden && visible && stage?.isConnected && embedded() && st.state === 'ready' && !covered()) {
    const r = stage.getBoundingClientRect();
    const pad = 4; // çerçeve (ajan çalışırken vurgulanır) görünür kalsın
    if (r.width > 20 && r.height > 20) msg = { x: r.left + pad, y: r.top + pad, w: r.width - 2 * pad, h: r.height - 2 * pad };
  }
  const key = JSON.stringify(msg);
  if (key === lastLayout) return;
  lastLayout = key;
  S.rpc.call('browser.layout', msg).catch(() => {});
}

// Diyalog/menü açılıp kapanınca, pencere boyutu değişince görünümün yerini yenile.
new MutationObserver(() => queueLayout()).observe(document.body, { childList: true });
addEventListener('resize', () => queueLayout());

async function render(el) {
  root = el;
  el.innerHTML = '';
  el.classList.add('browser-page');
  unsubs.forEach((u) => u());
  unsubs = [
    S.rpc.on('browser.status', (s) => { st = s; renderBar(); queueLayout(); }),
    S.rpc.on('browser.frame', (f) => onFrame(f)),
    S.rpc.on('agent', (ev) => {
      if (ev.kind === 'approval' && ev.wait) waitCard = ev;
      else if ((ev.kind === 'approval_resolved' && waitCard?.id === ev.id) || ev.kind === 'done') waitCard = null;
      else return;
      renderWait();
      queueLayout();
    }),
  ];
  urlIn = h('input', {
    type: 'text', class: 'grow', placeholder: 'Adres ya da arama', spellcheck: 'false',
    onkeydown: (e) => { e.stopPropagation(); if (e.key === 'Enter') go(); },
  });
  bar = h('div', { class: 'bbar' });
  waitEl = h('div', { class: 'bwait hidden' });
  img = h('img', { class: 'bshot', draggable: 'false', alt: '' });
  overlay = h('div', { class: 'boverlay' });
  stage = h('div', { class: 'bstage', tabindex: '0' }, img, overlay);
  new ResizeObserver(() => queueLayout()).observe(stage);
  wireInput();
  el.append(
    h('div', { class: 'btop' },
      h('button', { class: 'icon-btn', title: 'Geri', onclick: () => nav('back') }, icon('arrowL')),
      h('button', { class: 'icon-btn', title: 'İleri', onclick: () => nav('forward') }, icon('arrowR')),
      h('button', { class: 'icon-btn', title: 'Yenile', onclick: () => nav('reload') }, icon('refresh')),
      urlIn,
      h('button', { class: 'btn sm', onclick: go }, 'Git')),
    bar, waitEl, stage);
  st = await S.rpc.call('browser.status').catch(() => null);
  renderBar();
  renderWait();
  if (visible) S.rpc.call('browser.view', { on: true }).catch(() => {});
  queueLayout();
}

function renderBar() {
  if (!bar || !st) return;
  bar.innerHTML = '';
  const ready = st.state === 'ready';
  const emb = embedded();
  const active = (st.tabs || []).find((t) => t.active);
  if (active && document.activeElement !== urlIn) urlIn.value = active.url === 'about:blank' ? '' : active.url;
  if (ready) {
    for (const t of st.tabs || []) {
      bar.append(h('span', { class: `btab ${t.active ? 'active' : ''}`, title: t.url, onclick: () => call('browser.switch', { id: t.id }).catch(() => {}) },
        h('span', { class: 'nowrap' }, t.title || t.url || 'Yeni sekme'),
        h('button', { class: 'icon-btn', title: 'Sekmeyi kapat', onclick: (e) => { e.stopPropagation(); call('browser.close_tab', { id: t.id }).catch(() => {}); } }, icon('x'))));
    }
  }
  bar.append(h('span', { class: 'spacer' }));
  if (st.agent) bar.append(h('span', { class: 'badge accent nowrap', style: { maxWidth: '360px' }, title: st.agent }, icon('sparkles'), st.agent));
  if (ready) {
    bar.append(h('button', { class: `btn sm ${st.user_control ? 'primary' : ''}`, title: st.user_control ? 'Ajan devam edebilsin' : 'Ajanı beklet; tarayıcıyı siz kullanın', onclick: () => call('browser.control', { user: !st.user_control }).catch(() => {}) },
      icon('hand'), st.user_control ? 'Ajana bırak' : 'Kontrolü al'));
    if (!emb) bar.append(h('button', { class: 'btn sm ghost', title: 'Gerçek tarayıcı penceresini öne getir', onclick: () => call('browser.front').catch(() => {}) }, icon('external'), 'Pencere'));
  }
  if (st.state !== 'login') {
    bar.append(h('button', {
      class: 'btn sm ghost',
      title: emb ? 'Hesaplarınıza bu panelde girin (Google için Ayarlar → Tarayıcı → ayrı pencere)' : 'Hesaplarınıza (Google vb.) sıradan bir pencerede girin',
      onclick: login,
    }, icon('login'), 'Hesaplarıma giriş yap'));
  }
  if (ready) bar.append(h('button', { class: 'icon-btn', title: 'Tarayıcıyı kapat (oturumlar kalır)', onclick: () => call('browser.close').catch(() => {}) }, icon('power')));
  stage.classList.toggle('agent', !!st.agent);
  stage.classList.toggle('embedded', emb);
  stage.title = emb ? '' : 'Tıklayıp yazabilirsiniz; girdiniz tarayıcıya gider';
  renderOverlay();
}

function renderOverlay() {
  overlay.innerHTML = '';
  const ready = st?.state === 'ready';
  const emb = embedded();
  if (emb) img.removeAttribute('src');
  // Gömülü motorda açık bir sekme varsa görünüm bu alanı kaplar; kaplamıyorsa (sekme yok) yönlendirme gösterilir.
  overlay.classList.toggle('hidden', ready && (emb ? (st.tabs || []).length > 0 : !!img.getAttribute('src')));
  if (ready) {
    if (emb) overlay.append(h('div', { class: 'muted' }, icon('globe'), ' Adres çubuğuna bir adres ya da aranacak bir şey yazın.'));
    else overlay.append(h('div', { class: 'muted' }, icon('loader', 'spin'), ' Görüntü bekleniyor…'));
    return;
  }
  if (st?.state === 'starting') {
    overlay.append(h('div', {}, icon('loader', 'spin'), ` ${st.name || 'Tarayıcı'} açılıyor…`));
    return;
  }
  if (st?.state === 'login') {
    overlay.append(h('div', { class: 'col', style: { maxWidth: '520px', alignItems: 'center' } },
      icon('login'),
      h('h3', { style: { margin: '4px 0' } }, 'Giriş penceresi açık'),
      h('div', {}, `${st.name || 'Tarayıcı'} ayrı bir pencerede, uzaktan kontrol olmadan açıldı. Hesaplarınıza orada girin (şifre ve iki adımlı doğrulama sizde kalır), sonra o pencereyi kapatın. Oturumlar FerIDE profilinde kalır; ajan tarayıcıyı ondan sonra kullanabilir.`),
      h('button', { class: 'btn primary', style: { marginTop: '10px' }, title: 'Giriş penceresi hâlâ açıksa FerIDE onu kapatır', onclick: () => call('browser.login_done').catch(() => {}) }, icon('check'), 'Girişi bitirdim')));
    return;
  }
  overlay.append(h('div', { class: 'col', style: { maxWidth: '560px', alignItems: 'center' } },
    icon('globe'),
    h('h3', { style: { margin: '4px 0' } }, 'Tarayıcı kapalı'),
    h('div', {}, emb
      ? 'Tarayıcı FerIDE\'nin içinde, bu panelde açılır; ajan gerektiğinde kendisi açar. Kişisel tarayıcınız etkilenmez.'
      : 'Ajan gerektiğinde tarayıcıyı kendisi açar. FerIDE\'ye ayrılmış bir profil kullanılır; kişisel tarayıcınız etkilenmez.'),
    st?.error ? h('div', { class: 'error-box' }, st.error) : null,
    h('div', { class: 'row', style: { marginTop: '8px', flexWrap: 'wrap', justifyContent: 'center' } },
      h('button', { class: 'btn primary', onclick: () => call('browser.start').catch(() => {}) }, icon('play'), 'Tarayıcıyı aç'),
      emb ? null : h('button', { class: 'btn', onclick: login }, icon('login'), 'Hesaplarıma giriş yap')),
    h('div', { class: 'small muted', style: { marginTop: '6px' } }, emb
      ? 'Google, uygulama içi tarayıcılarda hesap girişine izin vermiyor. Google hesabı gereken işler için Ayarlar → Tarayıcı\'dan "Ayrı pencerede (Chrome/Edge)" motorunu seçin.'
      : 'Google gibi bazı siteler uzaktan kontrol edilen tarayıcıda girişe izin vermez; "Hesaplarıma giriş yap" tarayıcıyı aynı profille sıradan bir pencerede açar.')));
}

function renderWait() {
  if (!waitEl) return;
  waitEl.innerHTML = '';
  waitEl.classList.toggle('hidden', !waitCard);
  if (!waitCard) return;
  const ev = waitCard;
  const answer = (a) => S.rpc.call('chat.approve', { session: ev.session, id: ev.id, answer: a }).catch((e) => toast(e.message, 'err'));
  waitEl.append(icon('hand'), h('span', { class: 'grow' }, h('b', {}, 'Ajan seni bekliyor: '), ev.summary),
    h('button', { class: 'btn primary sm', onclick: () => answer('allow') }, icon('check'), 'Devam et'),
    h('button', { class: 'btn sm danger', onclick: () => answer('deny') }, 'Vazgeç'));
}

function onFrame(f) {
  if (!img || !f?.data || embedded()) return;
  frame = { w: Number(f.w) || 0, h: Number(f.h) || 0 };
  img.src = `data:image/jpeg;base64,${f.data}`;
  if (st?.state === 'ready') overlay.classList.add('hidden');
}

// ---------------------------------------------------------------- girdi (yalnızca ayrı pencere / Chrome motoru)
const BTN = ['left', 'middle', 'right'];
const mods = (e) => (e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.metaKey ? 4 : 0) | (e.shiftKey ? 8 : 0);
const send = (ev) => S.rpc.call('browser.input', ev).catch(() => {});

/** Görüntüdeki nokta → sayfanın CSS pikseli. */
function pos(e) {
  const r = img.getBoundingClientRect();
  const w = frame.w || img.naturalWidth || r.width;
  const hh = frame.h || img.naturalHeight || r.height;
  return { x: ((e.clientX - r.left) / r.width) * w, y: ((e.clientY - r.top) / r.height) * hh };
}

function isText(e) {
  // AltGr ile yazılan karakterler (@, €, [ …) Ctrl+Alt olarak gelir; bunlar da metindir.
  return e.key.length === 1 && (!(e.ctrlKey || e.metaKey) || e.getModifierState('AltGraph'));
}

// Fare görüntünün dışında bırakılsa da bırakma olayı gitsin (yoksa tarayıcı düğmeyi basılı sanır).
let mouseDown = false;
addEventListener('mouseup', (e) => {
  if (!mouseDown || !img?.isConnected) return;
  mouseDown = false;
  const p = pos(e);
  send({ type: 'mouseup', x: p.x, y: p.y, button: BTN[e.button] || 'left', buttons: e.buttons, clicks: e.detail || 1, modifiers: mods(e) });
});

function wireInput() {
  let lastMove = 0;
  img.addEventListener('mousedown', (e) => {
    if (embedded()) return;
    e.preventDefault();
    stage.focus();
    mouseDown = true;
    const p = pos(e);
    send({ type: 'mousedown', x: p.x, y: p.y, button: BTN[e.button] || 'left', buttons: e.buttons, clicks: e.detail || 1, modifiers: mods(e) });
  });
  img.addEventListener('mousemove', (e) => {
    if (embedded()) return;
    const now = performance.now();
    if (now - lastMove < 40) return;
    lastMove = now;
    const p = pos(e);
    send({ type: 'mousemove', x: p.x, y: p.y, buttons: e.buttons, button: e.buttons & 1 ? 'left' : 'none', modifiers: mods(e) });
  });
  img.addEventListener('contextmenu', (e) => e.preventDefault());
  stage.addEventListener('wheel', (e) => {
    if (embedded()) return;
    e.preventDefault();
    const p = pos(e);
    send({ type: 'wheel', x: p.x, y: p.y, dx: e.deltaX, dy: e.deltaY, modifiers: mods(e) });
  }, { passive: false });
  stage.addEventListener('keydown', (e) => {
    if (embedded()) return;
    e.stopPropagation(); // FerIDE kısayolları tarayıcıdayken çalışmasın
    if (e.isComposing || e.key === 'Dead' || e.key === 'Process' || e.key === 'Unidentified') return;
    e.preventDefault();
    if (isText(e)) send({ type: 'text', text: e.key });
    else send({ type: 'keydown', key: e.key, code: e.code, keyCode: e.keyCode, modifiers: mods(e) });
  });
  stage.addEventListener('keyup', (e) => {
    if (embedded()) return;
    e.stopPropagation();
    if (isText(e)) return;
    e.preventDefault();
    send({ type: 'keyup', key: e.key, code: e.code, keyCode: e.keyCode, modifiers: mods(e) });
  });
}
