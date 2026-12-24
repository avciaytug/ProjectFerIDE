// Canlı sesli sohbet: dinle → yazıya çevir → ajana gönder → yanıtı cümle cümle seslendir → yeniden dinle.
//
// "Hey Feride" (bekleme kipi): canlı sohbet kapalıyken mikrofon açık kalır ve yalnızca uyandırma sözcüğü aranır.
// Duyulunca Feride hemen yanıt verir ("Evet, dinliyorum") ve dinlemeye geçer; bir süre konuşulmazsa beklemeye döner.
// Görev sürerken söylenenler görevi durdurmaz, ajana ek talimat olarak gider; "dur" demek durdurur. Kısa sesli
// komutlar (dur, sus, yeni sohbet, model değiştir…) ajana gitmeden hemen uygulanır.
// Her şey yerelde çalışır: konuşma algılama tarayıcıda, Whisper ve Türkçe ses FerIDE'nin ses sunucularında.
import { S, renderStatusbar, saveSettings } from '../app.js';
import { h, icon, toast, confirmBox, basename, store } from '../util.js';
import { Mic, Player, clearSpeech, encodeWav, levelDb, voicing, bytesToB64 } from '../audio.js';
import { tailOf, matchWake, findWake, voiceCommand, pickModel, norm, spokenDuration, approvalAnswer, echoOf } from '../voicecmd.js';
import * as Chat from './chat.js';
import * as Think from '../thinking.js';

let L = null;
let wakeError = '';
let syncing = null;
let retry = { n: 0, timer: 0 };

const STATE_LABEL = {
  preparing: 'Hazırlanıyor…',
  standby: '"Hey Feride" bekleniyor',
  listening: 'Dinliyorum',
  hearing: 'Seni duyuyorum…',
  transcribing: 'Anlamaya çalışıyorum…',
  thinking: 'Düşünüyor…',
  speaking: 'Konuşuyor',
  approval: 'Onayın gerekiyor',
  muted: 'Mikrofon kapalı',
};

// Whisper'ın gürültüde uydurduğu cümleleri sunucu siler (voice.rs, clean_transcript); burada söz sayılmayacak kırıntılar da
// elenir. Karşılaştırma norm ile: düz arama büyük "İ"yi "i" saymadığından "İzlediğiniz için teşekkür ederim" kullanıcının
// sözü sanılıyordu.
const INVENTED = /^(altyazi( m( k)?)?|altya|muzik|www .*|(izlediginiz|dinlediginiz) icin tesekkur\p{L}*( ederi[mz])?|hm+|i{2,}|e{2,})$/u;
// "Teşekkürler" hem uydurulur hem gerçekten söylenir: yeterince insan sesi duyulduysa söylenmiştir.
const meaningful = (t, voicedMs = 0) => {
  const s = norm(t);
  return !!s && !INVENTED.test(s) && (voicedMs >= 350 || s !== 'tesekkurler');
};
// Bir ses çerçevesinin insan sesine benzerliği (bkz. voicing): kesin insan sesi ve zayıf insan sesi. Feride'nin sözünü ancak
// kesin ses keser. "Evet", "sus" gibi kısa sözlerde ise kesin ses birkaç çerçeve sürer: yalnızca ona bakılınca altı
// "evet"ten biri sessizce atılıyordu; söz mü gürültü mü kararı zayıf sesle verilir.
const VOICED = 0.5;
const SOFT = 0.4;
const MIN_HUMAN_MS = 60;
// En kısa söz: kısık sesle söylenen "dur" ya da "iptal" 150-200 ms duyuluyor.
const MIN_SPEECH_MS = 150;

// Bekleme kipi: ses kısa bir sessizlikle bitince parça denetlenir. Uzun ve kesintisiz seste (müzik, TV, uzun
// konuşma) parçanın bitmesi beklenmez: her 3 saniyede son ~3,6 saniye denetlenir.
const WAKE_END_MS = 450;
const WAKE_STEP_MS = 3000;
const WAKE_WIN_MS = 3600;
const WAKE_MAX_MS = 12000;
// Gürültü tabanı için geçmiş: ~5 saniyelik ses düzeyi.
const HIST_FRAMES = 240;
// Feride konuşurken araya girmek için insan sesi en az 300 ms sürmeli; "dur" ve "sus" bundan kısadır ("sus"un çoğu
// fısıltı gibidir). Kısa sözler Feride susturulmadan yazıya çevrilir, yalnızca bu komutlardan biriyse uygulanır (bkz.
// shortWord).
const WORD_MIN_MS = 120;
const WORD_VOICED_MS = 40;
const WORD_END_MS = 180;
const WORD_MAX_MS = 1300;
// Uyandırmayla ya da kısayolla açılan sohbet bu kadar sessizlikten sonra beklemeye döner.
const IDLE_MS = 20000;
// Yanıt bu kadar gecikirse (model yükleniyor, uzun sohbet geçmişi işleniyor, yavaş model) Feride bir kez sesli bilgi
// verir: kullanıcı duyulmadığını sanmasın.
const WAIT_NOTICE_MS = 5000;
// Araç kullanırken (internette arama, dosya işleri) uzun süre sessiz kalınmaz: iş başlayınca, sonra iki kez daha kısa bilgi
// verilir; ondan sonra iş bitene kadar susulur.
const WORK_MS = 1000;
const STILL_MS = 20000;
const LONG_MS = 45000;
// Sesli soru başka bir sohbetin süren işini bekliyorsa (yerel model aynı anda tek iş yapar) bu kadar sonra söylenir.
const BUSY_NOTICE_MS = 2500;
// Söylenen yazıya döküldüğünde kullanıcı yeniden konuşmaya başlamışsa metin en çok bu kadar bekletilir: duraklayarak
// söylenen iki parça tek mesaj olur.
const HOLD_MS = 2500;
// Anlaşılamayan ses: sayıldığı süre, kullanıcının konuşmasının beklendiği süre ve sesli uyarıdan önceki sessizlik (bkz.
// missedSpeech).
const MISSED_MS = 120000;
const EXPECT_MS = 20000;
const QUIET_MS = 3500;
// Ortamdan söz olmayan ya da yabancı bir ses geldikten sonra bu süre boyunca her kaydın diline bakılır (bkz. hear).
const NOISY_MS = 120000;
const NOISE_MS = 2500; // baştaki ~0,45 ve sondaki en çok 0,8 sn sessizlikle birlikte: öksürük ve kapı sesi sayılmaz
const SLOW_STT_MS = 2500; // çeviri bu kadar sürüyorsa (oyun ekran kartını dolduruyor) net söz ayrıca bekletilmez
// Türkçe olma olasılığı bu aralıktaysa karar kuşkuludur (voice.rs LANGUAGE_*): gürültülü ortamda ilki elenir, ama bir dakika
// içinde yinelenen ya da sürdürülen söz kabul edilir. Ölçü kiminin sesinde düşük çıkabilir; Feride ona sağır kalmamalı.
const DOUBT = [0.005, 0.05];
const DOUBT_MS = 60000;
// Bir "evet" bunun altındaysa ya da diline bakılamadıysa izin sayılmadan önce soru yinelenir (ölçüldü: yakından söylenende en
// az 0,036; oyun seslerinin hemen hepsinde ve "Yap." yazılabilen İngilizce "yep"te bundan düşük).
const SURE_YES = 0.03;
const MAX_ASKS = 3; // anlaşılmayan izin yanıtında sorunun sesli yinelenme sayısı
const ASK_MS = 2000; // …ve yinelenmeden önce beklenen sessizlik
// Sesi geç veren hoparlörden (Bluetooth, televizyon) gelen son sözcükler, Feride sustuktan en çok bu kadar sonra biter.
const TAIL_MS = 500;
// "Hey Feride" dinleyicisi açılamadıysa (mikrofon başka programda, bellek dolu…) yeniden denemeler (sn).
const RETRY_S = [15, 30, 60, 120, 300];

// Hemen çalınan kısa yanıtlar (önceden seslendirilip saklanır): uyandırılınca, ek talimat alınınca, yanıt gecikince, iş
// başlayınca ve uzayınca.
const CLIPS = {
  ack: ['Evet, dinliyorum.', 'Efendim?', 'Buyur, seni dinliyorum.', 'Hıhı, dinliyorum.', 'Evet?'],
  ok: ['Tamam.', 'Anladım.'],
  wait: ['Bir saniye, düşünüyorum.', 'Hmm, bir saniye.'],
  work: ['Hemen bakıyorum.', 'Bir bakayım.'],
  still: ['Hâlâ üzerinde çalışıyorum.'],
  long: ['Bu iş biraz uzun sürecek. Bitince haber veririm.'],
};
// Onay sorusu "evet", "hayır", "tamam" gibi yanıt sözleri içermez: hoparlörden kaçan ses onay sayılmasın.
const APPROVAL_TEXT = 'Bu işlem için iznin gerekiyor.';
let clips = { key: '' };
let clipsBusy = null;

/** Canlı sohbet ekranı açık mı (bekleme kipi sayılmaz). */
export const isActive = () => !!L && L.mode === 'active';

/** Durum çubuğu için: off | starting | standby | active | error */
export function wakeState() {
  if (!S.settings?.voice?.wake_word) return 'off';
  if (wakeError) return 'error';
  if (!L || L.state === 'preparing') return 'starting';
  return L.mode;
}
export const wakeErrorText = () => wakeError;

/** Canlı sohbeti açar (düğme, Ctrl+Shift+V ya da her yerden çağırma kısayolu). */
export async function open({ via = 'manual' } = {}) {
  if (L?.mode === 'active') return;
  if (L?.mode === 'standby') { activate({ via }); return; } // ses motorları hâlâ yükleniyorsa da: ilk söz bekletilir
  if (!(await ready(true))) return;
  await boot('active', via);
}

/** Kapatır; "Hey Feride" açıksa mikrofon bekleme kipinde kalır. */
export function close() {
  if (!L) return;
  if (L.mode === 'active' && S.settings?.voice?.wake_word && !wakeError) { toStandby(false); return; }
  teardown();
}

/** Her yerden çağırma kısayolu (Ctrl+Alt+Boşluk ya da yedeği): dinlemeye geçer; Feride konuşuyorsa susturur; dinliyorsa kapatır. */
export function summon() {
  if (L?.mode === 'active') {
    if (L.player.busy || L.pendingTts) {
      stopSpeaking(false);
      if (Chat.isRunning()) L.hush = 'run';
      L.player.chime('ok');
      setState(L.agentDone ? 'listening' : 'thinking');
      return;
    }
    if (L.state === 'listening') { L.player.chime('bye'); close(); }
    return;
  }
  open({ via: 'summon' });
}

