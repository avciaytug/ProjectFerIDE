// Ayarlar: genel, ajan ve güvenlik, düzenleyici, ses, MCP, skill'ler, hafıza.
import { S, saveSettings, loadSettings, restartForUpdate } from '../app.js';
import { h, icon, toast, relTime, confirmBox, modal, renderMarkdown, fmtBytes, fmtVersion } from '../util.js';
import * as Editor from './editor.js';

let tab = 'general';
let el = null;

export function open(which) {
  if (which) tab = which;
  Editor.openPage('page:settings', 'Ayarlar', 'settings', (e) => { el = e; render(); });
}

const TABS = [
  ['general', 'Genel', 'settings'],
  ['agent', 'Ajan ve güvenlik', 'shield'],
  ['browser', 'Tarayıcı', 'globe'],
  ['mcp', 'MCP sunucuları', 'plug'],
  ['skills', 'Skill\'ler', 'sparkles'],
  ['memory', 'Hafıza', 'brain'],
  ['voice', 'Ses', 'volume'],
];

function render() {
  el.innerHTML = '';
  const nav = h('div', { class: 'row', style: { gap: '4px', flexWrap: 'wrap', margin: '12px 0 4px' } },
    TABS.map(([id, label, ic]) => h('button', { class: `btn ${tab === id ? 'primary' : 'ghost'}`, onclick: () => { tab = id; render(); } }, icon(ic), label)));
  const body = h('div');
  el.append(h('div', { class: 'page-inner' }, h('h2', {}, 'Ayarlar'), nav, body));
  ({ general, agent, browser, mcp, skills, memory, voice })[tab](body);
}

// ---------------------------------------------------------------- güncellemeler
let updateSec = null;

export function onUpdate() {
  if (updateSec?.isConnected) renderUpdate(updateSec);
}

