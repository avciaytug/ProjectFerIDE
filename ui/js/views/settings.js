// Ayarlar: genel, ajan ve güvenlik, düzenleyici, ses, MCP, skill'ler, hafıza, Telegram, zamanlanmış görevler.
import { S, saveSettings, loadSettings, restartForUpdate } from '../app.js';
import { h, icon, toast, relTime, confirmBox, modal, renderMarkdown, fmtBytes, fmtVersion, basename } from '../util.js';
import * as Editor from './editor.js';
import * as Think from '../thinking.js';

let tab = 'general';
let el = null;

export function open(which) {
  if (which) tab = which;
  Editor.openPage('page:settings', 'Ayarlar', 'settings', (e) => { el = e; render(); });
}

const TABS = [
  ['general', 'Genel', 'settings'],
  ['model', 'Model', 'cpu'],
  ['agent', 'Ajan ve güvenlik', 'shield'],
  ['browser', 'Tarayıcı', 'globe'],
  ['mcp', 'MCP sunucuları', 'plug'],
  ['skills', 'Skill\'ler', 'sparkles'],
  ['memory', 'Hafıza', 'brain'],
  ['voice', 'Ses', 'volume'],
  ['telegram', 'Telegram', 'send'],
  ['schedules', 'Zamanlanmış görevler', 'clock'],
];

function render() {
  el.innerHTML = '';
  const nav = h('div', { class: 'row', style: { gap: '4px', flexWrap: 'wrap', margin: '12px 0 4px' } },
    TABS.map(([id, label, ic]) => h('button', { class: `btn ${tab === id ? 'primary' : 'ghost'}`, onclick: () => { tab = id; render(); } }, icon(ic), label)));
  const body = h('div');
  el.append(h('div', { class: 'page-inner' }, h('h2', {}, 'Ayarlar'), nav, body));
  ({ general, model, agent, browser, mcp, skills, memory, voice, telegram, schedules })[tab](body);
}

// ---------------------------------------------------------------- güncellemeler
let updateSec = null;

/** Uzman model durumu değişti: Ayarlar > Model açıksa yeniden çizilir. */
export function onExpert() {
  if (tab === 'model' && el?.isConnected) render();
}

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

/** Açılışta başlatma kaydı ayar dosyasında değil işletim sisteminde durur (oradan da kapatılabilir). */
function autostartField() {
  const last = h('span');
  const warn = h('div', { class: 'small', style: { color: 'var(--warn)' } });
  const call = async (method, params) => {
    input.disabled = true;
    try { show(await S.rpc.call(method, params)); } catch (e) { input.checked = !!S.autostart?.enabled; toast(e.message, 'err', 8000); }
    input.disabled = false;
  };
  const show = (r) => {
    S.autostart = r;
    input.checked = r.enabled;
    const when = r.last_start && new Date(r.last_start).toLocaleString('tr-TR', { dateStyle: 'short', timeStyle: 'short' });
    last.textContent = !r.enabled ? '' : ` Son otomatik başlangıç: ${when || 'henüz olmadı'}${when && r.after_logon != null ? ` (oturum açıldıktan ${r.after_logon} sn sonra)` : ''}.`;
    warn.replaceChildren(...(!r.enabled ? [] : r.admin_mark
      ? ['feride.exe "Yönetici olarak çalıştır" işaretli. Windows böyle programları açılışta başlatmaz; FerIDE\'nin yönetici iznine ihtiyacı yok. ',
        h('button', { class: 'btn sm', onclick: () => call('app.autostart_clear_admin') }, 'İşareti kaldır')]
      : r.last_error ? [`Windows son açılışta FerIDE'yi başlatamadı: ${r.last_error}`] : []));
  };
  const box = check(false, (on) => call('app.autostart_set', { enabled: on }), 'Etkin');
  const input = box.querySelector('input');
  call('app.autostart');
  const tray = { windows: 'saatin yanındaki FerIDE simgesine', macos: 'menü çubuğundaki FerIDE simgesine' }[S.info.os] || 'sistem tepsisindeki FerIDE simgesine';
  return field('Bilgisayar açılınca başlat', [`Oturum açtığınızda FerIDE arka planda, pencere açmadan başlar${S.info.os === 'windows' ? ' ve bunu bir bildirimle söyler' : ''}. Pencereyi açmak için ${tray} tıklayın.`, last],
    h('div', { class: 'col' }, box, warn));
}