/** "Hey Feride" ayarına göre bekleme kipini başlatır ya da kapatır (açılışta ve ayar değişince). */
export function syncStandby() {
  if (syncing) { syncing.again = true; return syncing.p; }
  const run = async () => {
    if (!S.settings?.voice?.wake_word) {
      wakeError = '';
      if (L?.mode === 'standby') teardown();
      renderStatusbar();
      return;
    }
    if (L) { if (L.warm) prepareClips(); renderStatusbar(); return; }
    wakeError = '';
    renderStatusbar();
    if (await ready(false)) {
      if (await boot('standby', 'wake')) retry.n = 0;
      else retryStandby();
    }
    renderStatusbar();
  };
  syncing = { again: false };
  syncing.p = run().catch(() => {}).finally(() => {
    const again = syncing?.again;
    syncing = null;
    if (again) syncStandby();
  });
  return syncing.p;
}

/** Dinleyici açılamadı: bir süre sonra kendiliğinden yeniden denenir (eskiden FerIDE yeniden açılana dek sağır kalırdı). */
function retryStandby() {
  clearTimeout(retry.timer);
  const s = RETRY_S[Math.min(retry.n++, RETRY_S.length - 1)];
  retry.timer = setTimeout(() => { if (!L && S.settings?.voice?.wake_word) syncStandby(); }, s * 1000);
}

async function ready(interactive) {
  let st;
  try { st = await S.rpc.call('voice.status'); } catch (e) {
    if (interactive) toast(e.message, 'err'); else wakeError = e.message;
    return false;
  }
  if (!st.installed) {
    if (!interactive) { wakeError = 'Ses paketi kurulu değil (Ayarlar > Ses > Kur).'; return false; }
    window.ipc?.postMessage('show');
    const ok = await confirmBox('Canlı sohbet', 'Canlı sesli sohbet için ses paketi (Whisper konuşma tanıma + Türkçe ses) gerekir. '
      + 'Paket bilgisayarına kurulur ve tamamen yerel çalışır (yaklaşık 1,7 GB).\n\nŞimdi kurulsun mu?', 'Kur');
    if (ok) {
      S.rpc.call('setup.install', { ids: ['voice'] }).catch((e) => toast(e.message, 'err'));
      import('./setup.js').then((m) => m.open());
    }
    return false;
  }
  if (interactive && !modelChosen()) {
    window.ipc?.postMessage('show');
    toast('Önce bir model seçin.', 'warn');
    import('./models.js').then((m) => m.open());
    return false;
  }
  return true;
}

const modelChosen = () => S.settings?.provider?.kind === 'openai' || !!S.settings?.model?.selected || S.model?.state === 'ready';

function newState(mode, via) {
  return {
    mode, via, state: 'preparing', muted: false, mic: new Mic(), player: new Player(), gen: 0,
    floor: -60, inSpeech: false, loudMs: 0, silenceMs: 0, uttMs: 0, utt: [], pre: [], preMs: 0, peakDb: -100,
    frameMs: 21, micDb: -100, raf: 0, text: '', inCode: false, codeSaid: false, pendingTts: 0,
    ttsChain: Promise.resolve(), agentDone: true, approval: null, bargeIn: store('live.bargein') !== false,
    lastActivity: performance.now(), quietUntil: 0, greetUntil: 0, checking: false, queued: null, seg: null,
    spec: null, hush: false, warm: false, closeAfterSpeech: false, ignoreRun: false, waitingSend: false, holdMs: 0, workSub: '',
    hist: new Float32Array(HIST_FRAMES), histN: 0, wakeInside: false, uttId: 0, stab: false, stabAt: 0, stabKey: null,
    vst: null, voiced: false, soft: false, voicedMs: 0, softMs: 0, lastVoicedMs: 0, preV: [], waitAt: 0, waitSaid: false, prog: null,
    // Yazıya çevirme: süren iş sayısı, sonuçların sırası, gönderim sırası, bekletilen metin; `sess` her canlı sohbette artar.
    sttPending: 0, stt: Promise.resolve(), sends: Promise.resolve(), held: null, sess: 0,
    // Feride konuşurken söylenmekte olan kısa söz, onun çevrilmesi ve sırada bekleyen (bkz. shortWord).
    word: null, wordBusy: false, wordNext: null,
    // Süren araç işi ({at, told}), son sesin bittiği an ve bu turda bir şey söylendi mi (bkz. waitNotice).
    work: null, soundAt: 0, spoke: false,
    missed: [], missedSaid: false, note: null, frameAt: 0, still: 0, watch: 0,
    // Seslendirme: söylenmekte olan cümleler, kesilince kalanlar, son söylenenler (yankı denetimi), gürültüyle kesilme sayısı.
    saying: [], resume: [], said: [], cuts: 0, overPlay: false, playedAt: -TAIL_MS, bleed: 0, uttApproval: null, clip: false,
    noisyAt: -NOISY_MS, doubtAt: -DOUBT_MS, asks: 0, unsure: false, unclear: false,
  };
}

async function boot(mode, via) {
  L = newState(mode, via);
  const me = L;
  if (mode === 'active') { buildUi(); setState('preparing'); }
  me.player.onIdle = () => { if (L === me) { me.lastActivity = me.soundAt = performance.now(); maybeListen(); } };
  me.player.onStart = () => { if (L === me && me.state !== 'approval') setState('speaking'); };
  try {
    await openMic(me);
  } catch (e) {
    if (me.mode === 'active') toast(`Mikrofona erişilemedi: ${e.message}`, 'err', 8000);
    else wakeError = `Mikrofon açılamadı: ${e.message}`;
    if (L === me) teardown();
    return false;
  }
  if (L !== me) { me.mic.stop(); return false; }
  watchMic(me);
  // Ses motorları yüklenirken de dinlenir: ilk söz motor hazır olur olmaz yazıya dökülür, kullanıcı beklemez.
  if (me.mode === 'active') {
    if (!me.sess) { enterActive(); if (via !== 'manual') greet(); } // sess > 0: beklerken düğmeyle açıldı, selam verildi
    if (L.state === 'listening') setSub('Konuşabilirsin; ses motorları bu sırada yükleniyor.');
  }
  try {
    const vs = await S.rpc.call('voice.warmup');
    // Kadın sesi (Ahenk Cep) yüklenemediyse sunucu erkek sese düşer; bunu sessizce yapma.
    if ((S.settings?.voice?.voice || 'female') === 'female' && vs?.voices && vs.voices.female === false && !store('live.female_warned')) {
      store('live.female_warned', true);
      toast("Feride'nin kadın sesi kurulu değil; şimdilik erkek sesle konuşuyorum. Ayarlar > Ses > Güncelle ile kurabilirsin.", 'warn', 12000);
    }
    if (vs?.server_replaced && !store('live.replaced_warned')) {
      store('live.replaced_warned', true);
      toast('Konuşma tanımaya sonradan eklenen süzgeç söylediklerinin çoğunu atıyordu. FerIDE artık kendi özgün konuşma tanımasını '
        + 'kullanıyor; eklenen dosyalar silinmedi.', 'warn', 15000);
    }
    if (vs?.error) toast(`Şu an sesli yanıt veremiyorum, yanıtlar ekranda görünecek: ${vs.error}`, 'warn', 10000);
  } catch (e) {
    if (L !== me) return false;
    if (me.mode === 'active') toast(`Konuşma tanıma başlatılamadı: ${e.message}`, 'err', 10000);
    else wakeError = `Konuşma tanıma başlatılamadı: ${e.message}`;
    teardown();
    return false;
  }
  if (L !== me) return false;
  me.warm = true;
  prepareClips();
  if (me.mode === 'active') { if (me.state === 'listening') setState('listening'); } else setState('standby');
  renderStatusbar();
  return true;
}

async function openMic(me) {
  me.mic = new Mic();
  await me.mic.start(onFrame);
  me.frameMs = (1024 / me.mic.rate) * 1000;
  me.frameAt = performance.now();
  me.mic.onEnded = () => {
    if (L !== me) return;
    if (me.mode === 'standby') wakeError = 'Mikrofon bağlantısı kesildi; yeniden deneniyor…';
    teardown();
    setTimeout(() => { wakeError = ''; syncStandby(); }, 4000);
  };
}

/** Mikrofon akışı sessizce durduysa (uykudan dönüş, ses aygıtı ya da Windows ses hizmeti değişti) yeniden açar. */
function watchMic(me) {
  clearInterval(me.watch);
  me.watch = setInterval(async () => {
    if (L !== me) { clearInterval(me.watch); return; }
    if (performance.now() - me.frameAt < 5000) { me.still = 0; return; }
    // Pencere kısa süre donduysa bekleyen ses parçaları birazdan işlenir: bir denetim daha beklenir.
    if (++me.still < 2) return;
    me.still = 0;
    me.frameAt = performance.now();
    me.mic.onEnded = null;
    me.mic.stop();
    try { await openMic(me); if (L !== me) me.mic.stop(); else me.mic.setMuted(me.muted); } catch (e) {
      if (L !== me) return;
      const active = me.mode === 'active';
      teardown();
      if (active) toast(`Mikrofon bağlantısı kesildi: ${e.message}`, 'err', 8000);
      wakeError = `Mikrofon açılamadı: ${e.message}`;
      renderStatusbar();
      retryStandby();
    }
  }, 3000);
}

function teardown() {
  if (!L) return;
  const l = L;
  L = null;
  if (l.mode === 'active') released();
  clearInterval(l.watch);
  cancelAnimationFrame(l.raf);
  l.mic.stop();
  l.player.close();
  l.el?.remove();
  if (l.onKey) document.removeEventListener('keydown', l.onKey, true);
  renderStatusbar();
}

/** Canlı sohbet kapandı: başka sohbetlerdeki işler modeli beklemeden kullanabilir. */
function released() {
  S.rpc.call('voice.released').catch(() => {});
}

/** Bekleme kipinden canlı sohbete geç (uyandırma sözcüğü ya da kısayol). */
function activate({ via = 'wake', command = '' } = {}) {
  if (!L || L.mode !== 'standby') return;
  L.mode = 'active';
  L.via = via;
  L.seg = null;
  L.queued = null;
  buildUi();
  enterActive();
  if (L.inSpeech) setState('hearing');
  renderStatusbar();
  if (command) {
    L.player.chime('ok');
    handleText(command);
    return;
  }
  greet();
}

function enterActive() {
  L.sess++;
  L.held = null;
  L.note = null;
  L.resume = [];
  L.cuts = 0;
  L.agentDone = !Chat.isRunning();
  L.lastActivity = performance.now();
  // Sistem istemini ve geçmişi modele şimdiden işlet: ilk cümleye yanıt beklemeden gelsin.
  if (L.agentDone && modelChosen()) Chat.prepare(true);
  setState(L.agentDone ? 'listening' : 'thinking');
  tick();
}