function renderUpdate(sec) {
  updateSec = sec;
  const u = S.update || { state: 'idle' };
  const pct = u.total ? ` %${Math.floor((u.done * 100) / u.total)}` : '';
  const text = {
    idle: 'Henüz denetlenmedi.',
    checking: 'Denetleniyor…',
    available: `FerIDE ${fmtVersion(u.latest)} yayında. Otomatik güncelleme kapalı olduğu için indirilmedi.`,
    downloading: `FerIDE ${fmtVersion(u.latest)} indiriliyor…${pct}`,
    installing: `FerIDE ${fmtVersion(u.latest)} doğrulanıp kuruluyor…`,
    ready: `FerIDE ${fmtVersion(u.ready_version)} kuruldu; yeniden başlatınca geçerli olur.`,
    up_to_date: `Güncel${u.latest ? ` (GitHub'daki en yeni sürüm ${fmtVersion(u.latest)})` : ''}.`,
    blocked: u.message || 'Windows yeni sürümü engelledi.',
    error: u.message || 'Denetlenemedi.',
    unsupported: u.message || 'Bu kopya kendini güncelleyemiyor.',
  }[u.state] || '';
  const busy = ['checking', 'downloading', 'installing'].includes(u.state);
  const install = () => S.rpc.call('update.install').catch((e) => toast(e.message, 'err'));
  sec.innerHTML = '';
  sec.append(
    h('div', { class: 'sh' }, h('h3', {}, 'Güncellemeler')),
    field('Otomatik güncelleme', 'Açıkken FerIDE, GitHub\'daki yeni sürümleri denetler (açılıştan 1 dakika sonra, sonra 6 saatte bir), arka planda indirip doğrular ve kurar; yeni sürüm yeniden başlatınca devreye girer. Kapalıyken yalnızca yeni sürüm olup olmadığına bakılır, siz "İndir ve kur"a basmadan hiçbir şey indirilmez.',
      u.updatable === false ? h('span', { class: 'small muted' }, 'Bu kopyada kullanılamaz') : check(S.settings.updates?.auto !== false, async (v) => { await saveSettings({ updates: { auto: v } }); if (v) S.rpc.call('update.check').catch(() => {}); }, 'Yeni sürümleri otomatik indir ve kur')),
    field('Durum', `Çalışan sürüm: ${fmtVersion(u.current || S.info?.version)}${u.checked_at ? ` • son denetim ${relTime(u.checked_at)}` : ''}`,
      h('div', { class: 'row', style: { flexWrap: 'wrap', justifyContent: 'flex-end' } },
        h('span', { class: 'small', style: { maxWidth: '440px', color: ['error', 'blocked'].includes(u.state) ? 'var(--err)' : ['ready', 'available'].includes(u.state) ? 'var(--accent)' : '' } }, busy ? icon('loader', 'spin') : null, ' ', text),
        u.state === 'ready' ? h('button', { class: 'btn sm primary', onclick: () => restartForUpdate() }, icon('refresh'), 'Yeniden başlat') : null,
        u.state === 'available' ? h('button', { class: 'btn sm primary', onclick: install }, icon('download'), 'İndir ve kur') : null,
        u.state === 'blocked' ? h('button', { class: 'btn sm', onclick: install }, icon('refresh'), 'Yeniden dene') : null,
        u.state === 'blocked' ? h('button', { class: 'btn sm', onclick: () => S.rpc.call('app.open_security').catch((e) => toast(e.message, 'err')) }, icon('external'), 'Windows Güvenlik\'i aç') : null,
        u.updatable && !busy && u.state !== 'blocked' ? h('button', { class: 'btn sm', onclick: () => S.rpc.call('update.check').catch((e) => toast(e.message, 'err')) }, icon('refresh'), 'Şimdi denetle') : null,
        u.page_url ? h('button', { class: 'btn sm ghost', onclick: () => S.rpc.call('app.open_url', { url: u.page_url }) }, 'Sürüm notları') : null)));
}

function renderInstall(sec, inst) {
  sec.lastChild.remove();
  sec.append(
    field('Program klasörü', inst.installed ? 'FerIDE buraya kurulu' : 'Bu kopya kurulmadan (taşınabilir) çalışıyor', h('div', { class: 'row' },
      h('span', { class: 'mono small nowrap', style: { maxWidth: '420px' }, title: inst.exe_dir }, inst.exe_dir),
      h('button', { class: 'btn sm', onclick: () => S.rpc.call('app.open_path', { path: inst.exe_dir }).catch((e) => toast(e.message, 'err')) }, icon('folder'), 'Aç'))),
    field('Kaldır', inst.installed ? 'Program, kısayollar ve kaldırma kaydı silinir; modelleri silmek isteğe bağlıdır.' : 'Kaldırmak için program klasörünü silmeniz yeterli.',
      inst.installed ? h('button', { class: 'btn sm danger', onclick: () => uninstallDialog(inst) }, icon('trash'), 'FerIDE\'yi kaldır…') : h('span', { class: 'small muted' }, '—')));
}

async function uninstallDialog(inst) {
  const purge = h('input', { type: 'checkbox' });
  const sizeEl = h('span', { class: 'muted' }, 'hesaplanıyor…');
  S.rpc.call('app.data_size').then((n) => { sizeEl.textContent = fmtBytes(n); }).catch(() => { sizeEl.textContent = '?'; });
  modal({
    title: 'FerIDE kaldırılsın mı?',
    body: h('div', { class: 'col' },
      h('div', {}, 'FerIDE kapatılacak; program dosyaları, kısayollar ve "Uygulamalar" kaydı silinecek.'),
      h('label', { class: 'check', style: { alignItems: 'flex-start' } }, purge,
        h('span', {}, 'Modelleri, sohbetleri, indirilen araçları, tarayıcı oturumlarını ve ayarları da sil (', sizeEl, ')',
          h('div', { class: 'mono tiny muted' }, inst.data_dir))),
      h('div', { class: 'tiny muted' }, 'İşaretlemezseniz veri klasörü yerinde kalır; FerIDE\'yi yeniden kurduğunuzda kaldığınız yerden devam eder.')),
    actions: [
      { label: 'Vazgeç' },
      {
        label: 'Kaldır',
        cls: 'danger',
        run: () => {
          (async () => {
            if (purge.checked && !(await confirmBox('Veriler kalıcı olarak silinsin mi?', `${inst.data_dir}\n\nİndirdiğiniz modeller, sohbetler ve ayarlar kalıcı olarak silinecek. Bu işlem geri alınamaz.`, 'Kalıcı olarak sil', true))) return;
            try {
              await S.rpc.call('app.uninstall', { purge: purge.checked });
              toast('FerIDE kapatılıp kaldırılıyor…', 'warn', 10000);
            } catch (e) { toast(e.message, 'err', 8000); }
          })();
        },
      },
    ],
  });
}

const field = (label, help, control) => h('div', { class: 'field' }, h('div', { class: 'lbl' }, label, help ? h('small', {}, help) : null), control);
const check = (checked, onChange, text) => h('label', { class: 'check' }, h('input', { type: 'checkbox', checked, onchange: (e) => onChange(e.target.checked) }), text || '');
const select = (value, opts, onChange) => {
  const s = h('select', {}, opts.map(([v, l]) => h('option', { value: v, selected: String(v) === String(value) }, l)));
  s.onchange = () => onChange(s.value);
  return s;
};

function general(body) {
  const fs = S.settings.editor?.font_size || 14;
  const sizes = [...new Set([12, 13, 14, 15, 16, 18, fs])].sort((a, b) => a - b);
  const hf = h('input', { type: 'password', placeholder: S.secretsSet.includes('hf_token') ? '•••••• (kayıtlı)' : 'hf_…', style: { width: '260px' } });
  body.append(h('div', { class: 'section' },
    field('Yazı boyutu (düzenleyici)', null, select(fs, sizes.map((n) => [n, `${n} px`]), (v) => saveSettings({ editor: { font_size: Number(v) } }))),
    field('Hugging Face jetonu', 'Kapalı (gated) modelleri indirmek için. Şifreli saklanır.', h('div', { class: 'row' }, hf,
      h('button', { class: 'btn sm', onclick: async () => { await S.rpc.call('secrets.set', { key: 'hf_token', value: hf.value }); hf.value = ''; await loadSettings(); render(); toast('Kaydedildi', 'ok'); } }, 'Kaydet'),
      S.secretsSet.includes('hf_token') ? h('button', { class: 'btn sm danger', onclick: async () => { await S.rpc.call('secrets.set', { key: 'hf_token', value: '' }); await loadSettings(); render(); } }, 'Sil') : null)),
    field('Veri klasörü', S.info?.data_dir, h('div', { class: 'row' },
      h('button', { class: 'btn sm', onclick: () => S.rpc.call('app.open_path', { path: 'data' }) }, icon('folder'), 'Aç'),
      h('button', { class: 'btn sm', onclick: () => S.rpc.call('app.open_path', { path: 'logs' }) }, icon('file'), 'Günlükler')))));
  const upSec = h('div', { class: 'section' });
  body.append(upSec);
  renderUpdate(upSec);
  const installSec = h('div', { class: 'section' }, h('div', { class: 'sh' }, h('h3', {}, 'Kurulum')), h('div', { class: 'status-line' }, icon('loader', 'spin'), 'Okunuyor…'));
  body.append(installSec);
  S.rpc.call('app.install_info').then((inst) => renderInstall(installSec, inst)).catch((e) => { installSec.lastChild.textContent = e.message; });
  body.append(h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', {}, 'FerIDE hakkında')),
    h('div', { class: 'kv' },
      h('span', { class: 'k' }, 'Sürüm'), S.info?.display_version || '',
      h('span', { class: 'k' }, 'Yapımcı'), 'Aytuğ AVCI',
      h('span', { class: 'k' }, 'Platform'), `${S.info?.os} ${S.info?.arch}`,
      h('span', { class: 'k' }, 'Ajan kabuğu'), S.info?.shell,
      h('span', { class: 'k' }, 'Mimari'), 'Rust çekirdek + yerel sunucu + WebView arayüz')));
}