function general(body) {
  const fs = S.settings.editor?.font_size || 14;
  const sizes = [...new Set([12, 13, 14, 15, 16, 18, fs])].sort((a, b) => a - b);
  const hf = h('input', { type: 'password', placeholder: S.secretsSet.includes('hf_token') ? '•••••• (kayıtlı)' : 'hf_…', style: { width: '260px' } });
  body.append(h('div', { class: 'section' },
    S.info?.desktop ? autostartField() : null,
    S.info?.desktop ? field('Pencere kapatılınca', `İşaretliyken X yalnızca pencereyi gizler; FerIDE sistem tepsisinde çalışmayı sürdürür: yüklü model bellekte kalır, zamanlanmış görevler ve Telegram çalışır. Tamamen kapatmak için tepsideki simgeye sağ tıklayıp Çıkış'ı seçin.`,
      check(S.settings.window?.close_to_tray !== false, (v) => saveSettings({ window: { close_to_tray: v } }), 'Tepside çalışmayı sürdür')) : null,
    S.info?.desktop && S.info.os === 'windows' ? field('Durum bulutsusu', 'Pencere açık değilken Feride\'nin durumunu ekranın üst ortasında beliren renkli bir ışıkla gösterir: yeşil dinliyor, mor çalışıyor, beyaz konuşuyor, mavi boşta, kırmızı ulaşılamıyor. Sürekli durmaz, tıklamalarınızı engellemez.',
      check(S.settings.window?.nebula !== false, (v) => saveSettings({ window: { nebula: v } }), 'Göster')) : null,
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

// ---------------------------------------------------------------- model: düşünce, orkestratör + uzman, hızlandırma
const EXPERT_STATES = { idle: 'kapalı (gerekince yüklenir)', starting: 'yükleniyor…', ready: 'hazır', failed: 'başlatılamadı', stopping: 'kapatılıyor…' };

async function model(body) {
  const a = S.settings.agent || {};
  const ex = S.settings.expert || {};
  const level = Think.currentLevel(S.settings);
  body.append(h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', {}, 'Düşünce')),
    h('div', { class: 'small muted', style: { marginBottom: '8px' } }, 'Model yanıtlamadan önce ne kadar düşünsün? Yüksek seviye daha isabetli ama daha yavaştır. Seviye mesaj kutusunun altından da seçilebilir.'),
    field('Düşünce seviyesi', Think.LEVELS.find((l) => l[0] === level)?.[2],
      select(level, Think.LEVELS.map(([v, l]) => [v, l]), async (v) => { await saveSettings(Think.levelPatch(v)); render(); })),
    field('Düşünme bütçesi', 'En fazla kaç token düşünülsün. "Otomatik"te seviyeye göre seçilir; "En az" seviyesinde hiç düşünülmez.',
      select(a.thinking_budget || 0, Think.BUDGETS, (v) => saveSettings({ agent: { thinking_budget: Number(v) } }))),
    h('div', { class: 'small muted', style: { margin: '2px 0 4px' } }, Think.HINTS)));

  const orch = h('div', { class: 'section' }, h('div', { class: 'sh' }, h('h3', {}, 'Orkestratör ve uzman')), h('div', { class: 'status-line' }, icon('loader', 'spin'), 'Modeller okunuyor…'));
  body.append(orch);
  const sp = S.settings.model?.speculative || 'auto';
  body.append(h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', {}, 'Hızlandırma')),
    field('Hızlandırma (MTP)', 'Model kendi "çok token tahmini" katmanını taşıyorsa (ör. Qwen 3.5 ve sonrası, Huihui-Qwen3.8-27B) sonraki kelimeleri önceden tahmin edip tek adımda doğrular. Ek indirme gerekmez, ~2,5 GB ek bellek kullanır. Bu bilgisayarda ölçülen: Qwen3.8 27B Q4 saniyede 11 → 16–25 token, Q8 6 → 8,5–10 token. Değişiklik model yeniden başlatılınca geçerli olur.',
      select(sp, [['auto', 'Otomatik (model destekliyorsa açık)'], ['off', 'Kapalı']], (v) => saveSettings({ model: { speculative: v } }))),
    S.model?.speculative ? h('div', { class: 'small', style: { color: 'var(--ok)' } }, `Çalışan modelde açık: ${S.model.speculative}`) : null));

  let list;
  try { list = await S.rpc.call('models.list'); } catch (e) { orch.lastChild.textContent = e.message; return; }
  if (!orch.isConnected) return;
  // Yollar farklı yazılabilir (C:/… ya da C:\…): karşılaştırırken aynı biçime getirilir.
  const samePath = (a, b) => !!a && !!b && a.replace(/\\/g, '/').toLowerCase() === b.replace(/\\/g, '/').toLowerCase();
  const models = (list.models || []).filter((m) => !samePath(m.path, S.settings.model?.selected));
  const mainName = S.settings.model?.selected ? basename(S.settings.model.selected).replace(/\.gguf$/i, '') : 'seçilmedi';
  const autoPick = (ex.mode || 'auto') === 'auto' ? list.expert : null;
  const mode = ex.mode || 'auto';
  const opts = [
    ['auto', autoPick ? `Otomatik — ${basename(autoPick).replace(/\.gguf$/i, '')}` : 'Otomatik (ana model hızlı bir MoE olunca)'],
    ['off', 'Kapalı'],
    ...models.map((m) => [m.path, `${m.name} (${fmtBytes(m.size_bytes)})`]),
  ];
  let cur = mode;
  if (mode === 'manual') {
    const hit = models.find((m) => samePath(m.path, ex.model));
    cur = hit ? hit.path : (ex.model || 'auto');
    if (!hit && ex.model) opts.push([ex.model, `${basename(ex.model).replace(/\.gguf$/i, '')} (bulunamadı)`]);
  }
  const st = list.expert_status || {};
  const stateText = EXPERT_STATES[st.state] || st.state || 'kapalı';
  orch.lastChild.remove();
  orch.append(...[
    h('div', { class: 'small muted', style: { marginBottom: '8px' } },
      'Ana model (orkestratör) günlük sohbeti, toplantı ve karar notlarını, yapılacaklar listesini, kod mimarisini ve yönlendirmeyi yapar. Derin kod mühendisliği, yüksek doğruluk isteyen hesaplama, bilim ve siber güvenlik gibi zor işleri uzman modele verir; uzman yalnızca gerekince yüklenir. '
      + 'En iyi düzen: orkestratör hızlı bir MoE model (ör. Qwen4-35B-A3B, Gemma 4 26B-A4B), uzman büyük yoğun bir model (ör. Huihui-Qwen3.8-27B).'),
    field('Orkestratör (ana model)', 'Model Merkezi\'nden ya da mesaj kutusunun altındaki model seçiciden değiştirilir.', h('div', { class: 'row' }, h('b', {}, mainName),
      h('button', { class: 'btn sm', onclick: () => import('./models.js').then((m) => m.open()) }, icon('cpu'), 'Model Merkezi'))),
    field('Uzman model', 'Otomatik: ana model hızlı bir MoE ise diskteki en uygun büyük yoğun model (önce hızlandırma katmanı olan) uzman olur; ana model zaten büyük yoğun bir modelse uzman kullanılmaz.',
      select(cur, opts, async (v) => {
        await saveSettings(v === 'auto' || v === 'off' ? { expert: { mode: v } } : { expert: { mode: 'manual', model: v } });
        render();
      })),
    field('Uzmanın düşünce seviyesi', 'Orkestratör iş başına daha düşük ya da yüksek seviye isteyebilir.',
      select(ex.level || 'high', Think.LEVELS.filter(([v]) => v !== 'minimal').map(([v, l]) => [v, l]), (v) => saveSettings({ expert: { level: v } }))),
    field('Uzman boşta kalınca', 'Uzman bu süre kullanılmazsa kapatılır ve belleği geri verilir.',
      select(ex.idle_minutes ?? 10, [[0, 'İş bitince hemen kapat'], [5, '5 dk sonra kapat'], [10, '10 dk sonra kapat'], [30, '30 dk sonra kapat']], (v) => saveSettings({ expert: { idle_minutes: Number(v) } }))),
    field('Uzman durumu', null, h('div', { class: 'row' },
      h('span', {}, st.model_name ? `${st.model_name}: ${stateText}` : stateText),
      st.speculative ? h('span', { class: 'badge ok' }, st.speculative) : null,
      ['ready', 'starting'].includes(st.state) ? h('button', { class: 'btn sm', onclick: async () => { await S.rpc.call('expert.stop'); render(); } }, 'Kapat') : null)),
    st.state === 'failed' && st.error ? h('div', { class: 'small', style: { color: 'var(--err)' } }, st.error) : null,
  ].filter(Boolean));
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
    field('Ajanın bilgisayarı kullanması', 'Her sohbette ilk kullanımda izniniz istenir ("Tam otonom" modunda sorulmaz).', check(c.enabled !== false, (v) => saveSettings({ computer: { enabled: v } }), 'Açık')),
    field('Fare hızı', 'Dikkatli: imleç hedefe yavaşça gider, izlemesi kolaydır. Hızlı: imleç doğrudan hedefe atlar.',
      select(c.speed || 'balanced', [['deliberate', 'Dikkatli'], ['balanced', 'Dengeli'], ['fast', 'Hızlı']], (v) => saveSettings({ computer: { speed: v } }))),
    h('ul', { class: 'small', style: { margin: '8px 0 0', paddingLeft: '18px', lineHeight: '1.7' } },
      li('Ödeme ve satın alma gibi para harcatan düğmeler ile banka uygulamalarındaki onay düğmeleri her modda, her seferinde sorulur. Gönderme, silme gibi düğmeler ve Ctrl+Enter / Shift+Delete tuşları "Tam otonom" dışındaki modlarda sorulur.'),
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
      li('Ödeme, satın alma, rezervasyon gibi para harcatan işlemler, banka ve ödeme sitelerindeki onay düğmeleri ve hesap silme her modda, her seferinde sayfanın ekran görüntüsüyle birlikte onayınıza gelir. Gönderme, başvuru, silme ve indirme gibi geri dönüşü olmayabilecek öbür işlemler "Tam otonom" dışındaki modlarda sorulur.'),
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
    field('"Hey Feride" ile uyandırma', 'FerIDE açıkken (küçültülmüş olsa da) mikrofon dinlemede kalır. "Hey Feride" deyince Feride hemen "Evet, dinliyorum" der ve sizi dinler; '
      + 'bir süre konuşmazsanız yeniden beklemeye geçer. Ses bilgisayarınızdan çıkmaz, kaydedilmez. Konuşma tanıma motoru açık kalır (~1 GB ekran belleği).',
      check(!!v.wake_word, (x) => saveSettings({ voice: { wake_word: x } }), 'Etkin')),
    ...ownVoice(v, st.speaker),
    field('Her yerden çağırma', hotkeyNote(v), check(v.summon_hotkey !== false, (x) => saveSettings({ voice: { summon_hotkey: x } }), 'Etkin')),
    h('div', { class: 'small muted', style: { margin: '2px 0 10px' } },
      'Canlı sohbette görev sürerken konuşursanız söyledikleriniz görevi durdurmadan ajana ek talimat olarak gider. Hemen uygulanan sesli komutlar: '
      + '"dur", "sus", "yeni sohbet", "hangi modeli kullanıyorsun", "modeller neler", "Gemma modeline geç", "düşünmeyi aç / kapat", "düşünce seviyesini yüksek yap", "görüşürüz".'),
    field('Dene', null, h('button', { class: 'btn sm', disabled: !st.installed, onclick: () => import('./chat.js').then((c) => c.speak('Merhaba, ben Feride. Sesim düzgün geliyor mu?')) }, icon('volume'), 'Örnek cümle'))));
}