/** Uyandırılınca: hemen kısa bir ses, ardından "Evet, dinliyorum" (kullanıcı konuşmayı sürdürüyorsa yalnızca ses). */
function greet() {
  if (!L) return;
  L.player.chime('wake');
  if (!L.inSpeech && L.warm) playClip('ack');
}

function toStandby(bye) {
  if (!L || L.mode !== 'active') return;
  if (bye) L.player.chime('bye');
  stopSpeaking(false);
  released();
  cancelAnimationFrame(L.raf);
  L.el?.remove();
  if (L.onKey) document.removeEventListener('keydown', L.onKey, true);
  Object.assign(L, {
    el: null, onKey: null, mode: 'standby', via: 'wake', approval: null, hush: false, spec: null, seg: null,
    closeAfterSpeech: false, inSpeech: false, utt: [], uttMs: 0, silenceMs: 0, loudMs: 0, wakeInside: false,
    waitAt: 0, prog: null, held: null, work: null, word: null,
  });
  if (L.muted) { L.muted = false; L.mic.setMuted(false); }
  setState(L.warm ? 'standby' : 'preparing');
}

// ---------------------------------------------------------------- arayüz
function buildUi() {
  const orb = h('button', { class: 'live-orb', title: 'Konuşmasını kes / dinlemeye geç', onclick: interrupt },
    h('span', { class: 'core' }), h('span', { class: 'ring r1' }), h('span', { class: 'ring r2' }));
  const label = h('div', { class: 'live-state' });
  const sub = h('div', { class: 'live-sub muted small' });
  const you = h('div', { class: 'live-you' });
  const her = h('div', { class: 'live-her' });
  const approvalBox = h('div', { class: 'live-approval hidden' });
  const muteBtn = h('button', { class: 'live-btn', title: 'Mikrofonu kapat/aç (M)', onclick: toggleMute }, icon('mic'));
  const stopBtn = h('button', { class: 'live-btn', title: 'Sözünü kes (Boşluk)', onclick: interrupt }, icon('stop'));
  const endBtn = h('button', { class: 'live-btn end', title: 'Canlı sohbeti bitir (Esc)', onclick: close }, icon('x'));
  const barge = h('input', { type: 'checkbox', checked: L.bargeIn, onchange: (e) => { L.bargeIn = e.target.checked; store('live.bargein', L.bargeIn); } });
  const modelName = S.settings?.provider?.kind === 'openai' ? S.settings.provider.model : (S.model?.model_name || basename(S.settings?.model?.selected || '').replace(/\.gguf$/i, ''));
  const el = h('div', { class: 'live' },
    h('div', { class: 'live-top' },
      h('span', { class: 'live-badge' }, h('span', { class: 'dot ok' }), 'Canlı'),
      L.via === 'wake' ? h('span', { class: 'live-wake tiny' }, '"Hey Feride"') : null,
      h('span', { class: 'muted small nowrap grow' }, modelName || ''),
      h('button', { class: 'icon-btn', title: 'Kapat (Esc)', onclick: close }, icon('x'))),
    h('div', { class: 'live-stage' }, orb, label, sub),
    h('div', { class: 'live-transcript' }, you, her),
    approvalBox,
    h('div', { class: 'live-controls' }, muteBtn, stopBtn, endBtn),
    h('div', { class: 'live-hint tiny muted' }, 'Görev sürerken konuşursan söylediğin ajana ek talimat olarak gider; "dur" dersen durur. '
      + 'Sesli komutlar: "sus", "kapat" ya da "görüşürüz", "yeni sohbet", "modeller neler", "… modeline geç", "düşünmeyi aç/kapat", "diğer işi durdur".'),
    h('label', { class: 'check tiny muted live-opt', title: 'Açıkken Feride konuşurken konuşmaya başlarsan susar. Hoparlör sesi mikrofona kaçıp kendi sözünü kesiyorsa kapat ya da kulaklık kullan.' },
      barge, 'Konuşurken sözünü kesebileyim'));
  Object.assign(L, { el, orb, label, sub, you, her, approvalBox, muteBtn });
  L.onKey = (e) => {
    if (!L || L.mode !== 'active') return;
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); }
    const typing = /input|textarea|select/i.test(document.activeElement?.tagName || '');
    if (!typing && e.key === ' ') { e.preventDefault(); interrupt(); }
    if (!typing && (e.key === 'm' || e.key === 'M')) { e.preventDefault(); toggleMute(); }
  };
  document.addEventListener('keydown', L.onKey, true);
  document.getElementById('agentpanel').append(el);
}

function setState(s) {
  if (!L) return;
  const prev = L.state;
  L.state = s;
  if (!L.el) { if (prev !== s) renderStatusbar(); return; } // bekleme kipinde ekran yok
  L.el.dataset.state = L.muted && (s === 'listening' || s === 'hearing') ? 'muted' : s;
  L.label.textContent = L.muted && s === 'listening' ? STATE_LABEL.muted : STATE_LABEL[s] || s;
  if (s === 'listening') setSub(idleSub());
  if (s === 'thinking' && prev !== 'thinking') setSub(L.workSub || '');
  if (s === 'hearing' || s === 'transcribing') setSub('');
  if (s === 'approval') {
    // Uzun söz tek sözcükten daha iyi anlaşılır. Bunu Feride sesli önermez: kendi sesinin yankısı izin sanılmasın.
    setSub(L.unclear ? 'Anlayamadım. "Evet, izin veriyorum" ya da "hayır" de, veya aşağıdan seç.'
      : '"Evet" ya da "hayır" de, veya aşağıdan seç.');
  }
  if (s === 'speaking') setSub(L.bargeIn ? 'Araya girmek için konuşmaya başla ya da küreye dokun.' : 'Susturmak için küreye dokun.');
}

function setSub(t) { if (L?.sub) L.sub.textContent = t; }

/** Ekranı o anki gerçek duruma getirir (kullanıcı konuşuyor mu, söz çevriliyor mu, Feride konuşuyor mu…). */
function settle() {
  setState(L.approval ? 'approval' : L.inSpeech ? 'hearing' : L.sttPending ? 'transcribing' : L.player.busy ? 'speaking'
    : L.agentDone ? 'listening' : 'thinking');
}

/** Dinlerken gösterilen satır: kısa süreli bir not (ör. "duydum ama anlayamadım") varsa o. */
function idleSub() {
  if (L.muted) return 'Konuşmak için mikrofonu aç (M).';
  return L.note && performance.now() < L.note.until ? L.note.text : 'Konuşabilirsin.';
}

function toggleMute() {
  if (!L || L.mode !== 'active') return;
  L.muted = !L.muted;
  L.mic.setMuted(L.muted);
  L.muteBtn.classList.toggle('off', L.muted);
  L.muteBtn.innerHTML = '';
  L.muteBtn.append(icon(L.muted ? 'micOff' : 'mic'));
  if (L.muted && L.inSpeech) { L.inSpeech = false; L.utt = []; L.spec = null; }
  setState(L.state === 'hearing' ? 'listening' : L.state);
}

function tick() {
  if (!L || !L.el) return;
  cancelAnimationFrame(L.raf);
  const speaking = L.player.busy;
  const db = speaking ? L.player.level() : (L.muted ? -100 : L.micDb);
  const lvl = Math.max(0, Math.min(1, (db + 60) / 45));
  L.lvl = (L.lvl || 0) * 0.7 + lvl * 0.3;
  L.orb.style.setProperty('--lvl', L.lvl.toFixed(3));
  L.raf = requestAnimationFrame(tick);
}

// ---------------------------------------------------------------- konuşma algılama
// Ses çerçeveleri (~21 ms) mikrofon iş parçacığından gelir; zamanlayıcı kullanılmaz, böylece pencere küçültülmüşken
// de (arka planda zamanlayıcılar yavaşlatılır) gecikmeden çalışır.
function onFrame(f) {
  if (!L) return;
  L.frameAt = performance.now();
  const db = levelDb(f);
  L.micDb = db;
  const ms = L.frameMs;
  // İnsan sesine benzerlik (perdeli titreşim): uğultu, hışırtı ve tıkırtı konuşma sayılmaz, Whisper'a gönderilmez
  // (gürültüde Whisper olmayan sözler uydurabiliyor).
  const vr = voicing(f, L.mic.rate, L.vst);
  L.vst = vr.st;
  const human = db > L.floor + 6 ? vr.v : 0;
  f.v = human;
  L.voiced = human > VOICED;
  L.soft = human > SOFT;
  // Gürültü tabanı: son ~5 saniyedeki ses düzeylerinin alt %10'u. Konuşmadaki kısa duraklamalar tabanı gösterir;
  // sürekli bir uğultu (fan, klima) ise birkaç saniyede taban sayılır ve konuşma sanılıp durmadan işlenmez.
  if (!L.muted) {
    L.hist[L.histN % HIST_FRAMES] = db;
    L.histN++;
    if (L.histN % 12 === 0) {
      const n = Math.min(L.histN, HIST_FRAMES);
      const a = Array.from(L.hist.subarray(0, n)).sort((x, y) => x - y);
      L.floor = a[Math.floor(n * 0.1)];
    }
  }
  if (!L.inSpeech) {
    L.pre.push(f);
    L.preV.push(human);
    L.preMs += ms;
    while (L.preMs > 450 && L.pre.length > 1) { L.pre.shift(); L.preV.shift(); L.preMs -= ms; }
  }
  if (L.mode === 'standby') standbyFrame(f, db, ms);
  else {
    if (L.waitAt || L.work) waitNotice();
    activeFrame(f, db, ms);
  }
}

function trackSpeech(f, db, ms) {
  L.utt.push(f);
  L.uttMs += ms;
  L.peakDb = Math.max(L.peakDb, db);
  if (L.voiced) { L.voicedMs += ms; L.lastVoicedMs = L.uttMs; }
  if (L.soft) L.softMs += ms;
  // Sessizlik: gürültü tabanına yakın ya da konuşmanın tepe düzeyinin çok altında.
  const quiet = Math.max(L.floor + 6, Math.min(L.peakDb - 24, L.floor + 14));
  if (db > quiet) { L.silenceMs = 0; L.spec = null; } else L.silenceMs += ms;
}

