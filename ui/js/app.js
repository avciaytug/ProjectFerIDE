// FerIDE arayüz giriş noktası.
import { Rpc } from './rpc.js';
import { h, icon, toast, basename, store, modal, renderMarkdown, fmtVersion, confirmBox } from './util.js';
import * as Explorer from './views/explorer.js';
import * as Sessions from './views/sessions.js';
import * as Editor from './views/editor.js';
import * as Bottom from './views/bottom.js';
import * as Chat from './views/chat.js';
import * as Models from './views/models.js';
import * as Settings from './views/settings.js';
import * as Setup from './views/setup.js';
import * as Browser from './views/browser.js';
import * as Live from './views/live.js';

export const S = {
  rpc: null,
  info: null,
  settings: null,
  secretsSet: [],
  model: { state: 'idle' },
  usage: null,
  git: null,
};
window.S = S;

const token = new URLSearchParams(location.hash.slice(1)).get('token') || sessionStorage.getItem('feride.token');
if (token) sessionStorage.setItem('feride.token', token);
history.replaceState(null, '', location.pathname); // jetonu adres çubuğundan kaldır

window.ferideOpenUrl = (url) => S.rpc.call('app.open_url', { url }).catch((e) => toast(e.message, 'err'));

// ---------------------------------------------------------------- yan paneller
const SIDE = {
  explorer: { icon: 'files', title: 'Gezgin', mod: Explorer },
  sessions: { icon: 'chat', title: 'Sohbetler', mod: Sessions },
};
const PAGES = [
  { id: 'browser', icon: 'globe', title: 'Tarayıcı', open: () => Browser.open() },
  { id: 'models', icon: 'cpu', title: 'Model Merkezi', open: () => Models.open() },
  { id: 'settings', icon: 'settings', title: 'Ayarlar', open: () => Settings.open() },
  { id: 'setup', icon: 'wrench', title: 'Kurulum ve Tanılama', open: () => Setup.open() },
];
let currentSide = SIDE[store('side')] ? store('side') : 'explorer'; // kaldırılmış paneller (ör. eski "Ara") gezgine döner

function renderActivityBar() {
  const bar = document.getElementById('activitybar');
  bar.innerHTML = '';
  for (const [id, v] of Object.entries(SIDE)) {
    bar.append(h('button', { class: `icon-btn ${currentSide === id ? 'active' : ''}`, title: v.title, onclick: () => showSide(id) }, icon(v.icon)));
  }
  bar.append(h('div', { class: 'spacer' }));
  for (const p of PAGES) bar.append(h('button', { class: 'icon-btn', title: p.title, onclick: p.open }, icon(p.icon)));
}

export function showSide(id) {
  const panel = document.getElementById('sidepanel');
  if (currentSide === id && !panel.classList.contains('hidden')) {
    panel.classList.add('hidden');
    document.querySelector('.resizer-x[data-target=sidepanel]').classList.add('hidden');
    currentSide = null;
  } else {
    currentSide = id;
    panel.classList.remove('hidden');
    document.querySelector('.resizer-x[data-target=sidepanel]').classList.remove('hidden');
    panel.innerHTML = '';
    SIDE[id].mod.render(panel);
  }
  store('side', currentSide);
  renderActivityBar();
}

// ---------------------------------------------------------------- üst çubuk
export function renderTopbar() {
  const ver = document.getElementById('brand-ver');
  if (ver) ver.textContent = S.info?.display_version || '';
  document.title = S.info?.display_version ? `FerIDE ${S.info.display_version}` : 'FerIDE';
  const ws = document.getElementById('ws-chip');
  ws.innerHTML = '';
  ws.append(icon('folder'), h('span', { class: 'nowrap' }, basename(S.info?.workspace || '') || 'Klasör seç'));
  ws.onclick = () => Explorer.pickWorkspace();

  // Model seçici ve izin modu mesaj kutusunun altında (chat.js > renderFoot).
  const tb = document.getElementById('theme-btn');
  tb.innerHTML = '';
  tb.append(icon(S.settings?.theme === 'light' ? 'moon' : 'sun'));
  tb.onclick = () => saveSettings({ theme: S.settings?.theme === 'light' ? 'dark' : 'light' });
  const fb = document.getElementById('focus-btn');
  fb.innerHTML = '';
  fb.append(icon('maximize'));
  fb.onclick = toggleFocus;
}