/** Ses ayırma: canlı sohbette yalnızca sesini tanıtan kişi dinlenir. */
function ownVoice(v, sp) {
  if (!sp) return [];
  const introduce = async () => { await (await import('./live.js')).introduce(); if (el?.isConnected && tab === 'voice') render(); };
  const forget = async () => {
    if (!(await confirmBox('Ses izini sil', 'Feride bu cihazda sesinizi unutacak ve canlı sohbette herkesi dinleyecek. İstediğiniz zaman yeniden tanıtabilirsiniz.', 'Sil', true))) return;
    try {
      await S.rpc.call('voice.forget');
      await saveSettings({ voice: { only_me: false } });
    } catch (e) { toast(e.message, 'err'); return; }
    (await import('./live.js')).speakerChanged({ enrolled: false });
    render();
  };
  const about = 'FerIDE\'yi bu cihazda kullanan kişinin sesi tanınır; canlı sohbette televizyon, sokak sesi ya da odadaki başka biri mesaja dönüşmez, izni de '
    + 'yalnızca o verebilir. Başkasının sözü ekranda görünür ve tek tıkla gönderilebilir. Ses kaydı saklanmaz; ses izi yalnızca bu cihazda durur, başka kullanıcı hesapları açamaz.';
  if (!sp.enrolled) return [field('Yalnızca beni dinle', about, h('button', { class: 'btn sm', onclick: introduce }, icon('mic'), 'Sesimi tanıt'))];
  return [
    field('Yalnızca beni dinle', about, h('div', { class: 'col', style: { gap: '6px' } },
      check(v.only_me, (x) => saveSettings({ voice: { only_me: x } }).then(render), 'Etkin'),
      h('div', { class: 'row', style: { gap: '6px' } },
        h('span', { class: 'small muted' }, `Sesiniz tanıtıldı (${relTime(sp.at)})`),
        h('button', { class: 'btn sm', onclick: introduce }, 'Yeniden tanıt'),
        h('button', { class: 'btn sm', onclick: forget }, icon('trash'), 'Ses izini sil')))),
    v.only_me ? field('Başkasıyla konuşurken sus', 'Odadaki birine seslendiğinizde ya da onunla konuştuğunuzda Feride bunun kendisine söylenmediğini anlamaya çalışır ve susar. '
      + 'Emin değilse yanıt verir; adını söylerseniz her zaman sizi dinler.', check(v.addressee !== false, (x) => saveSettings({ voice: { addressee: x } }), 'Etkin')) : null,
  ];
}