function beginSpeech() {
  L.inSpeech = true;
  L.uttId++;
  L.overPlay = L.player.busy; // Feride konuşurken başladı: kendi sesinin yankısı olabilir
  L.uttApproval = L.approval?.id || null; // hangi onay sorusuna yanıt (sorudan önce başlayan söz yanıt sayılmaz)
  L.stabKey = null;
  L.stabAt = 0;
  // Konuşmanın başlangıcı (algılanana kadar geçen süre) da konuşmadır: "Dur" gibi tek heceli komutlar kısa sayılıp atılmasın.
  L.holdMs = L.loudMs;
  L.utt = L.pre.slice();
  L.uttMs = L.preMs;
  L.voicedMs = L.preV.filter((v) => v > VOICED).length * L.frameMs;
  L.softMs = L.preV.filter((v) => v > SOFT).length * L.frameMs;
  L.lastVoicedMs = L.uttMs;
  L.peakDb = -100;
  L.silenceMs = 0;
  L.loudMs = 0;
  L.spec = null;
}

function endSpeech() {
  const r = {
    frames: L.utt, speechMs: L.uttMs - L.preMs - L.silenceMs + (L.holdMs || 0), spec: L.spec, voicedMs: L.voicedMs, softMs: L.softMs,
    inside: L.wakeInside, overPlay: L.overPlay, approval: L.uttApproval,
  };
  // Feride susar susmaz mı bitti? Ardından gelen sessizlik ve gürültü sayılmaz.
  const after = L.utt.length - 1 - L.utt.findLastIndex((f) => f.v > SOFT);
  r.tail = performance.now() - after * L.frameMs - L.playedAt < TAIL_MS;
  L.inSpeech = false;
  L.wakeInside = false;
  L.utt = [];
  L.pre = [];
  L.preV = [];
  L.preMs = 0;
  L.spec = null;
  return r;
}

/**
 * Yazıya çevirir. `purpose`: speech (bitmiş söz), word (Feride konuşurken kısa söz: "dur", "sus"), early (kısa duraklamada
 * erken çeviri; yalnızca boştaki ekran kartında), check (konuşma sürerken ara denetim), wake ("Hey Feride" denetimi). Ekran
 * kartı meşgulse early ve check atlanıp hata verir: üst üste binen işler asıl sözün çevrilmesini geciktirmesin.
 */
const transcribe = (frames, purpose) => hear(frames, purpose).then((r) => r.text);

/**
 * Aynısı; { text, ambient, turkish } döndürür (`ambient`: ortamdan geldiği anlaşılan söz; `turkish`: Türkçe olma olasılığı,
 * bakıldıysa). Kalabalık uğultusundan "Şarkı söylüyor." gibi Türkçe cümleler uydurulabiliyor: kayıt net bir söze benzemiyorsa
 * ya da ortam gürültülüyse söz çıkınca kayıtta gerçekten Türkçe konuşuluyor mu diye de bakılır (~0,4 sn). `sure`: izin
 * sorusuna yanıt, hep bakılır.
 */
async function hear(frames, purpose = 'speech', sure = false) {
  const wav = encodeWav(frames, L.mic.rate);
  const me = L;
  const t0 = performance.now();
  const noisy = t0 - me.noisyAt < NOISY_MS;
  const clear = clearSpeech(frames.map((f) => f.v));
  const check = !['wake', 'word'].includes(purpose) && (sure || !clear || (noisy && (me.sttMs || 0) < SLOW_STT_MS));
  try {
    // Konuşma tarayıcıda zaten ayrıldı: sunucudaki ikinci VAD kapalı (kaydı bütünüyle atabiliyordu).
    const r = await S.rpc.call('voice.transcribe', {
      audio: bytesToB64(wav), mime: 'audio/wav', vad: false, purpose, check, noisy: noisy && t0 - me.doubtAt > DOUBT_MS, info: true,
    });
    me.sttRough = r.engine === 'cpu-fast'; // küçük modelle, kabaca çevrildi
    if (r.ambient || (!r.text && purpose !== 'word' && frames.length * me.frameMs >= NOISE_MS)) me.noisyAt = performance.now();
    // "Dur", "sus" ve "Hey Feride" gürültüden uydurulmuyor: uğultunun içinde söylenince de geçerlidir.
    const said = r.ambient && (findWake(r.ambient) !== null || ['stop', 'hush'].includes(voiceCommand(r.ambient)?.kind));
    return said ? { text: r.ambient } : r;
  } finally {
    // Son çevirinin süresi: ekran kartı model sunucusuyla meşgulken uzar; uzun konuşmadaki ara denetimler seyrekleşir.
    me.sttMs = performance.now() - t0;
  }
}

// ------------------------------------------------ bekleme kipi ("Hey Feride")
function standbyFrame(f, db, ms) {
  const now = performance.now();
  // Feride'nin kendi sesi (ör. yanıtı sesli okuma) uyandırma sayılmasın.
  if (L.player.busy || Chat.isSpeaking()) L.quietUntil = now + 600;
  if (!L.inSpeech) {
    if (now < L.quietUntil) { L.loudMs = 0; return; }
    if (db > Math.max(L.floor + 10, -55)) {
      L.loudMs += ms;
      if (L.loudMs >= 120) { beginSpeech(); L.seg = { next: WAKE_STEP_MS, checked: 0, vAt: 0, frames: null }; }
    } else {
      L.loudMs = Math.max(0, L.loudMs - ms * 0.5);
    }
    return;
  }
  trackSpeech(f, db, ms);
  const seg = L.seg;
  // Uzun, kesintisiz ses: parçanın bitmesi beklenmeden son pencere denetlenir (önceki denetim bitmişse).
  if (L.uttMs >= seg.next && !L.checking) {
    seg.next = L.uttMs + WAKE_STEP_MS;
    // Son denetimden bu yana insan sesi yoksa (gürültü, uğultu) Whisper çalıştırılmaz.
    if (L.voicedMs - seg.vAt >= 150) {
      const back = seg.checked ? seg.checked - Math.ceil(600 / ms) : 0;
      const from = Math.max(0, Math.min(L.utt.length - Math.ceil(WAKE_WIN_MS / ms), back));
      seg.checked = L.utt.length;
      seg.vAt = L.voicedMs;
      windowCheck(L.utt.slice(from), seg, from);
    }
  }
  if (L.silenceMs >= WAKE_END_MS || L.uttMs >= WAKE_MAX_MS) {
    const tailMs = (L.utt.length - seg.checked) * ms - L.silenceMs;
    const tailVoiced = L.voicedMs - seg.vAt;
    const { frames, speechMs: sp, voicedMs } = endSpeech();
    seg.frames = frames;
    if (sp < 250 || voicedMs < 80) return;
    let part = frames;
    let anywhere = sp > WAKE_STEP_MS; // uzun parçada seslenme ortada olabilir
    if (seg.checked) {
      // Pencerelerle denetlenmiş uzun parça: yalnızca son pencereden sonrası (biraz örtüşerek) denetlenir.
      if (tailMs < 250 || tailVoiced < 80) return;
      part = frames.slice(Math.max(0, seg.checked - Math.ceil(600 / ms)));
      anywhere = true;
    }
    if (L.checking) { L.queued = { frames: part, anywhere, seg }; return; } // sırada yalnızca en son parça bekler
    runCheck(part, anywhere);
  }
}

function nextQueued(me) {
  if (!me.queued) return;
  const q = me.queued;
  me.queued = null;
  runCheck(q.frames, q.anywhere);
}

/** Süren uzun bir sesin son penceresi: "Hey Feride" bulunursa sohbet hemen açılır, cümlenin sonu komut olur. */
function windowCheck(frames, seg, from) {
  const me = L;
  me.checking = true;
  transcribe(frames, 'wake').catch(() => '').then((t) => {
    me.checking = false;
    if (L !== me || me.mode !== 'standby') return;
    const cmd = meaningful(t) ? findWake(t) : null;
    if (cmd === null) { nextQueued(me); return; }
    if (me.inSpeech && me.seg === seg) {
      // Konuşma sürüyor: pencereden önceki ses (müzik, başka konuşma) atılır; seslenmeden sonrası komut olarak dinlenir.
      if (from > 0) {
        me.utt = me.utt.slice(from);
        me.uttMs = me.utt.length * me.frameMs;
        me.preMs = 0;
      }
      me.lastVoicedMs = me.uttMs;
      me.wakeInside = true;
      activate({ via: 'wake' });
      return;
    }
    // Parça bu arada bitti: pencereden sonuna kadarki kısım bütünüyle çevrilip komut çıkarılır.
    if (me.queued?.seg === seg) me.queued = null;
    fullCheck(seg.frames ? seg.frames.slice(from) : frames);
  });
}

async function runCheck(frames, anywhere = false) {
  const me = L;
  me.checking = true;
  let cmd = null;
  try {
    let text = (await transcribe(frames, 'wake')) || '';
    // "Hey" ile "Feride" arasında duraksandıysa ikisi ayrı parçalara düşer.
    if (performance.now() < me.greetUntil) text = `hey ${text}`;
    if (meaningful(text)) cmd = anywhere ? findWake(text) : matchWake(text);
    if (cmd === null && /^(hey|hay|hei|ey|he)$/.test(norm(text))) me.greetUntil = performance.now() + 2500;
  } catch { /* konuşma tanıma geçici olarak yok: bir sonraki parça denenir */ }
  me.checking = false;
  if (L !== me || me.mode !== 'standby') return;
  if (cmd !== null) {
    // Seslenme kaba çeviride bulundu (ekran kartı meşguldü): arkasından söylenen komut doğru modelle yeniden çevrilir.
    if (cmd && me.sttRough) { fullCheck(frames); return; }
    activate({ via: 'wake', command: cmd });
    return;
  }
  nextQueued(me);
}

async function fullCheck(frames) {
  const me = L;
  me.checking = true;
  let text = '';
  try { text = (await transcribe(frames)) || ''; } catch { /* */ }
  me.checking = false;
  if (L !== me || me.mode !== 'standby') return;
  activate({ via: 'wake', command: findWake(text) || '' });
}