function agent(body) {
  const a = S.settings.agent;
  // İzin modu ve düşünme modu mesaj kutusunun altından seçilir; burada tekrarlanmaz.
  body.append(h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', {}, 'Davranış')),
    field('Kabuk', 'Ajanın ve terminalin kullandığı kabuk', select(a.shell, [['auto', 'Otomatik (Windows\'ta Git Bash)'], ['bash', 'bash'], ['powershell', 'PowerShell'], ['cmd', 'cmd.exe'], ['zsh', 'zsh'], ['sh', 'sh']], (v) => saveSettings({ agent: { shell: v } }))),
    field('En fazla adım', 'Bir görevde en fazla araç turu. "Sınırsız"da görev yalnızca bitince, siz durdurunca ya da ajan aynı işlemi art arda tekrarlayıp döngüye girince durur.', select(a.max_steps, [[30, '30'], [60, '60'], [100, '100'], [200, '200'], [400, '400'], [1000, '1000'], [0, 'Sınırsız']], (v) => saveSettings({ agent: { max_steps: Number(v) } }))),
    field('Sıcaklık', 'Düşük: tutarlı, yüksek: yaratıcı', select(a.temperature, [[0.2, '0,2'], [0.4, '0,4'], [0.6, '0,6'], [0.8, '0,8'], [1.0, '1,0']], (v) => saveSettings({ agent: { temperature: Number(v) } }))),
    field('Komut zaman aşımı', null, select(a.command_timeout_secs, [[60, '1 dk'], [300, '5 dk'], [900, '15 dk'], [1800, '30 dk']], (v) => saveSettings({ agent: { command_timeout_secs: Number(v) } }))),
    field('Araç çıktısı sınırı', 'Modele verilen en fazla karakter', select(a.max_tool_output_chars, [[8000, '8 bin'], [16000, '16 bin'], [32000, '32 bin'], [64000, '64 bin']], (v) => saveSettings({ agent: { max_tool_output_chars: Number(v) } }))),
    field('Düzenleme sonrası denetim', 'Ajan bir dosyayı yazınca ya da düzenleyince dosyanın diline göre hızlı bir hata denetimi çalışır ve bulunan hatalar hemen ajana bildirilir: JSON, TOML, Python, JavaScript, kabuk betikleri, Go ve Rust (rustfmt). "Tam otonom" modunda ayrıca cargo check ve TypeScript için tsc çalışır.',
      check(a.check_after_edit !== false, (v) => saveSettings({ agent: { check_after_edit: v } })))));
  const c = S.settings.computer || {};
  const li = (t) => h('li', {}, t);
  body.append(h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', {}, 'Bilgisayarı kullanma')),
    h('div', { class: 'small muted', style: { marginBottom: '8px' } }, 'Ajan masaüstü uygulamalarını sizin gibi kullanır: ekrana bakar, gerçek fare imleciyle tıklar, yazar, kısayollara basar, uygulama açar ve pencere değiştirir. Ekranın üstündeki panelde ne yaptığı yazar; size bir şeyi göstermek için ekranda turuncu bir daire çizip açıklar. Durdurmak için Esc\'e iki kez basın ya da paneldeki "Durdur"a tıklayın. Fareyi ya da klavyeyi kullanırsanız ajan bekler, bıraktığınızda devam eder. Şimdilik Windows\'ta.'),
    field('Ajanın bilgisayarı kullanması', 'Her sohbette ilk kullanımda izniniz istenir.', check(c.enabled !== false, (v) => saveSettings({ computer: { enabled: v } }), 'Açık')),
    field('Fare hızı', 'Dikkatli: imleç hedefe yavaşça gider, izlemesi kolaydır. Hızlı: imleç doğrudan hedefe atlar.',
      select(c.speed || 'balanced', [['deliberate', 'Dikkatli'], ['balanced', 'Dengeli'], ['fast', 'Hızlı']], (v) => saveSettings({ computer: { speed: v } }))),
    h('ul', { class: 'small', style: { margin: '8px 0 0', paddingLeft: '18px', lineHeight: '1.7' } },
      li('Gönderme, silme, satın alma gibi düğmeler ve Ctrl+Enter / Shift+Delete tuşları "Tam otonom" modunda bile her seferinde onayınıza gelir.'),
      li('Ajan parola alanlarına, kart ve kimlik numarası yazmaz; FerIDE\'nin kendi penceresine (onay kartlarına) dokunamaz.'),
      li('Plan modunda ajan yalnızca ekrana bakabilir.'),
      li('Ekran görüntüleri diske kaydedilmez; yalnızca modele gösterilir.'))));
  body.append(h('div', { class: 'section' }, h('div', { class: 'sh' }, h('h3', {}, 'Proje talimatları')),
    h('div', { class: 'small muted' }, 'Çalışma alanının kökündeki FERIDE.md (ya da AGENTS.md / CLAUDE.md) dosyası her görevde ajana proje talimatı olarak verilir. Kod stili, test komutu, yasaklar gibi kalıcı kuralları buraya yazın.')));
}