function toggleFocus() {
  document.body.classList.toggle('focus-chat');
  store('focus', document.body.classList.contains('focus-chat'));
  Editor.refresh();
}

/** Görünüm ayarlarını uygula: tema, terminal renkleri, düzenleyici yazı boyutu. */
function applyTheme() {
  const t = S.settings?.theme === 'light' ? 'light' : 'dark';
  document.documentElement.dataset.theme = t;
  document.getElementById('hljs-theme').href = `vendor/hljs/${t === 'light' ? 'github' : 'github-dark'}.min.css`;
  Bottom.applyTheme?.();
  Editor.applySettings?.();
}

// ---------------------------------------------------------------- durum çubuğu
export function renderStatusbar() {
  const sb = document.getElementById('statusbar');
  sb.innerHTML = '';
  const conn = S.rpc?.connected;
  sb.append(h('span', { class: 'item' }, h('span', { class: `dot ${conn ? 'ok' : 'err'}` }), conn ? 'Bağlı' : 'Bağlantı yok'));
  if (S.git?.is_repo) {
    const ch = S.git.changes?.length || 0;
    sb.append(h('span', { class: 'item click', title: 'Git', onclick: () => showSide('explorer') }, icon('git'), S.git.branch || '?', ch ? ` • ${ch} değişiklik` : ''));
  }
  sb.append(h('span', { class: 'item', title: 'Ajan kabuğu' }, icon('terminal'), S.info?.shell || ''));
  const spacer = h('span', { class: 'spacer' });
  sb.append(spacer);
  if (S.model?.state === 'ready') {
    if (S.model.placement) sb.append(h('span', { class: 'item', title: S.model.summary || '' }, icon('cpu'), placementLabel(S.model.placement)));
    if (S.model.ctx) {
      const grown = S.model.auto_ctx && S.model.base_ctx && S.model.ctx > S.model.base_ctx;
      sb.append(h('span', {
        class: 'item',
        title: S.model.auto_ctx
          ? `Otomatik bağlam${grown ? `: uzun görev için ${Math.round(S.model.base_ctx / 1024)}K'dan büyütüldü` : ''}. Bellek elverdikçe büyür, yeni sohbette küçülür; sınıra gelince eski konuşma özetlenir, görev durmaz.`
          : 'Sabit bağlam (Model Merkezi → Bağlam boyutu). Sınıra gelince eski konuşma özetlenir, görev durmaz.',
      }, `Bağlam ${Math.round(S.model.ctx / 1024)}K${grown ? ' (oto)' : ''}`));
    }
  }
  if (['starting', 'ready'].includes(S.expert?.state)) {
    const ready = S.expert.state === 'ready';
    sb.append(h('span', {
      class: 'item click',
      title: `Uzman model ${ready ? 'hazır' : 'yükleniyor'}: ${S.expert.model_name || ''}${S.expert.speculative ? ` (hızlandırma: ${S.expert.speculative})` : ''}. Zor işleri orkestratör ona verir; boşta kalınca kapanır. Ayarlar > Model.`,
      onclick: () => Settings.open('model'),
    }, h('span', { class: `dot ${ready ? 'ok' : 'warn'}` }), ready ? 'Uzman hazır' : 'Uzman yükleniyor…'));
  }
  if (S.usage?.prompt_tokens && S.usage?.ctx) {
    const pct = Math.round((S.usage.prompt_tokens / S.usage.ctx) * 100);
    sb.append(h('span', { class: 'item', title: 'Son istekte kullanılan bağlam' }, `Doluluk %${pct}`));
  }
  const tps = S.usage?.turn?.tps ?? S.usage?.tps;
  if (tps) sb.append(h('span', { class: 'item', title: 'Son turun ortalama üretim hızı' }, icon('zap'), `${tps.toFixed(1).replace('.', ',')} token/sn`));
  const up = S.update;
  if (up?.state === 'ready') {
    sb.append(h('span', { class: 'item click', style: { color: 'var(--accent)' }, title: `FerIDE ${fmtVersion(up.ready_version)} kuruldu — yeniden başlatmak için tıklayın`, onclick: () => restartForUpdate() }, icon('refresh'), 'Güncelleme hazır'));
  } else if (up?.state === 'available' && up.latest) {
    // Otomatik güncelleme kapalı: yalnızca haber ver, indirmeyi kullanıcı başlatır.
    sb.append(h('span', { class: 'item click', title: `FerIDE ${fmtVersion(up.latest)} yayında — indirip kurmak için tıklayın`, onclick: () => Settings.open('general') }, icon('download'), `Yeni sürüm ${fmtVersion(up.latest)}`));
  } else if ((up?.state === 'downloading' || up?.state === 'installing') && up.latest) {
    const pct = up.total ? ` %${Math.floor((up.done * 100) / up.total)}` : '';
    sb.append(h('span', { class: 'item', title: `FerIDE ${fmtVersion(up.latest)} arka planda indiriliyor` }, icon('download'), up.state === 'installing' ? 'Güncelleme kuruluyor' : `Güncelleme${pct}`));
  }
  // "Hey Feride" dinleyicisinin durumu (tıklayınca Ayarlar > Ses).
  const ws = Live.wakeState();
  if (ws !== 'off') {
    const label = { standby: 'Hey Feride', active: 'Feride dinliyor', starting: 'Hey Feride…', error: 'Hey Feride' }[ws];
    const title = ws === 'error' ? `"Hey Feride" çalışmıyor: ${Live.wakeErrorText()}`
      : ws === 'starting' ? '"Hey Feride" hazırlanıyor (ses motorları yükleniyor)…'
      : ws === 'active' ? 'Canlı sesli sohbet açık.'
      : '"Hey Feride" deyince yanıt verip dinlemeye geçerim (FerIDE küçültülmüşken de). Ses bilgisayardan çıkmaz. Ayarlar için tıklayın.';
    sb.append(h('span', { class: `item click wake-ind ${ws}`, title, onclick: () => Settings.open('voice') },
      h('span', { class: `dot ${ws === 'error' ? 'err' : ws === 'starting' ? 'warn' : 'ok'}` }), icon('mic'), label));
  }
  sb.append(h('span', { class: 'item' }, `FerIDE ${S.info?.display_version || ''}`));
}