// ------------------------------------------------ canlı sohbet
function activeFrame(f, db, ms) {
  const now = performance.now();
  if (L.held && now - L.held.at > HOLD_MS) sendHeld();
  // Söylenen yazıya çevrilirken de dinlenir: hemen ardından söylenen söz kaybolmaz.
  if (L.muted || L.state === 'preparing') return;
  // Uyandırmayla/kısayolla açılan sohbet bir süre konuşulmazsa beklemeye döner.
  if (L.via !== 'manual' && !L.inSpeech && L.state === 'listening' && L.agentDone && !L.player.busy && !L.pendingTts
    && now - L.lastActivity > IDLE_MS) {
    if (S.settings?.voice?.wake_word && !wakeError) toStandby(true);
    else { L.player.chime('bye'); teardown(); }
    return;
  }
  const playing = L.player.busy;
  if (playing) {
    L.playedAt = now;
    L.bleed += (ms / 800) * ((db > L.floor + 10 && L.soft ? 1 : 0) - L.bleed);
  }
  // Feride konuşurken araya girmek için daha kararlı bir ses gerekir (hoparlör sesi mikrofona kaçabilir). Gürültü ya da
  // yankı aynı yanıtı iki kez kestiyse o yanıt bitene kadar sesle kesilmez (küre ve Boşluk yine keser).
  if (playing && !L.inSpeech && (!L.bargeIn || L.cuts >= 2)) {
    if (L.bargeIn) shortWord(f, db, db > Math.max(L.floor + 20, -36), ms);
    return;
  }
  // "Evet, dinliyorum" gibi kısa yanıtlar çalınırken hemen konuşmaya başlanır: ilk sözler kaçmasın.
  const thr = !playing ? Math.max(L.floor + 10, -58) : L.clip ? Math.max(L.floor + 14, -46) : Math.max(L.floor + 20, -36);
  if (!L.inSpeech) {
    // Feride konuşurken yalnızca insan sesi araya girebilir (kapı, klavye gibi gürültüler sözünü kesmesin).
    const loud = db > thr && (!playing || L.voiced);
    if (loud) {
      L.loudMs += ms;
      if (L.loudMs >= (playing ? (L.clip ? 200 : 300) : 130)) { L.word = null; startUtterance(); return; }
    } else {
      L.loudMs = Math.max(0, L.loudMs - ms * 0.5);
    }
    if (playing) shortWord(f, db, db > thr, ms); else L.word = null;
    return;
  }
  trackSpeech(f, db, ms);
  const speechMs = L.uttMs - L.preMs - L.silenceMs + (L.holdMs || 0);
  // Kısa bir duraksamada konuşma şimdiden yazıya çevrilir; sessizlik sürerse bu sonuç kullanılır (~0,5 sn kazanç).
  if (!L.spec && L.silenceMs >= 350 && speechMs >= MIN_SPEECH_MS && L.softMs >= MIN_HUMAN_MS) {
    L.spec = { p: hear(L.utt.slice(), 'early', !!L.uttApproval).catch(() => null) };
  }
  // Gürültülü ortamda ses düzeyi düşmez, konuşmanın bittiği sessizlikten anlaşılamaz: insan sesinin kesilmesi de
  // bitiş sayılır. İnsan sesi hiç yoksa (uğultu, tıkırtı, hışırtı) kayıt Whisper'a gönderilmeden atılır.
  if (L.uttMs >= 1500 && L.softMs < MIN_HUMAN_MS) { discardUtterance(); return; }
  if (L.voicedMs >= 100 && L.uttMs - L.lastVoicedMs >= 900) { endUtterance(); return; }
  // Arkada müzik varken insan sesi de kesilmeyebilir: uzun konuşmada metin ara ara çıkarılır; iki denetimde aynıysa
  // konuşma bitmiş sayılır, ikisinde de anlamlı söz yoksa ses atılır.
  // Her denetim konuşmanın tamamını yeniden çevirir: çeviri yavaşken (ekran kartı meşgul) sıklığı azalır, yoksa
  // istekler konuşma tanımada birikir ve söylenenler dakikalarca geç yazıya döker.
  if (!L.stab && L.uttMs >= (L.wakeInside ? 2000 : 4000) && now - L.stabAt >= Math.max(1500, 2 * (L.sttMs || 0))) stabilityCheck();
  if (L.silenceMs >= 800) endUtterance();
  else if (L.uttMs >= 30000) {
    // 30 sn kesintisiz ses: çoğunlukla müzik ya da TV. Sohbet sürerken anlamlı söz duyulduysa kullanıcı uzun konuşuyordur;
    // söylediği atılmaz.
    if (L.stabKey && now - L.lastActivity < 45000) endUtterance();
    else { note('Uzun süredir kesintisiz ses var (müzik ya da televizyon olabilir). Seni dinliyorum.'); discardUtterance(); }
  }
}

/** Kayıtta "dur" ya da "sus" gibi bir komut varsa metni, yoksa boş. Feride az önce aynı sözcüğü söylediyse kendi sesi sayılır. */
async function hearStop(frames) {
  const me = L;
  const text = await transcribe(frames, 'word').catch(() => '');
  if (L !== me || !['stop', 'hush'].includes(voiceCommand(text)?.kind)) return '';
  const now = performance.now();
  const said = new Set(norm(me.said.filter((x) => now - x.at < 12000).map((x) => x.text).join(' ')).split(' '));
  return norm(text).split(' ').some((x) => said.has(x)) ? '' : text;
}

/**
 * Feride'nin sözünü kesen kısa ses komut olarak çıkmadıysa bir kez de yalnızca komut aranır: "dur" ve "sus" onun sesiyle
 * karışınca boş ya da "cevabınız" gibi anlamsız yazılabiliyor.
 */
function stopWord(u, text) {
  const clear = voiceCommand(text) || (u.approval && approvalAnswer(text)); // "evet" beklemeden iletilir
  return u.overPlay && u.speechMs <= WORD_MAX_MS && !clear ? hearStop(u.frames) : '';
}

/** Feride konuşurken söylenen kısa söz: sözü kesilmeden yazıya çevrilir; "dur" ya da "sus" ise hemen susar. */
function shortWord(f, db, loud, ms) {
  let w = L.word;
  if (!w) {
    if (!loud) return;
    w = L.word = { frames: L.pre.slice(), ms: 0, loud: 0, voiced: 0, quiet: 0, peak: -100 }; // sözün başı ön kayıtta
  } else {
    w.frames.push(f);
  }
  w.ms += ms;
  w.peak = Math.max(w.peak, db);
  if (loud) { w.loud += ms; w.quiet = 0; if (L.soft) w.voiced += ms; } else w.quiet += ms;
  if (w.ms > WORD_MAX_MS) { L.word = null; return; }
  if (w.quiet < WORD_END_MS) return;
  L.word = null;
  if (w.loud < WORD_MIN_MS || w.voiced < WORD_VOICED_MS) return;
  w.gen = L.gen;
  // Aynı anda tek çeviri. O sırada söylenenlerin en yükseği bekletilir (kullanıcı mikrofona yankıdan ve oyun sesinden yakındır):
  // çeviri yavaşken "dur" bir yankı parçasının ardında kalıp atılıyordu.
  if (!L.wordBusy) checkWord(w);
  else if (!L.wordNext || w.peak > L.wordNext.peak) L.wordNext = w;
}

function checkWord(w) {
  const me = L;
  const { sess } = me;
  me.wordBusy = true;
  hearStop(w.frames).then((text) => {
    const next = me.wordNext;
    me.wordBusy = false;
    me.wordNext = null;
    if (L !== me || me.mode !== 'active' || me.sess !== sess) return;
    if (text && me.gen === w.gen && !me.inSpeech) {
      stopSpeaking(false);
      handleText(text);
    } else if (next && me.gen === next.gen) {
      checkWord(next);
    }
  });
}

function discardUtterance() {
  endSpeech();
  nothingHeard();
}

function stabilityCheck() {
  const me = L;
  const id = me.uttId;
  me.stab = true;
  me.stabAt = performance.now();
  hear(me.utt.slice(), 'check', !!me.uttApproval).catch(() => null).then((r) => {
    me.stab = false;
    if (L !== me || me.mode !== 'active' || !me.inSpeech || me.uttId !== id) return;
    if (!r) return; // denetim yapılamadı (ekran kartı meşgul): "söz yok" sayılmaz, konuşma atılmaz
    const text = (r.text || '').trim();
    const key = meaningful(text, me.voicedMs) ? norm(text) : '';
    if (key && key === me.stabKey) {
      me.spec = { p: Promise.resolve(r) }; // son metin kullanılır, yeniden çevrilmez
      endUtterance();
      return;
    }
    if (!key && me.stabKey === '') { discardUtterance(); return; }
    me.stabKey = key;
  });
}

function startUtterance() {
  beginSpeech();
  // Sözü kesilir ama görev durmaz: söylenen yazıya çevrilince ya ek talimat olur ya da "dur" ise durdurur. Duyulan söz
  // değilse (gürültü, yankı) Feride kaldığı cümleden sürdürür.
  if (L.player.busy || L.pendingTts) {
    const rest = L.saying.map((x) => x.text);
    const tail = L.text;
    stopSpeaking(false);
    L.resume = rest;
    L.text = tail;
  }
  if (Chat.isRunning() && !L.hush) L.hush = 'speech';
  settle();
}

/** Söz bitti: yazıya çevrilir. Mikrofon bu sırada dinlemeyi sürdürür; sonuçlar söylendikleri sırayla işlenir. */
function endUtterance() {
  const me = L;
  const u = endSpeech();
  if (u.speechMs < MIN_SPEECH_MS || u.softMs < MIN_HUMAN_MS) { nothingHeard(); return; }
  const sess = me.sess;
  const job = (u.spec ? u.spec.p : Promise.resolve(null))
    .then((r) => r || hear(u.frames, 'speech', !!u.approval))
    .then(async (r) => ({ ...r, text: (await stopWord(u, r.text || '')) || (r.text || '').trim() }))
    .catch((error) => ({ error }));
  me.sttPending++;
  settle();
  me.stt = me.stt.then(() => job).then((r) => {
    me.sttPending--;
    if (L !== me || me.mode !== 'active' || me.sess !== sess) return;
    if (r.turkish >= DOUBT[0] && r.turkish < DOUBT[1]) me.doubtAt = performance.now();
    const echo = !r.error && ((u.overPlay && isEcho(r.text, u.tail)) || (u.tail && isTail(r.text)));
    if (r.error || echo || !meaningful(r.text, u.voicedMs)) {
      if (echo) { if (u.overPlay) me.cuts = 2; }
      else if (u.approval && me.approval?.id === u.approval && approvalAnswer(r.ambient || '')) { voiceApproval(''); return; }
      else missedSpeech(r.error, u, !!r.ambient);
      nothingHeard();
      return;
    }
    me.missedSaid = false;
    me.note = null;
    me.lastActivity = performance.now();
    if (u.approval && me.approval?.id === u.approval) {
      // Kalabalık uğultusundan "Evet." uydurulabiliyor, yakındaki bir İngilizce "yep" de "Yap." yazılabiliyor: kuşkulu bir
      // "evet", ne kadar net duyulursa duyulsun, ancak soru yinelenince izin sayılır.
      const ask = !(r.turkish >= SURE_YES) && approvalAnswer(r.text) === 'allow' && !me.unsure;
      me.unsure ||= ask;
      voiceApproval(ask ? '' : r.text);
    } else handleText(r.text, u.inside);
  }).catch((e) => console.error(e));
}

/** Söz çıkmadı: bekletilen metin varsa gönderilir, Feride'nin yarım kalan sözü sürer, ekran önceki duruma döner. */
function nothingHeard() {
  if (!L.inSpeech && !L.sttPending) {
    if (L.held) { sendHeld(); return; }
    resumeSpeaking();
  }
  settle();
}