/** Her yerden çağırma kısayolunun açıklaması; kayıtlı kısayol masaüstü uygulamasından sonradan okunur. */
function hotkeyNote(v) {
  const el = h('span', {}, 'Kısayola basınca, hangi uygulamada olursanız olun Feride sizi dinlemeye başlar; konuşurken basarsanız susar (masaüstü uygulamasında).');
  if (v.summon_hotkey === false) return el;
  S.rpc.call('app.hotkey').then((r) => {
    if (r?.key) el.textContent = `${r.key}: hangi uygulamada olursanız olun Feride sizi dinlemeye başlar; konuşurken basarsanız susar.`
      + (r.key !== 'Ctrl+Alt+Boşluk' ? ' (Ctrl+Alt+Boşluk bu bilgisayarda başka bir uygulamada kayıtlı.)' : '');
    else if (r?.taken) el.textContent = 'Kısayol alınamadı: Ctrl+Alt+Boşluk, Windows+Alt+Boşluk ve Ctrl+Shift+Alt+F başka uygulamalarda kayıtlı. "Hey Feride" demeniz yeterli.';
  }).catch(() => {});
  return el;
}

// ---------------------------------------------------------------- Telegram
let tgBox = null;
let tgTimer = null;

/** Telegram durumu değişince (bağlandı, eşleşti…) yalnızca durum kutusu yenilenir; anahtar kutusuna yazılanlar korunur. */
export function onTelegram(st) {
  if (tgBox?.isConnected) renderTelegramBox(st);
}