// Güncelleme kuruldu: yeni sürümle yeniden başlatmayı önerir.
export function restartForUpdate() {
  const u = S.update || {};
  const loaded = S.model?.state === 'ready' ? ' Yüklü model yeni sürümde otomatik olarak yeniden yüklenir.' : '';
  modal({
    title: `FerIDE ${fmtVersion(u.ready_version)} kuruldu`,
    wide: !!u.notes,
    body: h('div', { class: 'col' },
      h('div', {}, `FerIDE kapanıp yeni sürümle yeniden açılacak. Sohbetleriniz kayıtlı; devam eden bir yanıt varsa yarıda kalır.${loaded}`),
      u.notes ? h('div', { style: { maxHeight: '45vh', overflow: 'auto', borderTop: '1px solid var(--border)', paddingTop: '8px' } }, renderMarkdown(u.notes)) : null),
    actions: [
      { label: 'Sonra' },
      u.page_url ? { label: 'GitHub\'da aç', run: () => { S.rpc.call('app.open_url', { url: u.page_url }); return false; } } : null,
      {
        label: 'Yeniden başlat',
        cls: 'primary',
        run: () => {
          S.rpc.call('update.restart').then(() => toast('FerIDE yeni sürümle yeniden başlatılıyor…', 'warn', 10000)).catch((e) => toast(e.message, 'err', 8000));
        },
      },
    ].filter(Boolean),
  });
}