/** Duyulan ses söz değilmiş: kesilen ve bu arada gelen yanıt kaldığı cümleden seslendirilir. */
function resumeSpeaking() {
  const rest = L.resume;
  L.resume = [];
  if (L.hush === 'speech') L.hush = false;
  if (L.hush) return; // "sus" dendi ya da yeni talimat verildi: eski yanıt okunmaz
  if (rest.length) L.cuts++;
  for (const t of rest) say(t);
  if (L.text) pumpSentences(L.agentDone);
}

/** Feride konuşurken duyulan söz onun kendi sesi mi (hoparlörden mikrofona kaçan yankı)? `cut`: o susar susmaz bitti. */
function isEcho(text, cut) {
  if (voiceCommand(text)) return false; // "dur" ve "sus" her zaman geçerli
  const now = performance.now();
  const said = L.said.filter((x) => now - x.at < 20000).map((x) => x.text).join(' ');
  // Kendi sesi araya girilmiş sayılınca yarıda kesilir, son sözcük yanlış yazılabilir ("hatırlatmayı ekl…" → "Hatırlatmayı ettik.").
  const start = cut && norm(text).split(' ').slice(0, -1).join(' ');
  if (start && echoOf(start, said)) return true;
  if (!echoOf(text, said)) return false;
  // Kısa söz, Feride sorusunu bitirirken verilmiş bir yanıt olabilir ("mavi"); sözünün ortasındaysa yankıdır.
  return norm(text).split(' ').length >= 3 || L.resume.length > 0;
}

/**
 * Feride susar susmaz biten söz, onun son cümlesinden mi? Sesi geç veren hoparlörden (Bluetooth, televizyon) gelen son sözcükler
 * mesaj oluyor, kısa yanıtlarda ("Tamam." → "Tamam." → …) kendi kendine konuşma sürüp gidiyordu. O konuşurken sesi mikrofona da
 * geliyorsa (`bleed`) metne bakılmaz: başı kesik sözcük yanlış yazılabilir ("kapattım" → "Evet."). Soru sorduysa yalnızca
 * cümlenin sonu yankı sayılır: yanıtta sorunun sözcükleri geçebilir ("Kırmızı mı, mavi mi?" → "mavi").
 */