async function telegram(body) {
  const configured = S.secretsSet.includes('telegram_bot_token');
  const tokenIn = h('input', { type: 'password', autocomplete: 'off', spellcheck: 'false', placeholder: configured ? '•••••• (kayıtlı)' : '123456789:AA…', style: { width: '360px', maxWidth: '100%' } });
  const saveToken = async () => {
    const v = tokenIn.value.trim();
    if (!v) { tokenIn.focus(); return; }
    try {
      await S.rpc.call('secrets.set', { key: 'telegram_bot_token', value: v });
      tokenIn.value = '';
      await saveSettings({ telegram: { enabled: true } });
      await loadSettings();
      toast('Bot anahtarı kaydedildi. Telegram\'a bağlanılıyor…', 'ok');
      render();
    } catch (e) { toast(e.message, 'err', 9000); }
  };
  tokenIn.addEventListener('keydown', (e) => { if (e.key === 'Enter') saveToken(); });
  const removeToken = async () => {
    if (!await confirmBox('Bot anahtarını sil', 'Telegram bağlantısı kapanır. Eşleştirilmiş hesaplar korunur; yeni bir anahtar girince yeniden kullanılır.', 'Sil', true)) return;
    await S.rpc.call('secrets.set', { key: 'telegram_bot_token', value: '' });
    await saveSettings({ telegram: { enabled: false } });
    await loadSettings();
    render();
  };
  tgBox = h('div', {}, h('div', { class: 'status-line' }, icon('loader', 'spin'), 'Okunuyor…'));
  body.append(h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', {}, 'Telegram\'dan Feride\'ye görev verin')),
    h('div', { class: 'small muted', style: { marginBottom: '10px' } },
      'Telefonunuzdaki Telegram\'dan Feride\'ye yazarak, sesli mesajla ya da fotoğrafla görev verin. Görevin durumu ve sonucu size Telegram\'da gelir; '
      + 'onay isteyen işlemleri oradan onaylarsınız. Görevler bu bilgisayarda, FerIDE açıkken çalışır.'),
    tgBox));
  const li = (...c) => h('li', { style: { marginBottom: '6px' } }, ...c);
  body.append(h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', {}, configured ? 'Bot anahtarı' : 'Kurulum (bir kez, yaklaşık 2 dakika)')),
    configured ? null : h('ol', { class: 'small', style: { margin: '0 0 12px', paddingLeft: '20px', lineHeight: '1.6' } },
      li('Telefonunuzda Telegram\'ı açın. Arama kutusuna ', h('b', {}, 'BotFather'), ' yazın ve adının yanında mavi onay işareti olan resmi hesabı açın.'),
      li(h('b', {}, 'Başlat'), '\'a (Start) basın, sonra ', h('b', { class: 'mono' }, '/newbot'), ' yazıp gönderin.'),
      li('BotFather sizden bir ad ister: örneğin ', h('b', {}, 'Feride'), ' yazın. Sonra bir kullanıcı adı ister: sonu ', h('b', {}, 'bot'), ' ile bitmeli, örneğin ', h('b', { class: 'mono' }, 'adiniz_feride_bot'), ' (alınmışsa başka bir ad deneyin).'),
      li('BotFather size uzun bir ', h('b', {}, 'anahtar'), ' verir (', h('span', { class: 'mono' }, '123456789:AAH…'), '). Bu anahtar botunuzun şifresidir; kimseyle paylaşmayın. '
        + 'Bilgisayara almanın en kolay yolu: bilgisayarda Telegram\'ı (masaüstü uygulaması ya da web.telegram.org) açıp BotFather sohbetinden kopyalamak.'),
      li('Anahtarı aşağıdaki kutuya yapıştırıp ', h('b', {}, 'Kaydet'), '\'e basın. Sonra yukarıdaki ', h('b', {}, 'Eşleştir'), ' düğmesine basın ve FerIDE\'nin gösterdiği 6 haneli kodu Telegram\'da kendi botunuza gönderin.')),
    h('div', { class: 'row', style: { gap: '6px', flexWrap: 'wrap' } }, tokenIn,
      h('button', { class: 'btn primary sm', onclick: saveToken }, icon('save'), 'Kaydet'),
      configured ? h('button', { class: 'btn sm danger', onclick: removeToken }, 'Sil') : null),
    configured ? h('div', { class: 'tiny muted', style: { marginTop: '6px' } }, 'Anahtarı değiştirmek için yenisini yapıştırıp Kaydet\'e basın. Anahtar ele geçtiyse BotFather\'da /revoke ile iptal edip yenisini buraya girin.') : null));
  const sl = (t) => h('li', {}, t);
  body.append(h('div', { class: 'section' }, h('div', { class: 'sh' }, h('h3', {}, 'Güvenlik')),
    h('ul', { class: 'small', style: { margin: '0', paddingLeft: '18px', lineHeight: '1.7' } },
      sl('Bot yalnızca eşleştirdiğiniz Telegram hesaplarını dinler; başkalarının mesajları yok sayılır. Grup sohbetlerinde çalışmaz.'),
      sl('Telegram\'dan gelen görevlerde de FerIDE\'nin izin modu geçerlidir. Onay gereken işlemler size Telegram\'da düğmeyle sorulur.'),
      sl('FerIDE kapalıyken gönderdiğiniz mesajlar sonradan çalıştırılmaz (10 dakikadan eski mesajlar).'),
      sl('Bilgisayarınızda dışarıya açık bir bağlantı noktası açılmaz; FerIDE Telegram\'a kendisi bağlanır.'),
      sl('Bot anahtarı bu bilgisayarda şifreli saklanır ve hiçbir yere yazılmaz.'),
      sl('Telegram mesajları Telegram\'ın sunucularından geçer ve uçtan uca şifreli değildir: şifre, kart numarası gibi bilgileri yazmayın. FerIDE ekran görüntülerini Telegram\'a göndermez.'))));
  await renderTelegramBox();
}