export function placementLabel(p) {
  return { gpu: 'Tamamı GPU', mixed: 'GPU + RAM', 'moe-cpu': 'MoE: uzmanlar RAM', 'moe-partial': 'GPU + MoE uzmanlarının bir kısmı RAM', cpu: 'Yalnızca CPU' }[p] || p;
}

// ---------------------------------------------------------------- ayarlar
export async function loadSettings() {
  const r = await S.rpc.call('settings.get');
  S.settings = r.settings;
  S.secretsSet = r.secrets_set;
  applyTheme();
  renderTopbar();
}

export async function saveSettings(patch) {
  try {
    S.settings = await S.rpc.call('settings.set', { patch });
    applyTheme();
    renderTopbar();
    Chat.updateHint?.();
    return S.settings;
  } catch (e) {
    toast(`Ayar kaydedilemedi: ${e.message}`, 'err');
    throw e;
  }
}

export async function refreshInfo() {
  S.info = await S.rpc.call('app.info');
  renderTopbar();
  renderStatusbar();
}

export async function refreshGit() {
  try { S.git = await S.rpc.call('fs.git_status'); } catch { S.git = null; }
  renderStatusbar();
}

// ---------------------------------------------------------------- boyutlandırıcılar
function setupResizers() {
  document.querySelectorAll('.resizer-x').forEach((r) => {
    const target = document.getElementById(r.dataset.target);
    const dir = Number(r.dataset.dir);
    const saved = store(`w.${r.dataset.target}`);
    if (saved) target.style.width = `${saved}px`;
    r.addEventListener('mousedown', (e) => {
      e.preventDefault();
      const startX = e.clientX;
      const startW = target.getBoundingClientRect().width;
      r.classList.add('drag');
      const move = (ev) => { target.style.width = `${Math.max(160, startW + (ev.clientX - startX) * dir)}px`; Editor.refresh(); Bottom.fit?.(); };
      const up = () => { r.classList.remove('drag'); removeEventListener('mousemove', move); removeEventListener('mouseup', up); store(`w.${r.dataset.target}`, target.getBoundingClientRect().width); };
      addEventListener('mousemove', move);
      addEventListener('mouseup', up);
    });
  });
  const ry = document.querySelector('.resizer-y');
  const bp = document.getElementById('bottompanel');
  const savedH = store('h.bottom');
  if (savedH) bp.style.height = `${savedH}px`;
  ry.addEventListener('mousedown', (e) => {
    e.preventDefault();
    const startY = e.clientY;
    const startH = bp.getBoundingClientRect().height;
    ry.classList.add('drag');
    const move = (ev) => { bp.style.height = `${Math.max(80, startH - (ev.clientY - startY))}px`; Editor.refresh(); Bottom.fit?.(); };
    const up = () => { ry.classList.remove('drag'); removeEventListener('mousemove', move); removeEventListener('mouseup', up); store('h.bottom', bp.getBoundingClientRect().height); };
    addEventListener('mousemove', move);
    addEventListener('mouseup', up);
  });
}

function setupShortcuts() {
  addEventListener('keydown', (e) => {
    const mod = e.ctrlKey || e.metaKey;
    if (mod && e.key.toLowerCase() === 's') { e.preventDefault(); Editor.saveActive(); }
    else if (mod && e.key.toLowerCase() === 'j') { e.preventDefault(); toggleFocus(); }
    // Ctrl+T: Türkçe klavyede ters tırnak (`) AltGr ister; eski Ctrl+` de çalışmaya devam eder.
    else if (mod && !e.shiftKey && !e.altKey && (e.key.toLowerCase() === 't' || e.key === '`')) { e.preventDefault(); Bottom.toggle(); }
    else if (mod && e.key.toLowerCase() === 'l') { e.preventDefault(); Chat.focusComposer(); }
    else if (mod && e.key.toLowerCase() === 'n' && e.shiftKey) { e.preventDefault(); Chat.newChat(); }
    else if (mod && e.key.toLowerCase() === 'v' && e.shiftKey) { e.preventDefault(); if (Live.isActive()) Live.close(); else Live.open(); }
    // Masaüstünde WebView2'nin tarayıcı kısayolları kapalı (bkz. desktop.rs); F5 ile yenileme arayüzden yapılır.
    else if (e.key === 'F5' && !mod && !e.altKey) { e.preventDefault(); location.reload(); }
  });
}