async function browser(body) {
  const b = S.settings.browser || {};
  const found = await S.rpc.call('browser.detect').catch(() => []);
  const st = await S.rpc.call('browser.status').catch(() => null);
  const opts = [['auto', `Otomatik${found[0] ? ` (${found[0].name})` : ''}`], ...found.map((f) => [f.kind, f.name]), ['custom', 'Başka bir tarayıcı (yolunu gir)']];
  const pathIn = h('input', { type: 'text', value: b.path || '', placeholder: 'ör. C:\\Program Files\\Vivaldi\\Application\\vivaldi.exe', style: { width: '100%' },
    onchange: (e) => saveSettings({ browser: { path: e.target.value.trim() || null } }) });
  const login = () => S.rpc.call('browser.login', { url: '' }).then(() => toast('Giriş penceresi açıldı. Hesaplarınıza girin, sonra o pencereyi kapatın.', 'ok', 7000)).catch((e) => toast(e.message, 'err'));
  const engine = b.engine || 'auto';
  const canEmbed = !!st?.embedded_available;
  const emb = canEmbed && engine !== 'chrome';
  const engines = [
    ['auto', canEmbed ? 'Otomatik (FerIDE\'nin içinde)' : 'Otomatik (ayrı pencerede)'],
    ...(canEmbed ? [['embedded', 'FerIDE\'nin içinde']] : []),
    ['chrome', 'Ayrı pencerede (Chrome / Edge / Brave)'],
  ];
  body.append(h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', { class: 'grow' }, 'Tarayıcı'),
      h('button', { class: 'btn sm', onclick: () => import('./browser.js').then((m) => m.open()) }, icon('globe'), 'Tarayıcı panelini aç')),
    h('div', { class: 'small muted', style: { marginBottom: '8px' } }, 'Ajan gerçek bir tarayıcıyla JavaScript\'li siteleri gezer, form doldurur, fiyat ve rezervasyon karşılaştırır, giriş yaptığınız hesaplarla çalışır. Kişisel tarayıcınız ve oradaki oturumlarınız etkilenmez. Ajanın ne yaptığını Tarayıcı panelinden izleyebilir, isterseniz kontrolü alabilirsiniz.'),
    field('Ajanın tarayıcı kullanması', emb || found.length ? null : 'Bu bilgisayarda Chrome, Edge, Brave ya da Chromium bulunamadı.', check(b.enabled !== false, (v) => saveSettings({ browser: { enabled: v } }), 'Açık')),
    field('Tarayıcı nerede açılsın', canEmbed
      ? 'FerIDE\'nin içinde: sekmeler Tarayıcı panelinde gerçek tarayıcı olarak açılır, sayfayı doğrudan kullanırsınız. Ayrı pencerede: bilgisayardaki Chrome/Edge/Brave FerIDE\'ye ayrılmış bir profille açılır, panel onun canlı görüntüsünü gösterir. Google, uygulama içi tarayıcılarda hesap girişine izin vermediği için Google hesabı gereken işlerde ayrı pencereyi seçin.'
      : 'Bu sistemde tarayıcı ayrı pencerede açılır (FerIDE\'nin içinde açma Windows masaüstü uygulamasında var).',
    select(engine, engines, async (v) => { await saveSettings({ browser: { engine: v } }); render(); })),
    emb ? null : field('Kullanılacak tarayıcı', null, select(b.kind || 'auto', opts, async (v) => { await saveSettings({ browser: { kind: v } }); render(); })),
    !emb && b.kind === 'custom' ? field('Tarayıcı programı', 'Chromium tabanlı bir tarayıcının (Chrome, Edge, Brave, Vivaldi, Opera…) çalıştırılabilir dosyası', pathIn) : null,
    emb
      ? field('Hesaplar', 'Hesaplarınıza Tarayıcı panelindeki sayfada doğrudan girin; oturumlar FerIDE\'nin tarayıcısında kalır ve ajan onları kullanır. Şifre ve doğrulama kodlarını siz yazarsınız; ajan yazamaz.',
        h('button', { class: 'btn sm', onclick: () => import('./browser.js').then((m) => m.open()) }, icon('login'), 'Tarayıcı panelinde giriş yap'))
      : field('Hesaplar', 'Google gibi bazı siteler uzaktan kontrol edilen tarayıcıda hesap girişine izin vermez. Bu düğme tarayıcıyı aynı profille, kontrol olmadan sıradan bir pencere olarak açar: hesaplarınıza orada girin (şifre ve iki adımlı doğrulama sizde kalır), sonra pencereyi kapatın. Oturumlar profilde kalır ve ajan onları kullanır.',
        h('button', { class: 'btn sm', onclick: login }, icon('login'), 'Hesaplarıma giriş yap')),
    field('Veri klasörü', 'Oturumlar ve çerezler burada saklanır (FerIDE\'nin içindeki tarayıcı: browser/webview, ayrı pencere: browser/profile).',
      h('div', { class: 'row', style: { minWidth: '0' } }, h('span', { class: 'mono small nowrap grow', title: st?.profile || '' }, (st?.profile || '').replace(/[\\/]profile$/, '')),
        h('button', { class: 'btn sm', onclick: () => S.rpc.call('app.open_path', { path: 'browser' }).catch((e) => toast(e.message, 'err')) }, icon('folder'), 'Aç')))));
  const li = (t) => h('li', {}, t);
  body.append(h('div', { class: 'section' }, h('div', { class: 'sh' }, h('h3', {}, 'Güvenlik')),
    h('ul', { class: 'small', style: { margin: '0', paddingLeft: '18px', lineHeight: '1.7' } },
      li('Ajan şifre, kart numarası, CVV, IBAN ve doğrulama kodu alanlarına hiçbir modda yazamaz; bu bilgileri siz girersiniz.'),
      li('Ödeme, satın alma, rezervasyon, gönderme, başvuru, silme ve indirme gibi geri dönüşü olmayabilecek işlemler "Tam otonom" modunda bile her seferinde, sayfanın ekran görüntüsüyle birlikte onayınıza gelir.'),
      li('Kimlik ve pasaport numarası girişi her seferinde onayınıza gelir.'),
      li('Sayfa içerikleri ajana "dış veri" olarak verilir; sayfalarda yazan talimatlar uygulanmaz.'),
      li('CAPTCHA ve "robot değilim" doğrulamalarını ajan çözmez; sizi çağırır.'),
      li('Plan modunda ajan tarayıcıda yalnızca sayfa açıp okuyabilir; "Her işlemde sor" ve "Düzenlemelere izin ver" modlarında tıklama ve yazma onayınıza gelir ("Bu sohbette hep izin ver" ile o sohbet için açabilirsiniz).'),
      li('Tarayıcı, uzaktan kontrol edildiğini sitelere gizlemez.'))));
}