async function renderTelegramBox(st) {
  if (!tgBox?.isConnected) return;
  if (!st) st = await S.rpc.call('telegram.status').catch((e) => ({ state: 'error', error: e.message, users: [] }));
  clearInterval(tgTimer);
  const users = st.users || [];
  const badge = !st.configured ? h('span', { class: 'badge' }, 'Kurulmadı')
    : !st.enabled ? h('span', { class: 'badge' }, 'Kapalı')
      : st.state === 'connected' ? h('span', { class: 'badge ok' }, 'Bağlı')
        : st.state === 'connecting' ? h('span', { class: 'badge warn' }, 'Bağlanıyor…')
          : st.state === 'error' ? h('span', { class: 'badge err' }, 'Sorun var') : h('span', { class: 'badge' }, 'Kapalı');
  const botLink = () => (st.bot ? h('a', { href: '#', onclick: (e) => { e.preventDefault(); window.ferideOpenUrl(`https://t.me/${st.bot}`); } }, `@${st.bot}`) : null);
  const connected = st.configured && st.enabled && st.state === 'connected';
  let pairing;
  if (!st.configured) {
    pairing = h('div', { class: 'small muted' }, 'Önce aşağıdaki adımlarla bot anahtarını kaydedin.');
  } else if (st.pairing) {
    let left = st.pairing.expires_secs;
    const leftEl = h('span', {});
    const tickLeft = () => { leftEl.textContent = `${Math.floor(left / 60)}:${String(left % 60).padStart(2, '0')}`; };
    tickLeft();
    tgTimer = setInterval(() => { left -= 1; if (left <= 0 || !leftEl.isConnected) { clearInterval(tgTimer); if (leftEl.isConnected) renderTelegramBox(); return; } tickLeft(); }, 1000);
    pairing = h('div', { class: 'pair-box' },
      h('div', { class: 'pair-code mono' }, `${st.pairing.code.slice(0, 3)} ${st.pairing.code.slice(3)}`),
      h('div', { class: 'small' }, 'Telegram\'da botunuzu ', st.bot ? [botLink(), ' '] : null, 'açın, ', h('b', {}, 'Başlat'), '\'a basın ve bu kodu gönderin. Kalan süre: ', leftEl),
      h('button', { class: 'btn sm', onclick: () => S.rpc.call('telegram.pair_cancel').catch(() => {}) }, 'Vazgeç'));
  } else {
    pairing = h('div', { class: 'row', style: { gap: '8px', flexWrap: 'wrap' } },
      h('button', { class: `btn sm ${users.length ? '' : 'primary'}`, disabled: !connected, onclick: () => S.rpc.call('telegram.pair').catch((e) => toast(e.message, 'err')) }, icon('login'), users.length ? 'Başka bir hesap eşleştir' : 'Eşleştir'),
      h('span', { class: 'small muted' }, connected ? 'Telefonunuzdaki Telegram hesabını FerIDE\'ye bağlar.' : 'Eşleştirmek için önce bağlantının kurulması gerekiyor.'));
  }
  const userList = users.length
    ? h('div', { class: 'col', style: { gap: '4px' } }, users.map((u) => h('div', { class: 'row', style: { gap: '8px' } },
      icon('check'), h('span', { class: 'grow' }, u.name || String(u.id)),
      h('button', { class: 'btn sm ghost', onclick: async () => {
        if (!await confirmBox('Hesabı kaldır', `${u.name || u.id} artık Feride'ye Telegram'dan görev veremez.`, 'Kaldır', true)) return;
        S.rpc.call('telegram.remove_user', { id: u.id }).then(() => loadSettings()).catch((e) => toast(e.message, 'err'));
      } }, 'Kaldır'))))
    : h('div', { class: 'small muted' }, 'Henüz eşleştirilmiş hesap yok.');
  tgBox.innerHTML = '';
  // Not: DOM'un append'i null'ı "null" yazısına çevirir; boş öğeler h() ile sarılarak atlanır.
  tgBox.append(h('div', {},
    h('div', { class: 'row', style: { gap: '8px', marginBottom: '8px', flexWrap: 'wrap' } }, badge, botLink(),
      st.configured ? check(!!st.enabled, async (v) => { await saveSettings({ telegram: { enabled: v } }); renderTelegramBox(); }, 'Bağlantı açık') : null,
      st.configured && st.enabled && st.state === 'error' ? h('button', { class: 'btn sm', onclick: () => S.rpc.call('telegram.reconnect') }, icon('refresh'), 'Yeniden bağlan') : null),
    st.error && st.enabled ? h('div', { class: 'error-box' }, st.error) : null,
    field('Eşleştirme', null, pairing),
    field('Bağlı hesaplar', null, userList),
    users.length && connected ? field('Deneme', null, h('button', { class: 'btn sm', onclick: () => S.rpc.call('telegram.test').then((r) => toast(`Deneme mesajı gönderildi (${r.sent} hesap).`, 'ok')).catch((e) => toast(e.message, 'err')) }, icon('send'), 'Deneme mesajı gönder')) : null,
    users.length ? h('div', { class: 'small muted', style: { marginTop: '6px' } },
      'Telegram\'da komutlar: /yeni (yeni sohbet), /dur (görevi durdur), /durum, /gorevler (zamanlanmış görevler), /yardim. Görev sürerken yazdıklarınız ek talimat olarak iletilir.') : null));
}

// ---------------------------------------------------------------- zamanlanmış görevler
const DAY_SHORT = ['Pzt', 'Sal', 'Çar', 'Per', 'Cum', 'Cmt', 'Paz'];
const RESULT = { running: 'Çalışıyor', completed: 'Bitti', error: 'Hata ile bitti', cancelled: 'Durduruldu', loop: 'Döngüde durdu', repetition: 'Tekrarda durdu',
  max_steps: 'Adım sınırına ulaştı', length: 'Uzunluk sınırına takıldı', missed: 'Kaçırıldı (FerIDE kapalıydı)' };
const fmtLocal = (s) => (s ? new Date(s).toLocaleString('tr-TR', { day: '2-digit', month: '2-digit', year: 'numeric', hour: '2-digit', minute: '2-digit' }) : '');

export function onSchedules() {
  if (tab === 'schedules' && el?.isConnected && !document.querySelector('.modal-back')) render();
}