// ---------------------------------------------------------------- başlangıç
async function boot() {
  if (!token) {
    document.body.innerHTML = '<div class="empty" style="padding-top:20vh"><h2>FerIDE</h2>Bu sayfa jetonsuz açılamaz. FerIDE uygulamasını başlatın.</div>';
    return;
  }
  if (store('focus')) document.body.classList.add('focus-chat');
  S.rpc = new Rpc(token);
  S.rpc.on('_connection', ({ connected }) => {
    renderStatusbar();
    if (!connected) Live.trouble(); // çekirdek yanıt vermiyor
    if (connected && S.info) { refreshInfo(); Chat.reloadCurrent?.(); }
  });
  await S.rpc.connect();
  await loadSettings();
  await refreshInfo();
  S.model = await S.rpc.call('models.status');
  S.update = await S.rpc.call('update.status').catch(() => null);
  renderTopbar();

  S.rpc.on('model.status', (st) => {
    const prev = S.model?.state;
    S.model = st;
    renderTopbar();
    renderStatusbar();
    Models.onStatus?.(st);
    Chat.updateHint?.();
    Live.onModelStatus(st, prev);
  });
  // Orkestratör + uzman: uzman model yüklenince / çalışınca durum çubuğunda görünür.
  S.rpc.on('expert.status', (st) => {
    const prev = S.expert?.state;
    S.expert = st;
    renderStatusbar();
    if (st.state !== prev) Settings.onExpert?.();
    if (st.state === 'failed' && prev !== 'failed' && st.error) toast(`Uzman model başlatılamadı: ${st.error}`, 'err', 10000);
  });
  S.rpc.on('settings.changed', (s) => { S.settings = s; applyTheme(); renderTopbar(); Chat.updateHint?.(); Live.syncStandby(); });
  S.rpc.on('update.status', (u) => {
    const was = S.update?.state;
    S.update = u;
    renderStatusbar();
    Settings.onUpdate?.(u);
    if (u.state === 'ready' && was !== 'ready') toast(`FerIDE ${fmtVersion(u.ready_version)} arka planda indirildi ve kuruldu. Yeniden başlatınca geçerli olur (durum çubuğundaki "Güncelleme hazır").`, 'ok', 12000);
  });
  // Çekirdek tarayıcıyı göstermek isterse (ajan seni bekliyor, hesap girişi…) Tarayıcı panelini aç.
  S.rpc.on('browser.reveal', () => Browser.open());
  // Telegram bağlantısı ve zamanlanmış görevler: açıksa Ayarlar sayfası yenilenir; biten görev bildirilir.
  S.rpc.on('telegram.status', (st) => Settings.onTelegram?.(st));
  S.rpc.on('schedule.changed', () => Settings.onSchedules?.());
  S.rpc.on('schedule.done', (ev) => {
    const open = () => { window.ipc?.postMessage('show'); window.focus(); Chat.load(ev.session); };
    const ok = ev.reason === 'completed';
    toast(`⏰ Zamanlanmış görev ${ok ? 'bitti' : 'durdu'}: ${ev.title}. Sonucu görmek için tıklayın.`, ok ? 'ok' : 'warn', 15000, open);
    if ((S.hidden || document.hidden) && 'Notification' in window && Notification.permission === 'granted') {
      const n = new Notification(`FerIDE: ${ev.title}`, { body: ok ? 'Zamanlanmış görev bitti.' : 'Zamanlanmış görev tamamlanamadı.' });
      n.onclick = open;
    }
  });
  S.rpc.on('lagged', () => Chat.markStale());
  S.rpc.on('agent', (ev) => {
    if (ev.kind === 'usage') { S.usage = ev; renderStatusbar(); }
    if (ev.kind === 'done') refreshGit();
    Live.orbAgent(ev);
    Chat.onAgentEvent(ev);
    Sessions.onAgentEvent?.(ev);
  });

  renderActivityBar();
  setupResizers();
  setupShortcuts();
  Editor.init(document.getElementById('tabs'), document.getElementById('editor-area'));
  Bottom.init(document.getElementById('bottompanel'));
  Chat.init(document.getElementById('agentpanel'));
  if (currentSide && SIDE[currentSide]) { const c = currentSide; currentSide = null; showSide(c); }
  else { document.getElementById('sidepanel').classList.add('hidden'); }
  renderStatusbar();
  refreshGit();
  setInterval(refreshGit, 20000);
  // "Hey Feride" açıksa mikrofon bekleme kipinde dinlemeye başlar; masaüstü uygulamasındaki her yerden çağırma
  // kısayolu (Ctrl+Alt+Boşluk ya da yedeği) bu işlevi çağırır.
  window.FerideSummon = () => Live.summon();
  // Pencere X ile tepsiye alındı: açık canlı sohbet kapanır ("Hey Feride" açıksa bekleme kipinde dinlemeyi sürdürür).
  window.FerideHidden = () => { S.hidden = true; Live.close(); Live.orb(true); };
  window.FerideShown = () => { S.hidden = false; };
  S.hidden = !!S.info.hidden;
  Live.syncStandby();

  if (S.info.needs_setup) Setup.open(true);
  else {
    Editor.showWelcome();
    setTimeout(() => offerOrchestrator().catch(() => {}), 6000);
  }
  // Akıllı Uygulama Denetimi açık diye her açılışta uyarı gösterilmez: çoğu bilgisayarda bileşenler çalışır. Windows
  // bir bileşeni gerçekten engellerse model başlatılırken açıklama gelir ve Kurulum sayfasında uyarı görünür.
}