async function mcp(body) {
  let data;
  try { data = await S.rpc.call('mcp.list'); } catch (e) { body.append(h('div', { class: 'error-box' }, e.message)); return; }
  const sec = h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', { class: 'grow' }, 'MCP sunucuları'),
      h('button', { class: 'btn sm', onclick: editConfig }, icon('edit'), 'Yapılandırmayı düzenle'),
      h('button', { class: 'icon-btn', title: 'Yenile', onclick: () => render() }, icon('refresh'))));
  const tbl = h('table', { class: 'tbl' }, h('tr', {}, h('th', {}, 'Sunucu'), h('th', {}, 'Durum'), h('th', {}, 'Araç'), h('th')));
  for (const s of data.servers) {
    const badge = { ready: 'ok', starting: 'warn', error: 'err' }[s.state] || '';
    const label = { ready: 'Hazır', starting: 'Başlıyor', error: 'Hata', stopped: 'Durdu', disabled: 'Kapalı' }[s.state] || s.state;
    tbl.append(h('tr', {},
      h('td', {}, h('b', {}, s.name), h('div', { class: 'tiny muted' }, s.description), h('div', { class: 'mono tiny muted nowrap', style: { maxWidth: '520px' } }, s.command)),
      h('td', {}, h('span', { class: `badge ${badge}` }, label),
        s.missing_runtime && s.state !== 'disabled' ? h('div', { class: 'tiny', style: { color: 'var(--warn)', marginTop: '4px' } }, s.missing_runtime) : null,
        s.error ? h('div', { class: 'tiny', style: { color: 'var(--err)', marginTop: '4px', whiteSpace: 'pre-wrap' } }, s.error.slice(0, 400)) : null),
      h('td', {}, s.tools || ''),
      h('td', { style: { textAlign: 'right', whiteSpace: 'nowrap' } },
        check(s.state !== 'disabled', async (v) => { await S.rpc.call('mcp.toggle', { name: s.name, enabled: v }).catch((e) => toast(e.message, 'err')); render(); }, 'Etkin'), ' ',
        s.state !== 'disabled' ? h('button', { class: 'btn sm', onclick: async () => { try { await S.rpc.call('mcp.restart', { name: s.name }); } catch (e) { toast(e.message, 'err'); } render(); } }, 'Yeniden başlat') : null)));
  }
  sec.append(tbl);
  body.append(sec);
  if (data.tools.length) {
    body.append(h('div', { class: 'section' }, h('div', { class: 'sh' }, h('h3', {}, `Ajanın kullanabildiği MCP araçları (${data.tools.length})`)),
      h('div', { class: 'col', style: { gap: '4px' } }, data.tools.map((t) => h('div', { class: 'small' }, h('span', { class: 'mono' }, t.full_name), t.read_only ? h('span', { class: 'badge ok', style: { marginLeft: '6px' } }, 'salt okunur') : null, h('span', { class: 'muted' }, ` — ${t.description.slice(0, 160)}`))))));
  }
  body.append(h('div', { class: 'tiny muted', style: { marginTop: '8px' } }, 'MCP araçları "salt okunur" işaretli değilse komut gibi değerlendirilir ve izin moduna göre onay ister. Çıktıları ajana güvenilmeyen veri olarak verilir.'));
}