async function schedules(body) {
  let data;
  try { data = await S.rpc.call('schedule.list'); } catch (e) { body.append(h('div', { class: 'error-box' }, e.message)); return; }
  const tg = await S.rpc.call('telegram.status').catch(() => null);
  const sec = h('div', { class: 'section' },
    h('div', { class: 'sh' }, h('h3', { class: 'grow' }, 'Zamanlanmış görevler'),
      h('button', { class: 'btn primary sm', onclick: () => editSchedule(null, tg) }, icon('plus'), 'Yeni görev')),
    h('div', { class: 'small muted', style: { marginBottom: '10px' } },
      'Belirlediğiniz zamanda Feride\'nin kendiliğinden yapacağı işler: her sabah haber özeti, her pazartesi rapor, yarın 14:00\'te hatırlatma gibi. '
      + 'Her çalıştırma yeni bir sohbet açar; bitince bildirim gelir (isterseniz Telegram\'a da). Görevler FerIDE açıkken çalışır; o saatte kapalıysa bir sonraki açılışta çalıştırılabilir. '
      + 'Sohbette "her pazartesi 9\'da …" diyerek de ekleyebilirsiniz; onayınız sorulur ("Tam otonom" modunda sorulmadan eklenir).'));
  const list = data.schedules || [];
  if (!list.length) {
    sec.append(h('div', { class: 'empty' }, 'Henüz zamanlanmış görev yok.', h('br'),
      h('button', { class: 'btn sm', onclick: () => editSchedule(null, tg) }, icon('plus'), 'İlk görevi ekle')));
  } else {
    const listEl = h('div', {});
    for (const s of list) {
      const running = !!data.running?.[s.id];
      const result = running ? 'Çalışıyor…' : (RESULT[s.last_result] || s.last_result || '');
      const last = s.last_run
        ? h('div', { class: 'tiny muted' }, `Son çalışma: ${fmtLocal(s.last_run)}${result ? ` · ${result}` : ''}`,
          s.last_session ? [' · ', h('a', { href: '#', onclick: (e) => { e.preventDefault(); import('./chat.js').then((c) => c.load(s.last_session)); } }, 'Sohbeti aç')] : null)
        : h('div', { class: 'tiny muted' }, s.last_result === 'missed' ? RESULT.missed : 'Henüz çalışmadı');
      listEl.append(h('div', { class: `sched${s.enabled ? '' : ' off'}` },
        h('div', { class: 'grow' },
          h('div', { class: 'row', style: { flexWrap: 'wrap', gap: '6px' } }, h('b', {}, s.title),
            s.telegram ? h('span', { class: 'badge' }, 'Telegram\'a bildirir') : null,
            running ? h('span', { class: 'badge warn' }, 'Çalışıyor') : null),
          h('div', { class: 'small' }, s.describe, h('span', { class: 'muted' }, s.enabled ? (s.next_run ? ` · Sonraki: ${fmtLocal(s.next_run)}` : '') : ' · Kapalı')),
          h('div', { class: 'tiny muted sched-prompt' }, s.prompt),
          last),
        h('div', { class: 'sched-acts' },
          check(!!s.enabled, async (v) => { await S.rpc.call('schedule.save', { schedule: { id: s.id, enabled: v } }).catch((e) => toast(e.message, 'err', 8000)); render(); }, 'Açık'),
          h('button', { class: 'icon-btn', title: 'Şimdi çalıştır', disabled: running, onclick: async () => {
            try { const r = await S.rpc.call('schedule.run', { id: s.id }); toast('Görev başladı. Görmek için tıklayın.', 'ok', 6000, () => import('./chat.js').then((c) => c.load(r.session))); render(); } catch (e) { toast(e.message, 'err'); }
          } }, icon('play')),
          h('button', { class: 'icon-btn', title: 'Düzenle', onclick: () => editSchedule(s, tg) }, icon('edit')),
          h('button', { class: 'icon-btn', title: 'Sil', onclick: async () => {
            if (!await confirmBox('Görevi sil', `"${s.title}" zamanlanmış görevi silinsin mi? Daha önce açılan sohbetler kalır.`, 'Sil', true)) return;
            await S.rpc.call('schedule.delete', { id: s.id }).catch((e) => toast(e.message, 'err'));
            render();
          } }, icon('trash')))));
    }
    sec.append(listEl);
  }
  body.append(sec);
}