/**
 * Orkestratör + uzman düzenini bir kez önerir: ana model yoğun (derin ama yavaş) bir modelse ve diskte hızlı bir MoE
 * model varsa. Her önerilen orkestratör için yalnızca bir kez sorulur.
 */
async function offerOrchestrator() {
  if (Chat.isRunning?.() || Live.isActive?.() || document.querySelector('.modal')) return;
  const sg = await S.rpc.call('expert.suggest').catch(() => null);
  if (!sg) return;
  const key = `orchOffer:${sg.orchestrator}`;
  if (store(key)) return;
  store(key, true);
  const ok = await confirmBox('Yeni: orkestratör ve uzman düzeni',
    `FerIDE artık iki modeli birlikte kullanabilir:\n\n`
    + `• ${sg.orchestrator_name}: hızlı ana model (orkestratör). Sohbeti, notları, yapılacaklar listesini ve yönlendirmeyi yapar.\n`
    + `• ${sg.expert_name}: uzman model. Derin kod, matematik, bilim ve siber güvenlik gibi zor işleri yapar; yalnızca gerekince yüklenir.\n\n`
    + `Bu düzen kullanılsın mı? Ana model ${sg.orchestrator_name} olur. İstediğiniz zaman Ayarlar > Model'den değiştirebilirsiniz.`,
    'Evet, kullan');
  if (!ok) return;
  if (Chat.isRunning?.()) { toast('Ajan çalışırken model değiştirilemez; görev bitince Ayarlar > Model\'den seçebilirsiniz.', 'warn', 8000); return; }
  await S.rpc.call('models.start', { model: sg.orchestrator });
  toast(`Ana model: ${sg.orchestrator_name}. Zor işler ${sg.expert_name} uzmanına gidecek.`, 'ok', 8000);
}

boot().catch((e) => {
  console.error(e);
  toast(`Başlatılamadı: ${e.message}`, 'err', 10000);
});