function isTail(text) {
  const last = L.said.at(-1)?.text;
  if (!last || voiceCommand(text)) return false;
  if (L.bleed > 0.4) return true;
  return /\?["'”’)\s]*$/.test(last) ? tailOf(text, last) : echoOf(text, last);
}

/** Dinleme satırında kısa süreli not. */
function note(text, ms = 8000) {
  L.note = { text, until: performance.now() + ms };
  if (L.state === 'listening') setSub(text);
}

/**
 * İnsan sesi duyuldu ama yazıya dökülemedi: kullanıcı duyulmadığını sanmasın. Ekranda hemen yazar. Sesli olarak yalnızca
 * konuşması beklenirken (sohbet açıldıktan ya da Feride sustuktan sonraki 20 sn), ikinci kez olunca ve ardından sessizlik
 * gelirse bir kez söyler: konuşan kişi yanıt bekler; oyun, televizyon ve kalabalık sesi ise sürer. Yoksa Feride gürültüyle
 * konuşup duruyordu. Öksürük gibi kısa seslerde hiç uyarı yok. `ambient`: söz çıktı ama ortamdan geldiği sanıldı.
 */
function missedSpeech(error, u, ambient) {
  if (error) toast(`Konuşma tanıma: ${error.message}`, 'err', 8000);
  if (L.approval) { missedAnswer(); return; }
  if (!error && !ambient && (u.speechMs < 700 || u.voicedMs < 300)) return;
  const me = L;
  const now = performance.now();
  me.missed = me.missed.filter((t) => now - t < MISSED_MS);
  me.missed.push(now);
  note(error ? 'Şu an söylediğini yazıya çeviremedim. Bir daha söyler misin?'
    : ambient ? 'Bir söz duydum ama ortamdan geldiğini sandım. Bana söylediysen biraz daha yakından söyler misin?'
      : 'Bir ses duydum ama söz çıkaramadım. Konuştuysan biraz daha yakından söyler misin?');
  if (me.missedSaid || me.missed.length !== 2 || now - me.lastActivity > EXPECT_MS || me.inSpeech) return;
  const { sess, uttId } = me;
  setTimeout(() => {
    if (L !== me || me.mode !== 'active' || me.sess !== sess || me.uttId !== uttId || me.missed.length !== 2) return;
    if (!me.agentDone || me.sttPending || me.resume.length || me.player.busy || me.pendingTts) return;
    me.missedSaid = true;
    say(error ? 'Şu an söylediğini yazıya çeviremedim. Bir daha söyler misin?'
      : 'Seni duydum ama anlayamadım. Biraz daha yakından söyler misin?');
  }, QUIET_MS);
}

/** Yazıya dökülen söz: seslenme atılır, sesli komutsa hemen uygulanır, değilse ajana gider. */
function handleText(raw, inside = false) {
  if (!L) return;
  // "Hey Feride, …" diye başlayan cümlede seslenme atılır (müzik/TV sürerken uyandıysa seslenmeden öncesi de).
  const w = inside ? findWake(raw) : matchWake(raw);
  let text = w === null ? raw : w;
  const cmd = text ? voiceCommand(text) : null;
  const ends = cmd && ['stop', 'hush', 'bye'].includes(cmd.kind);
  const running = Chat.isRunning();
  // Yeni bir söz söylendi: yarım kalan eski yanıt sürdürülmez. Araya giren kısa bir komuttan sonra ise sürer.
  if (!cmd || ends || (!running && !/^(thinking|which_model|list_models)/.test(cmd.kind))) { L.resume = []; L.text = ''; }
  if (!text && !L.held) {
    if (L.hush === 'speech') L.hush = false;
    playClip('ack');
    settle();
    return;
  }
  if (cmd) {
    if (ends) L.held = null; // "dur", "sus", "görüşürüz": bekletilen söz de gönderilmez
    L.you.textContent = text;
    runCommand(cmd).catch((e) => console.error(e)).finally(() => {
      if (!L || L.mode !== 'active' || L.inSpeech || L.sttPending) return;
      if (L.held) sendHeld(); else resumeSpeaking();
    });
    return;
  }
  const at = L.held?.at ?? performance.now();
  text = [L.held?.text, text].filter(Boolean).join(' ');
  L.held = { text, at };
  L.you.textContent = text;
  // Kullanıcı sözünü sürdürüyor ya da ardından söylediği henüz çevriliyor: parçalar birleşsin diye kısa bir süre beklenir.
  if (L.inSpeech || L.sttPending) { settle(); return; }
  sendHeld();
}

/** Bekletilen metni gönderir. */
function sendHeld() {
  const { text } = L.held;
  L.held = null;
  if (!L.inSpeech && !L.approval) setState('thinking');
  queueSend(text);
}

/** Gönderimler sırayla yapılır: aynı sohbette iki istek çakışmasın. */
function queueSend(text) {
  const me = L;
  const sess = me.sess;
  me.sends = me.sends.then(() => (L === me && me.mode === 'active' && me.sess === sess ? deliver(text) : null)).catch((e) => console.error(e));
}

async function deliver(text) {
  L.cuts = 0;
  if (Chat.isRunning() && !L.ignoreRun) {
    // Görev sürüyor: durdurmadan ek talimat olarak ver (Skydive gibi çalışırken yönlendirme).
    if (await Chat.steerText(text)) {
      if (!L || L.mode !== 'active') return;
      L.hush = 'steer'; // ajan talimatı alana kadar eski yanıtın kalanı seslendirilmez
      L.her.textContent = '';
      L.workSub = 'Söylediğin ajana iletildi; bir sonraki adımda dikkate alacak.';
      if (L.work) L.work.told = 0;
      if (!L.inSpeech) playClip('ok');
      settle();
      if (L.state === 'thinking') setSub(L.workSub);
      return;
    }
    if (!L || L.mode !== 'active') return;
  }
  L.her.textContent = '';
  await sendText(text);
}

async function sendText(text) {
  L.gen++;
  L.text = '';
  L.inCode = false;
  L.codeSaid = false;
  L.agentDone = false;
  L.resume = [];
  L.hush = L.inSpeech || L.sttPending ? 'speech' : false; // kullanıcı hâlâ konuşuyorsa yanıt üstüne okunmaz
  // Sesli turda model kısa düşünür; kullanıcı "derin düşün" / "maksimum doğruluk" dediyse uzun düşünür (bkz. agent::thinking).
  L.workSub = /derin(lemesine)? düşün|iyice düşün|dikkatlice düşün|maksimum doğruluk|en derin/i.test(text || '')
    ? 'Derin düşünüyor; yanıt biraz gecikebilir.' : '';
  settle();
  if (L.state === 'thinking') setSub(L.workSub);
  // Sözü kesilen tur kapanana kadar bekle (aynı sohbette tek görev çalışır).
  L.waitingSend = true;
  for (let i = 0; i < 50 && Chat.isRunning(); i++) await new Promise((r) => setTimeout(r, 100));
  if (!L) return;
  L.ignoreRun = false;
  L.waitingSend = false;
  if (!modelChosen()) {
    L.agentDone = true;
    say('Henüz bir model seçilmedi. Model Merkezi\'nden bir model seç ya da "modeller neler" diye sor.');
    return;
  }
  L.waitAt = L.soundAt = performance.now();
  L.waitSaid = false;
  L.spoke = false;
  L.work = null;
  L.busy = null;
  L.busySaid = false;
  const ok = await Chat.sendText(text, { voice: true });
  if (!ok && L) { L.agentDone = true; L.waitAt = 0; if (L.mode === 'active') settle(); }
}

/** Yanıt gecikiyor: bir kez, nedenine göre sesli bilgi (yanıtın ilk sözcüğü ya da onay gelince beklenmez). */
function waitNotice() {
  if (L.state !== 'thinking' || L.hush || L.inSpeech || L.player.busy || L.pendingTts) return;
  const now = performance.now();
  if (L.work) {
    const [clip, after] = !L.spoke ? ['work', WORK_MS] : L.work.told === 0 ? ['still', STILL_MS] : ['long', LONG_MS];
    if (L.work.told > 1 || now - Math.max(L.work.at, L.soundAt) < after) return;
    if (L.spoke) L.work.told++;
    playClip(clip);
    return;
  }
  // Model başka bir sohbetin işini bitiriyor: hangi iş olduğu, kalan süre ve "diğer işi durdur" bir kez söylenir.
  if (L.busy && !L.busySaid && now - L.waitAt >= BUSY_NOTICE_MS) {
    L.busySaid = true;
    L.waitSaid = true;
    say(busySentence(L.busy));
    return;
  }
  if (L.waitSaid || now - L.waitAt < WAIT_NOTICE_MS) return;
  L.waitSaid = true;
  const p = L.prog && now - L.prog.at < 8000 ? L.prog : null;
  if (S.model?.state === 'starting') say('Model yükleniyor, biraz sürecek.');
  else if (p && p.eta >= 8) say(`${Chat.hasHistory() ? 'Sohbet geçmişini hazırlıyorum' : 'Hazırlanıyorum'}, yaklaşık ${spokenDuration(p.eta)} sürecek.`);
  else playClip('wait');
}

/** "Şu an "Qwen 4'ü indir" sohbetindeki bir iş sürüyor, yaklaşık 2 dakika sürecek. …" */
function busySentence(b) {
  const title = String(b.title || '').split(/[.?!…\n]/)[0].trim().split(/\s+/).filter(Boolean).slice(0, 6).join(' ');
  const what = b.ask ? "Claude Code'dan gelen bir soruyu yanıtlıyorum"
    : b.prewarm ? 'başka bir sohbeti hazırlıyorum'
    : title ? `"${title}" sohbetindeki bir iş sürüyor` : 'başka bir sohbetteki bir iş sürüyor';
  const eta = b.eta >= 20 ? `, yaklaşık ${spokenDuration(b.eta)} sürecek` : '';
  return `Şu an ${what}${eta}. O bitince yanıtlayacağım. Beklemek istemezsen "diğer işi durdur" de.`;
}

/** Ekranda: "Sohbet geçmişi hazırlanıyor: %45, ~1 dk 10 sn kaldı" (yeni sohbette geçmiş yok: "Hazırlanıyor"). */
function progressText(pct, eta) {
  const left = eta >= 5 ? `, ~${eta >= 60 ? `${Math.floor(eta / 60)} dk ${eta % 60} sn` : `${eta} sn`} kaldı` : '';
  return `${Chat.hasHistory() ? 'Sohbet geçmişi hazırlanıyor' : 'Hazırlanıyor'}: %${pct}${left}`;
}

/** Ön ısıtmanın ilerlemesi (canlı sohbet açılınca ya da model yüklenince sohbet önceden işlenirken). */
function onPrewarm(ev) {
  const mine = /^(Sohbet geçmişi hazırlanıyor|Hazırlanıyor): /.test(L.workSub);
  if (ev.done) {
    L.prog = null;
    if (mine) L.workSub = '';
    if (L.state === 'listening') setSub(idleSub());
    else if (L.state === 'thinking' && mine) setSub('');
    return;
  }
  L.prog = { eta: ev.eta || 0, at: performance.now() };
  const t = progressText(ev.pct || 0, ev.eta || 0);
  if (L.state === 'thinking') { L.workSub = t; setSub(t); }
  else if (L.state === 'listening' && !L.muted) setSub(`${t}. Konuşabilirsin.`);
}

/** Model yüklendi: açık sohbet (ya da yeni sohbet) hemen hazırlanır; ilk mesaj, istemin baştan okunmasını beklemesin. */
export function onModelStatus(st, prev) {
  if (st?.state === 'ready' && prev !== 'ready' && !Chat.isRunning()) Chat.prepare(L?.mode === 'active');
}

// ---------------------------------------------------------------- sesli komutlar
async function runCommand(cmd) {
  const running = Chat.isRunning();
  switch (cmd.kind) {
    case 'stop':
      if (running) { stopSpeaking(true); L.agentDone = true; say('Durdurdum.'); } else { stopSpeaking(false); playClip('ok'); }
      setState('listening');
      break;
    case 'hush':
      stopSpeaking(false);
      L.hush = running ? 'run' : false;
      setState(running ? 'thinking' : 'listening');
      break;
    case 'bye':
      stopSpeaking(false);
      L.closeAfterSpeech = true;
      say('Görüşürüz.');
      break;
    case 'stop_others': {
      // Başka sohbetlerde çalışan görevler (ve ön ısıtmalar) durur; bekleyen sesli soru hemen yanıtlanır.
      stopSpeaking(false);
      let titles = [];
      try { titles = (await S.rpc.call('chat.stop_others', { session: Chat.currentId() || '' })) || []; } catch { /* */ }
      if (!L) return;
      const waiting = !!L.busy;
      L.busy = null;
      L.busySaid = true;
      L.hush = false; // bu sohbetin süren turu durmadı: yanıtı seslendirilsin
      if (titles.length) say(`Tamam, ${titles.length > 1 ? `${titles.length} işi` : 'diğer işi'} durdurdum.${waiting ? ' Şimdi sorunu yanıtlıyorum.' : ''}`);
      else say(waiting ? 'Tamam, bekleyen işi durdurdum. Şimdi sorunu yanıtlıyorum.' : 'Şu an başka bir sohbette çalışan bir iş yok.');
      setState(Chat.isRunning() ? 'thinking' : 'listening');
      break;
    }
    case 'new_chat':
      if (running) { say('Önce çalışan görevi durdurmam gerekiyor. "Dur" diyebilirsin.'); break; }
      Chat.newChat();
      say('Yeni bir sohbet açtım.');
      break;
    case 'thinking':
    case 'thinking_level':
    case 'thinking_step': {
      // Düşünce seviyesi kademelidir: "aç" en azdan Orta'ya çıkarır, "kapat" En az yapar.
      const cur = Think.currentLevel(S.settings);
      const order = Think.LEVELS.map((l) => l[0]);
      let next = cur;
      if (cmd.kind === 'thinking') next = cmd.on ? (cur === 'minimal' ? 'medium' : cur) : 'minimal';
      else if (cmd.kind === 'thinking_level') next = cmd.level;
      else next = order[Math.max(0, Math.min(order.length - 1, order.indexOf(cur) + cmd.dir))];
      try {
        await saveSettings(Think.levelPatch(next));
        Chat.refreshFoot?.();
        if (next === cur) say(`Düşünce seviyesi zaten ${Think.levelLabel(cur).toLowerCase()}.`);
        else say(next === 'minimal' ? 'Düşünmeyi kapattım; artık doğrudan yanıt vereceğim.' : `Düşünce seviyesini ${Think.levelLabel(next).toLowerCase()} yaptım.`);
      } catch (e) { say('Ayarı değiştiremedim.'); toast(e.message, 'err'); }
      break;
    }
    case 'which_model':
      say(currentModelSentence());
      break;
    case 'list_models':
      await listModels();
      break;
    case 'model':
      await switchModel(cmd.name, running);
      break;
    default:
      break;
  }
}

/** "gemma-4-26B-A4B-it-Q4_K_M.gguf" → "gemma 4 26B A4B" (okunabilir). */
function prettyModel(name) {
  return String(name || '').replace(/\.gguf$/i, '').replace(/-0+\d+-of-\d+$/i, '')
    .replace(/[-_.](i?q\d(_[a-z0-9]+)*|b?f(16|32)|ud)(?=$|[-_.])/gi, '').replace(/[-_.](it|instruct)$/i, '')
    .replace(/[-_]+/g, ' ').trim();
}

function currentModelSentence() {
  if (S.settings?.provider?.kind === 'openai') return `Şu an uzak sağlayıcıda ${S.settings.provider.model || 'bir model'} kullanıyorum.`;
  if (S.model?.state === 'ready') return `Şu an ${prettyModel(S.model.model_name || basename(S.model.model_path || ''))} modelini kullanıyorum.`;
  if (S.model?.state === 'starting') return 'Model şu an yükleniyor.';
  return 'Şu an yüklü bir model yok.';
}

async function listModels() {
  try {
    const r = await S.rpc.call('models.list');
    const names = [...new Set((r.models || []).map((m) => prettyModel(m.name)))];
    if (!names.length) { say('Bu bilgisayarda yüklü bir model bulamadım.'); return; }
    const more = names.length > 6 ? ` ve ${names.length - 6} model daha` : '';
    say(`Yüklü modeller: ${names.slice(0, 6).join(', ')}${more}.`);
  } catch { say('Model listesini alamadım.'); }
}

async function switchModel(name, running) {
  if (S.settings?.provider?.kind === 'openai') { say('Şu an uzak bir model sağlayıcısı kullanılıyor; yerel modele Ayarlar\'dan geçebilirsin.'); return; }
  if (running) { say('Görev sürerken modeli değiştiremem. Önce "dur" de ya da görevin bitmesini bekle.'); return; }
  let list;
  try { list = await S.rpc.call('models.list'); } catch { say('Model listesini alamadım.'); return; }
  const m = pickModel(name, list.models || []);
  if (!m) { say(`${name} adında bir model bulamadım. Yüklü modelleri saymamı istersen "modeller neler" de.`); return; }
  const label = prettyModel(m.name);
  if (S.model?.model_path === m.path && S.model?.state === 'ready') { say(`Zaten ${label} kullanıyorum.`); return; }
  try {
    await S.rpc.call('models.start', { model: m.path });
    say(`Tamam, ${label} modeline geçiyorum. Yüklenmesi biraz sürebilir.`);
  } catch (e) {
    say('Modeli başlatamadım.');
    toast(e.message, 'err');
  }
}

// ---------------------------------------------------------------- yanıtı seslendirme
export function onAgentEvent(ev) {
  if (!L || L.mode !== 'active') return;
  if (ev.kind === 'prewarm') { onPrewarm(ev); return; }
  L.lastActivity = performance.now();
  if (ev.kind === 'content' || ev.kind === 'tool_start' || ev.kind === 'approval' || ev.kind === 'done') { L.waitAt = 0; L.prog = null; }
  // Sözü kesilen turun geç gelen parçaları seslendirilmez.
  if (L.ignoreRun) {
    if (ev.kind === 'done') { L.ignoreRun = false; L.agentDone = !L.waitingSend; maybeListen(); }
    return;
  }
  switch (ev.kind) {
    case 'start':
      L.agentDone = false;
      if (L.state === 'listening' || L.state === 'speaking') setState('thinking');
      break;
    case 'content':
      L.her.append(ev.text);
      L.her.scrollTop = L.her.scrollHeight;
      // Kullanıcı konuşuyor ya da söylediği çevriliyor: yanıt biriktirilir; söz çıkmazsa kaldığı yerden okunur.
      if (!L.hush && (L.inSpeech || L.sttPending)) L.hush = 'speech';
      if (L.hush && L.hush !== 'speech') break;
      L.text += ev.text;
      if (!L.hush) pumpSentences(false);
      break;
    case 'discard':
      // Model takıldığı için yanıt atıldı ve yeniden deneniyor.
      L.her.textContent = '';
      L.text = '';
      break;
    case 'steer':
      // Ajan sesli ek talimatı aldı: bundan sonraki yanıt yeni talimata göre, seslendirilir.
      if (L.hush === 'steer') { L.hush = false; L.her.textContent = ''; L.text = ''; }
      break;
    case 'status':
      // Uzun istem işleniyor: ilerleme ve kalan süre (bekleme bildirimi de bunu söyler).
      if (ev.pct != null) L.prog = { eta: ev.eta || 0, at: performance.now() };
      // Model başka bir sohbetin işiyle meşgul (bkz. waitNotice).
      L.busy = ev.busy || null;
      L.workSub = ev.busy ? `${ev.text} "Diğer işi durdur" diyebilirsin.` : ev.pct != null ? progressText(ev.pct, ev.eta || 0) : ev.text;
      if (L.state === 'thinking') setSub(L.workSub);
      break;
    case 'tool_start':
      if (!L.hush) pumpSentences(true); else if (L.hush === 'speech') L.text += '\n'; else L.text = '';
      L.work ||= { at: performance.now(), told: 0 };
      L.workSub = ev.summary ? `Çalışıyor: ${ev.summary}` : 'Çalışıyor…';
      if (L.state === 'thinking') setSub(L.workSub);
      break;
    case 'approval':
      if (!L.hush) pumpSentences(true); else L.text = '';
      L.hush = false;
      L.approval = ev;
      L.asks = 0;
      L.unsure = false;
      L.unclear = false;
      showApproval(ev);
      say(APPROVAL_TEXT);
      break;
    case 'approval_resolved':
      if (L.approval?.id === ev.id) hideApproval();
      break;
    case 'done':
      if (!L.hush) pumpSentences(true); else if (L.hush !== 'speech') L.text = '';
      // Kullanıcı tam o anda konuşuyorsa yanıt bekletilir (bkz. resumeSpeaking).
      if (L.hush !== 'speech' || !(L.inSpeech || L.sttPending)) L.hush = false;
      L.workSub = '';
      L.agentDone = true;
      L.work = null;
      hideApproval();
      if (ev.error) say('Bir hata oluştu, ayrıntılar sohbette.');
      // Ek talimat görev biterken geldiyse ajana ulaşmadı: yeni mesaj olarak gönderilir.
      if (ev.unsent?.length) { queueSend(ev.unsent.join('\n')); break; }
      maybeListen();
      break;
    default:
      break;
  }
}

function pumpSentences(final) {
  for (;;) {
    if (L.inCode) {
      const end = L.text.indexOf('```');
      if (end < 0) { L.text = L.text.slice(-2); return; }
      L.text = L.text.slice(end + 3);
      L.inCode = false;
      continue;
    }
    const fence = L.text.indexOf('```');
    if (fence >= 0) {
      const before = L.text.slice(0, fence);
      L.text = L.text.slice(fence + 3);
      L.inCode = true;
      if (before.trim()) say(before);
      if (!L.codeSaid) { L.codeSaid = true; say('Kodu ekranda gösteriyorum.'); }
      continue;
    }
    // Kısa ilk parça hızlı başlasın; sonrakiler doğal cümle grupları halinde.
    const minLen = L.pendingTts === 0 && !L.player.busy ? 12 : 60;
    const re = /[.!?…]+["'”’)\]]*\s+|\n+|[:;]\s+/g;
    let cut = -1;
    let m;
    while ((m = re.exec(L.text))) {
      const end = m.index + m[0].length;
      if (end >= minLen) { cut = end; break; }
    }
    if (cut < 0) {
      if (final) {
        // Sonda yarım kalmış ``` ihtimali yok sayılır.
        const rest = L.text.replace(/`+$/, '');
        L.text = '';
        if (rest.trim()) say(rest);
      }
      return;
    }
    const sentence = L.text.slice(0, cut);
    L.text = L.text.slice(cut);
    say(sentence);
  }
}

function speechText(t) {
  return t
    .replace(/\[sesli\]\s*/gi, '') // sesli mesaj işareti (model yanlışlıkla yazarsa okunmasın)
    .replace(/!\[[^\]]*\]\([^)]*\)/g, '')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/https?:\/\/\S+/g, 'bağlantı')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/^\s*[-*+]\s+/gm, '')
    .replace(/^\s*#+\s*/gm, '')
    .replace(/[*_#>|~]/g, '')
    .replace(/\p{Extended_Pictographic}|\u200d|\ufe0f/gu, '')
    .replace(/\s+/g, ' ')
    .trim();
}

function say(raw) {
  if (!L) return;
  const text = speechText(raw);
  if (!text || !/[\p{L}\p{N}]/u.test(text)) return;
  const me = L;
  const gen = L.gen;
  const item = { text };
  L.spoke = true;
  L.saying.push(item);
  L.pendingTts++;
  // İstekler sırayla gider (TTS motoru tek iş parçacıklı); çalma sırası korunur.
  L.ttsChain = L.ttsChain.then(async () => {
    if (L !== me || gen !== me.gen) return;
    try {
      const b64 = await S.rpc.call('voice.speak', { text });
      if (L === me && gen === me.gen) await play(b64, item);
    } catch (e) {
      me.saying = me.saying.filter((x) => x !== item);
      if (L === me && gen === me.gen) setSub(`Seslendirilemedi: ${e.message}`);
    }
  }).finally(() => {
    if (L !== me) return;
    if (gen === me.gen) me.pendingTts = Math.max(0, me.pendingTts - 1);
    maybeListen();
  });
}

/** Sesi sıraya koyar; ne söylendiği (yankı denetimi) ve ne kaldığı (gürültü keserse sürdürmek için) izlenir. */
function play(b64, item, clip = false) {
  const me = L;
  return me.player.enqueue(b64, {
    start: () => {
      const now = performance.now();
      me.said = me.said.filter((x) => now - x.at < 20000);
      me.said.push({ text: item.text, at: now });
      me.clip = clip;
    },
    end: () => { me.saying = me.saying.filter((x) => x !== item); },
  });
}

const clipKey = () => `${S.settings?.voice?.voice || 'female'}|${S.settings?.voice?.speed || 1}`;

/** Kısa yanıtları önceden seslendirir: uyandırılınca beklemeden çalınır. */
function prepareClips() {
  const key = clipKey();
  if (clips.key === key || clipsBusy) return clipsBusy;
  clipsBusy = (async () => {
    const made = { key };
    for (const [kind, texts] of Object.entries(CLIPS)) {
      made[kind] = [];
      for (const text of texts) { try { made[kind].push({ text, b64: await S.rpc.call('voice.speak', { text, keep: true }) }); } catch { /* */ } }
    }
    if (made.ack.length) clips = made;
  })().finally(() => { clipsBusy = null; });
  return clipsBusy;
}

function playClip(kind) {
  if (!L) return;
  const list = clips.key === clipKey() ? clips[kind] : null;
  if (!list?.length) { say(CLIPS[kind][0]); return; }
  L.spoke = true;
  const c = list[Math.floor(Math.random() * list.length)];
  play(c.b64, c, true).catch(() => {});
}

function maybeListen() {
  if (!L || L.mode !== 'active' || L.inSpeech || L.approval) return;
  if (L.player.busy || L.pendingTts > 0) return;
  if (L.closeAfterSpeech) { L.closeAfterSpeech = false; close(); return; }
  if (!L.agentDone) { if (L.state === 'speaking') setState('thinking'); return; }
  if (L.held || L.sttPending) return; // söylenen birazdan gönderilecek
  L.cuts = 0;
  if (L.state !== 'listening') setState('listening');
}

function stopSpeaking(stopAgent) {
  L.gen++;
  L.pendingTts = 0;
  L.text = '';
  L.saying = [];
  L.resume = [];
  L.player.stop();
  if (stopAgent) { L.waitAt = 0; L.work = null; }
  if (stopAgent && Chat.isRunning()) { L.ignoreRun = true; Chat.stopRun(); }
}

function interrupt() {
  if (!L || L.mode !== 'active') return;
  if (L.state === 'speaking' || L.player.busy || L.state === 'thinking') {
    stopSpeaking(true);
    L.agentDone = true;
    L.hush = false;
    L.held = null;
    setState('listening');
  } else if (L.muted) {
    toggleMute();
  }
}

// ---------------------------------------------------------------- onay
function showApproval(ev) {
  setState('approval');
  L.approvalBox.innerHTML = '';
  L.approvalBox.classList.remove('hidden');
  const answer = (a) => Chat.answerApproval(ev.id, a);
  L.approvalBox.append(
    h('div', { class: 'q' }, icon('shield'), ev.reason),
    h('div', { class: 'mono small nowrap', title: ev.summary }, ev.summary),
    h('div', { class: 'acts' },
      h('button', { class: 'btn primary sm', onclick: () => answer('allow') }, icon('check'), 'İzin ver'),
      h('button', { class: 'btn danger sm', onclick: () => answer('deny') }, 'Reddet')));
}

function hideApproval() {
  if (!L || !L.approval) return;
  L.approval = null;
  L.approvalBox.classList.add('hidden');
  L.approvalBox.innerHTML = '';
  settle();
}

/**
 * Onay sorusuna sesli yanıt: yalnızca açık bir "evet" izin verir (bkz. approvalAnswer). Anlaşılmazsa soru en çok MAX_ASKS kez
 * yinelenir: ortamdaki konuşmaya (televizyon) durmadan yanıt vermesin. Ekrandaki soru durur, sonraki "evet" yine geçerlidir.
 */
function voiceApproval(text) {
  L.you.textContent = text;
  // Kullanıcının sözü bitti: işin sonucu seslendirilir (konuşmaya başlayınca susturulmuştu).
  L.resume = [];
  if (L.hush === 'speech') L.hush = false;
  const a = approvalAnswer(text);
  if (a) { Chat.answerApproval(L.approval.id, a, 'voice'); return; }
  L.unclear = true;
  settle();
  if (++L.asks <= MAX_ASKS) say(L.asks < MAX_ASKS ? 'Anlayamadım. İzin veriyor musun?' : 'Yine anlayamadım. Ekrandan da seçebilirsin.');
}

/** İzin beklenirken yazıya dökülemeyen ses, kaçan bir "evet" olabilir: ekranda yazar, sessizlik gelirse soru yinelenir. */
function missedAnswer() {
  const me = L;
  const { sess, uttId, approval } = me;
  me.unclear = true;
  setTimeout(() => {
    if (L !== me || me.mode !== 'active' || me.sess !== sess || me.uttId !== uttId || me.approval !== approval) return;
    if (me.asks < MAX_ASKS && !me.sttPending && !me.player.busy && !me.pendingTts) voiceApproval('');
  }, ASK_MS);
}