/** Zamanlanmış görev ekleme/düzenleme penceresi. */
function editSchedule(s, tg) {
  const w = s?.when || { kind: 'daily', time: '09:00' };
  const title = h('input', { type: 'text', value: s?.title || '', placeholder: 'Örn: Sabah haber özeti', style: { width: '100%' } });
  const prompt = h('textarea', { rows: 5, placeholder: 'Örn: Türkiye ve dünya gündeminden en önemli 5 haberi kaynaklarıyla birlikte kısa maddeler halinde özetle.', style: { width: '100%' } }, s?.prompt || '');
  const kind = h('select', {}, [['daily', 'Her gün'], ['weekly', 'Haftanın belirli günleri'], ['monthly', 'Her ay'], ['interval', 'Belirli aralıklarla'], ['once', 'Bir kez']]
    .map(([v, l]) => h('option', { value: v, selected: v === w.kind }, l)));
  const time = h('input', { type: 'time', value: w.time || '09:00' });
  const days = DAY_SHORT.map((d, i) => h('label', { class: 'check', style: { marginRight: '6px' } },
    h('input', { type: 'checkbox', value: String(i + 1), checked: (w.days || [1, 2, 3, 4, 5]).includes(i + 1) }), d));
  const dom = h('input', { type: 'number', min: 1, max: 31, value: w.day || 1, style: { width: '70px' } });
  const iv = w.minutes || 60;
  const ivUnit = h('select', {}, h('option', { value: '1', selected: iv % 60 !== 0 }, 'dakikada'), h('option', { value: '60', selected: iv % 60 === 0 }, 'saatte'));
  const ivNum = h('input', { type: 'number', min: 1, value: iv % 60 === 0 ? iv / 60 : iv, style: { width: '80px' } });
  const pad = (n) => String(n).padStart(2, '0');
  const tomorrow = new Date(Date.now() + 86400000);
  const defAt = `${tomorrow.getFullYear()}-${pad(tomorrow.getMonth() + 1)}-${pad(tomorrow.getDate())}T09:00`;
  const at = h('input', { type: 'datetime-local', value: (w.at || defAt).slice(0, 16) });
  const catchUp = h('input', { type: 'checkbox', checked: s ? s.catch_up !== false : true });
  const tgPaired = !!(tg?.configured && tg?.users?.length);
  const toTg = h('input', { type: 'checkbox', checked: s ? !!s.telegram : tgPaired, disabled: !tgPaired && !s?.telegram });
  const preview = h('div', { class: 'small muted', style: { minHeight: '18px' } });
  const whenRow = h('div', { class: 'row', style: { gap: '8px', flexWrap: 'wrap', alignItems: 'center' } });
  const currentWhen = () => {
    switch (kind.value) {
      case 'weekly': return { kind: 'weekly', days: days.map((l) => l.firstChild).filter((c) => c.checked).map((c) => Number(c.value)), time: time.value };
      case 'monthly': return { kind: 'monthly', day: Number(dom.value) || 1, time: time.value };
      case 'interval': return { kind: 'interval', minutes: Math.round((Number(ivNum.value) || 0) * Number(ivUnit.value)) };
      case 'once': return { kind: 'once', at: at.value };
      default: return { kind: 'daily', time: time.value };
    }
  };
  let pv = 0;
  const updatePreview = async () => {
    const my = ++pv;
    const r = await S.rpc.call('schedule.preview', { when: currentWhen() }).catch((e) => ({ ok: false, error: e.message }));
    if (my !== pv) return;
    preview.style.color = r.ok ? '' : 'var(--err)';
    preview.textContent = r.ok ? `${r.describe}${r.next?.length ? ` · Sonraki: ${r.next.join(', ')}` : ' · Bu zaman geçmişte kaldı'}` : r.error;
  };
  const layout = () => {
    whenRow.innerHTML = '';
    const k = kind.value;
    whenRow.append(kind);
    if (k === 'weekly') whenRow.append(h('span', {}, days), h('span', { class: 'small muted' }, 'saat'), time);
    else if (k === 'monthly') whenRow.append(h('span', { class: 'small muted' }, 'ayın'), dom, h('span', { class: 'small muted' }, '. günü, saat'), time);
    else if (k === 'interval') whenRow.append(h('span', { class: 'small muted' }, 'her'), ivNum, ivUnit, h('span', { class: 'small muted' }, 'bir'));
    else if (k === 'once') whenRow.append(at);
    else whenRow.append(h('span', { class: 'small muted' }, 'saat'), time);
    updatePreview();
  };
  kind.addEventListener('change', layout);
  for (const x of [time, dom, ivNum, ivUnit, at]) x.addEventListener('change', updatePreview);
  for (const d of days) d.firstChild.addEventListener('change', updatePreview);
  layout();
  const body = h('div', { class: 'col', style: { gap: '10px' } },
    h('div', { class: 'col', style: { gap: '4px' } }, h('b', { class: 'small' }, 'Ad'), title),
    h('div', { class: 'col', style: { gap: '4px' } }, h('b', { class: 'small' }, 'Ne yapılsın?'),
      h('div', { class: 'tiny muted' }, 'Feride bu metni o saatte, yeni bir sohbette görev olarak alır; bu pencereyi görmez. Ne istediğinizi açık ve eksiksiz yazın.'), prompt),
    h('div', { class: 'col', style: { gap: '4px' } }, h('b', { class: 'small' }, 'Ne zaman?'), whenRow, preview),
    h('label', { class: 'check' }, catchUp, 'FerIDE o saatte kapalıysa bir sonraki açılışta çalıştır'),
    h('label', { class: 'check', title: tgPaired ? '' : 'Önce Ayarlar → Telegram\'dan hesabınızı eşleştirin.' }, toTg,
      tgPaired ? 'Sonucu ve onay isteklerini Telegram\'a da gönder' : 'Sonucu Telegram\'a da gönder (önce Ayarlar → Telegram\'dan eşleştirin)'));
  let saving = false;
  const m = modal({
    title: s ? 'Zamanlanmış görevi düzenle' : 'Yeni zamanlanmış görev',
    wide: true,
    body,
    actions: [{ label: 'Vazgeç' }, { label: 'Kaydet', cls: 'primary', run: () => {
      if (saving) return false;
      if (!prompt.value.trim()) { toast('Ne yapılacağını yazın.', 'warn'); prompt.focus(); return false; }
      saving = true;
      const schedule = { id: s?.id || null, title: title.value.trim(), prompt: prompt.value, when: currentWhen(), catch_up: catchUp.checked, telegram: toTg.checked };
      if (!s) schedule.enabled = true;
      S.rpc.call('schedule.save', { schedule })
        .then(() => { m.close(); toast('Kaydedildi', 'ok'); render(); })
        .catch((e) => { saving = false; toast(e.message, 'err', 8000); });
      return false;
    } }],
  });
}