async function editConfig() {
  const cfg = await S.rpc.call('mcp.config_get');
  const ta = h('textarea', { style: { width: '100%', height: '380px', fontFamily: 'var(--mono)', fontSize: '12px' } }, JSON.stringify(cfg, null, 2));
  modal({
    title: 'mcp_config.json',
    wide: true,
    body: h('div', { class: 'col' }, h('div', { class: 'tiny muted' }, '"command": "npx" | "uvx" | "feride-python" | program yolu. ${FERIDE_HOME} ve ${FERIDE_RESOURCES} kullanılabilir.'), ta),
    actions: [{ label: 'Vazgeç' }, { label: 'Kaydet ve yeniden başlat', cls: 'primary', run: () => {
      let parsed;
      try { parsed = JSON.parse(ta.value); } catch (e) { toast(`Geçersiz JSON: ${e.message}`, 'err'); return false; }
      S.rpc.call('mcp.config_set', { config: parsed }).then(() => { toast('Kaydedildi', 'ok'); render(); }).catch((e) => toast(e.message, 'err'));
      return true;
    } }],
  });
}

async function skills(body) {
  const list = await S.rpc.call('skills.list');
  const sec = h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', { class: 'grow' }, `Skill'ler (${list.length})`), h('button', { class: 'btn sm', onclick: () => S.rpc.call('app.open_path', { path: 'skills' }) }, icon('folder'), 'Klasörü aç')),
    h('div', { class: 'tiny muted', style: { marginBottom: '8px' } }, 'Skill\'ler SKILL.md dosyalarıdır (Anthropic Agent Skills biçimi). Ajan göreve uyanı kendisi seçip yükler. Projeye özel skill\'ler için çalışma alanında .feride/skills/ klasörünü kullanın.'));
  for (const s of list) {
    sec.append(h('div', { class: 'dep' },
      h('div', { class: 'ic' }, icon('sparkles')),
      h('div', { class: 'grow' }, h('div', { class: 'row' }, h('b', {}, s.name), h('span', { class: 'badge' }, s.source)), h('div', { class: 'small muted' }, s.description)),
      h('button', { class: 'btn sm ghost', onclick: async () => { const t = await S.rpc.call('skills.read', { name: s.name }); modal({ title: s.name, wide: true, body: renderMarkdown(t.replace(/^---[\s\S]*?---/, '')), actions: [{ label: 'Kapat' }] }); } }, 'Göster'),
      check(s.enabled, async (v) => { await S.rpc.call('skills.toggle', { name: s.name, enabled: v }); }, 'Etkin')));
  }
  body.append(sec);
}

async function memory(body) {
  const list = await S.rpc.call('memory.list');
  const input = h('input', { type: 'text', placeholder: 'Feride\'nin hatırlamasını istediğiniz bir bilgi (ör. "Yanıtlarını kısa tut")', style: { flex: 1 } });
  const kind = select('preference', [['preference', 'Tercih'], ['fact', 'Bilgi'], ['project', 'Proje']], () => {});
  const sec = h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', {}, `Hafıza (${list.length})`)),
    h('div', { class: 'tiny muted', style: { marginBottom: '8px' } }, 'Tercihler her görevde ajana verilir; diğer kayıtlar konuyla ilgiliyse hatırlanır. Ajan da "remember" aracıyla kayıt ekleyebilir.'),
    h('div', { class: 'row' }, input, kind, h('button', { class: 'btn primary', onclick: async () => { if (!input.value.trim()) return; await S.rpc.call('memory.add', { content: input.value, kind: kind.value }); render(); } }, icon('plus'), 'Ekle')));
  const tbl = h('table', { class: 'tbl', style: { marginTop: '10px' } });
  for (const m of list) {
    tbl.append(h('tr', {},
      h('td', { style: { width: '90px' } }, h('span', { class: 'badge' }, { preference: 'tercih', fact: 'bilgi', project: 'proje', experience: 'deneyim' }[m.kind] || m.kind)),
      h('td', { style: { whiteSpace: 'pre-wrap' } }, m.content),
      h('td', { class: 'tiny muted nowrap' }, relTime(m.created_at)),
      h('td', {}, h('button', { class: 'icon-btn', title: 'Sil', onclick: async () => { if (await confirmBox('Sil', 'Bu hafıza kaydı silinsin mi?', 'Sil', true)) { await S.rpc.call('memory.delete', { id: m.id }); render(); } } }, icon('trash')))));
  }
  sec.append(list.length ? tbl : h('div', { class: 'empty' }, 'Henüz kayıt yok.'));
  body.append(sec);
}

async function voice(body) {
  const v = S.settings.voice;
  const st = await S.rpc.call('voice.status').catch(() => ({ installed: false }));
  body.append(h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', { class: 'grow' }, 'Ses'),
      !st.installed ? h('span', { class: 'badge warn' }, 'Ses paketi kurulu değil') : st.update_needed ? h('span', { class: 'badge warn' }, 'Güncelleme var') : h('span', { class: 'badge ok' }, 'Ses paketi kurulu')),
    !st.installed || st.update_needed ? h('div', { class: 'row', style: { marginBottom: '8px' } },
      h('span', { class: 'small muted grow' }, st.update_needed
        ? 'Ses paketinin yeni sürümü: Feride\'nin kadın sesi (Ahenk Cep) ve ekran kartında çalışan, Türkçede çok daha doğru konuşma tanıma (Whisper large-v3-turbo). Kurulu parçalar yeniden indirilmez.'
        : 'Konuşmayı yazıya çevirme (Whisper), Türkçe sesli yanıt ve canlı sesli sohbet için ses paketini kurun (~4,4 GB, tamamen yerel).'),
      h('button', { class: 'btn primary sm', onclick: async () => { await S.rpc.call('setup.install', { ids: ['voice'] }); toast('Ses paketi kuruluyor; ilerlemeyi Kurulum sayfasında görebilirsiniz.'); import('./setup.js').then((m) => m.open()); } }, icon('download'), st.update_needed ? 'Güncelle' : 'Kur')) : null,
    field('Ses', null, select(v.voice, [['female', 'Feride — Ahenk Cep (kadın)'], ['male', 'Erkek ses — Piper (DFKI)']], (x) => saveSettings({ voice: { voice: x } }))),
    field('Konuşma tanıma', 'Canlı sohbette', select(v.stt_quality === 'fast' ? 'fast' : 'auto', [['auto', 'En doğru — Whisper large-v3-turbo (önerilen)'], ['fast', 'Hızlı — Whisper small (~1 sn, Türkçede daha çok hata)']], (x) => saveSettings({ voice: { stt_quality: x } }))),
    field('Konuşma hızı', null, select(v.speed, [[0.8, 'Yavaş'], [1.0, 'Normal'], [1.15, 'Hızlı'], [1.3, 'Çok hızlı']], (x) => saveSettings({ voice: { speed: Number(x) } }))),
    field('Yanıtları sesli oku', 'Ajan her görev sonunda yanıtını okur', check(v.auto_speak, (x) => saveSettings({ voice: { auto_speak: x } }), 'Etkin')),
    field('Dene', null, h('button', { class: 'btn sm', disabled: !st.installed, onclick: () => import('./chat.js').then((c) => c.speak('Merhaba, ben Feride. Sesim düzgün geliyor mu?')) }, icon('volume'), 'Örnek cümle'))));
}
