// Canlı sesli sohbet: dinle → yazıya çevir → ajana gönder → yanıtı cümle cümle seslendir → yeniden dinle.
//
// "Hey Feride" (bekleme kipi): canlı sohbet kapalıyken mikrofon açık kalır ve yalnızca uyandırma sözcüğü aranır.
// Duyulunca Feride hemen yanıt verir ("Evet, dinliyorum") ve dinlemeye geçer; bir süre konuşulmazsa beklemeye döner.
// Görev sürerken söylenenler görevi durdurmaz, ajana ek talimat olarak gider; "dur" demek durdurur. Kısa sesli
// komutlar (dur, sus, yeni sohbet, model değiştir…) ajana gitmeden hemen uygulanır.
// Kullanıcı sesini tanıttıysa yalnızca o dinlenir; başkasının sözü ve kullanıcının odadakilere söyledikleri ekranda kalır (bkz.
// "kim konuşuyor", "kime söylendi").
// Her şey yerelde çalışır: konuşma algılama tarayıcıda, Whisper ve Türkçe ses FerIDE'nin ses sunucularında.
import { S, renderStatusbar, saveSettings } from '../app.js';
import { h, icon, toast, confirmBox, basename, store } from '../util.js';
import { Mic, Player, encodeWav, joinClips, levelDb, softEdges, voicing, bytesToB64 } from '../audio.js';
import { Vad, loadNet } from '../vad.js';
import { matchWake, findWake, voiceCommand, pickModel, norm, spokenDuration, approvalAnswer, echoOf, tailOf, sentenceState, joinParts, addressee, notForHer } from '../voicecmd.js';
import * as Chat from './chat.js';
import * as Think from '../thinking.js';

let L = null;
let wakeError = '';
let syncing = null;
let retry = { n: 0, timer: 0 };

// Durum bulutsusu: pencere tepsideyken ya da simge durumundayken ekranın üstünde beliren renkli ışık (nebula.rs). Arayüz
// yalnızca durumu bildirir; ne zaman görüneceğine uygulama karar verir.
const ORB = {
  preparing: 'working', listening: 'listening', hearing: 'listening', approval: 'listening', transcribing: 'working', thinking: 'working',
  speaking: 'speaking',
};
const TROUBLE_MS = 4000;
let orbSent = '';
let troubleUntil = 0;
/** Şu an çalışan ajan görevleri (Telegram, zamanlanmış görev ve başka sohbetler dahil). */
const working = new Set();

/** Feride'nin durumunu bildirir. `again`: durum değişmese de bulutsu yeniden belirsin. */
export function orb(again = false) {
  const s = performance.now() < troubleUntil ? 'error'
    : L?.mode === 'active' ? (L.muted && L.state === 'listening' ? 'idle' : ORB[L.state] || 'idle')
      : working.size ? 'working' : 'idle';
  if (s === orbSent && !again) return;
  orbSent = s;
  window.ipc?.postMessage(`orb:${s}`);
}

/** Feride'ye ulaşılamıyor (model, mikrofon, ses motoru ya da çekirdek bağlantısı): bulutsu bir süre kırmızı yanar. */
export function trouble() {
  troubleUntil = performance.now() + TROUBLE_MS;
  orb(true);
  setTimeout(orb, TROUBLE_MS + 50);
}

/** Herhangi bir sohbetteki ajan olayı. */
export function orbAgent(ev) {
  if (ev.kind === 'start') working.add(ev.session);
  else if (ev.kind === 'done') {
    working.delete(ev.session);
    if (ev.error) { trouble(); return; }
  } else return;
  orb();
}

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
// Bir sesin konuşma olasılığı (bkz. vad.js). En yüksek yeri NOISE'u bulmayan ses gürültüdür, yazıya çevrilmez; CLEAR'ı bulan
// konuşmadır. Arası belirsizdir (kısık söz de oyun sesi de olabilir): çevrilir ama sırası en sonda gelir, üst üste boş çıkarsa
// seyrekleşir, Feride'nin sözünü kesmez ve izin sayılmaz.
const NOISE = 0.1;
const CLEAR = 0.4;
// Ses en az bu kadar süre konuşmaysa Feride yanıtını onun çevrilmesine kadar bekletir (tıkırtının tepesi de CLEAR'ı bulabilir).
const SPOKEN_MS = 200;
// Yazıya çevirme sırası (bkz. nextBatch): birlikte giden sözlerin arasına konan sessizlik ve toplam süreleri; boş çıkan her
// belirsiz sesten sonra uzayan ara.
const GAP_MS = 300;
const BATCH_MS = 25000;
const WEAK_WAIT_MS = 2000;
// Motor boşaldığında kullanıcı konuşuyorsa bekleyen sözü, süren sözüyle birlikte gider; o söz bundan uzunsa beklenmez.
const TOGETHER_MS = 5000;

// Bekleme kipi: ses kısa bir sessizlikle bitince parça denetlenir. Uzun ve kesintisiz seste (müzik, TV, uzun
// konuşma) parçanın bitmesi beklenmez: her 3 saniyede son ~3,6 saniye denetlenir.
const WAKE_END_MS = 450;
const WAKE_STEP_MS = 3000;
const WAKE_WIN_MS = 3600;
const WAKE_MAX_MS = 12000;
// Konuşma algılanmadan önceki ses saklanır: sözün başı kaçmasın (bkz. beginSpeech).
const PRE_MS = 1500;
// Gürültü tabanı için geçmiş: ~5 saniyelik ses düzeyi.
const HIST_FRAMES = 240;
// Feride konuşurken araya girmek için insan sesi en az 300 ms sürmeli; "dur" ve "sus" bundan kısadır ("sus"un çoğu
// fısıltı gibidir). Kısa sözler Feride susturulmadan yazıya çevrilir; bu komutlardan biriyse ya da kullanıcının sözünün
// devamıysa (en çok REPLY_MAX_MS) uygulanır (bkz. shortWord).
const WORD_MIN_MS = 120;
const WORD_VOICED_MS = 40;
const WORD_END_MS = 180;
const WORD_MAX_MS = 1300;
const REPLY_MAX_MS = 2500;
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
// Söz bitti mi? Bitmiş cümleye END_MS sessizlikten sonra yanıt verilir. Yarım cümlede ("yarın sabah için…", bkz.
// sentenceState) kullanıcı düşünüyordur: OPEN_MS beklenir. Yüklemi duyulmayan sözde ikisi de olabilir: yanıt hazırlanır ama
// MAYBE_MS dolmadan seslendirilmez.
const END_MS = 800;
const OPEN_MS = 2400;
const MAYBE_MS = 2200;
// Yanıtını duymadan sözünü sürdüren kullanıcının iki parçası tek mesaj olur (bkz. continuesLast): aradaki en uzun süre ve
// yanıtın en çok ne kadarı duyulmuş olabileceği. Bundan sonra söylenen, yanıta verilmiş bir karşılıktır.
const JOIN_GAP_MS = 8000;
const HEARD_MS = 1000;
// Söylenen yazıya döküldüğünde kullanıcı yeniden konuşmaya başlamışsa metin en çok bu kadar bekletilir (yarım cümle daha
// uzun): duraklayarak söylenen parçalar gönderilmeden birleşir.
const HOLD_MS = 2500;
const HOLD_OPEN_MS = 8000;
const HOLD_MAX_MS = 12000;
// Süren sözün kime ait olduğuna bu kadar süre konuşuldukça bakılır, son PROBE_WIN_MS'lik parçayla (bkz. probe).
const PROBE_MS = 900;
const PROBE_WIN_MS = 2000;
// Arkadaki konuşmanın (ör. televizyon) ölçülen düzeyi bu kadar süre geçerli sayılır. Kullanıcı ondan en az BG_DB yüksek sesle
// konuşuyorsa sustuğu düzeyden anlaşılır. Fark daha azsa kimin konuştuğuna da bakılır (bkz. faded): cümle sonunda ses 6–9 dB
// alçalır, yalnızca düzeye bakınca cümlelerin sonu kırpılıyordu (4 dB farkta %40'ı).
const BG_MS = 60000;
const BG_DB = 13;
// Kullanıcının sesi bu mikrofonda henüz tanınmadıysa art arda bu kadar söz yok sayılınca ses ayırma kendini duraklatır: sesi
// yanlış tanınan kullanıcı sağır bir Feride'yle kalmasın.
const STRIKES = 2;
// Anlaşılamayan ses: sayıldığı süre, kullanıcının konuşmasının beklendiği süre ve sesli uyarıdan önceki sessizlik (bkz.
// missedSpeech).
const MISSED_MS = 120000;
const EXPECT_MS = 20000;
const QUIET_MS = 3500;
/** Gecikmeli hoparlörden (Bluetooth, televizyon) gelen son sözcükleri, Feride sustuktan en çok bu kadar (ms) sonra biter. */
const TAIL_MS = 700;
// Ortamdan yabancı bir konuşma ya da konuşmaya benzeyen ama söz olmayan uzun bir ses (oyun, film) geldikten sonra bu süre
// boyunca net sözlerin de diline bakılır (bkz. transcribe).
const NOISY_MS = 600000;
const NOISE_MS = 2500; // baştaki ~0,45 ve sondaki en çok 0,8 sn sessizlikle birlikte: öksürük ve kapı sesi sayılmaz
// Türkçe olma olasılığı bu aralıktaki söz kuşkuludur (voice.rs LANGUAGE_*): elenir, ama bir dakika içinde yinelenir ya da
// sürdürülürse kabul edilir. Ölçü kiminin sesinde düşük çıkabilir; Feride ona sağır kalmamalı. "Tamam", "yarın" gibi tek başına
// da söylenen sözcüklerin yalnızca en kuşkulusu, o da gürültülü ortamda ve bir yanıt beklenmiyorken elenir. İzin ise kuşkuluyken
// hiç sayılmaz (bkz. sureYes).
const DOUBT = [0.005, 0.05];
const DOUBT_MS = 60000;
const MAX_ASKS = 3; // anlaşılmayan izin yanıtında sorunun sesli yinelenme sayısı
const ASK_MS = 2000; // …ve yazıya dökülemeyen bir sesten sonra yinelenmeden önce beklenen sessizlik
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
// Onay sorusu ve yinelenişi "evet", "hayır", "tamam" gibi yanıt sözleri içermez: hoparlörden kaçan ses onay sayılmasın.
const APPROVAL_TEXT = 'Bu işlem için iznin gerekiyor.';
const UNCLEAR_TEXT = 'Anlayamadım. İzin veriyor musun?';
const UNSURE_TEXT = 'Sesini tam seçemedim. İznini biraz daha uzun bir cümleyle söyler misin? Ekrandan da seçebilirsin.';
const NO_SPEAKER_TEXT = 'Bu bilgisayarda sesleri ayıramıyorum.';
let clips = { key: '' };
let clipsBusy = null;
/** Kullanıcının sesinin tanıtıldığı ya da tanındığı son mikrofon. */
let ownerMic = store('live.ownerMic');
/** Bu cihazda tanıtılan ses ({ enrolled }); ses ayırma bu bilgisayarda çalışmıyorsa null. */
let speaker = null;
/** Ses tanıtma penceresi açık: mikrofon ona bırakılır. */
let micLent = false;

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
  if (L?.mode === 'active' || micLent) return;
  const first = via === 'manual' && !store('live.introduced');
  if ((first || !L) && !(await ready(true))) return;
  if (first && speaker) {
    // İlk açılış: sesini tanıtması bir kez önerilir.
    store('live.introduced', true);
    if (!speaker.enrolled) await introduce(true);
  }
  if (micLent) return;
  if (L) activate({ via }); // bekleme kipinden; ses motorları hâlâ yükleniyorsa da: ilk söz bekletilir
  else await boot('active', via);
}

/** Ses tanıtma penceresini açar; canlı sohbet o sırada kapalıdır. Dönüş: ses tanıtıldı mı. */
export async function introduce(first = false) {
  if (micLent) return false;
  micLent = true;
  if (L) teardown();
  try {
    const done = await (await import('./enroll.js')).open({ first });
    if (done) speakerChanged({ enrolled: true }, done.mic);
    return !!done;
  } finally {
    micLent = false;
    syncStandby();
  }
}

/** Canlı sohbetten ses tanıtma: pencere kapanınca sohbet yeniden açılır. */
async function introduceAndReturn() {
  await introduce();
  open();
}

/** Tanıtılan ses değişti ya da silindi. `mic`: tanıtıldığı mikrofon. */
export function speakerChanged(sp, mic = null) {
  speaker = sp;
  store('live.ownerMic', ownerMic = mic);
  if (L) showGuard();
}

/** Kapatır; "Hey Feride" açıksa mikrofon bekleme kipinde kalır. */
export function close() {
  if (!L) return;
  if (L.mode === 'active' && S.settings?.voice?.wake_word && !wakeError) { toStandby(false); return; }
  teardown();
}

/** Pencere tepsiye alındı: açık canlı sohbet biter. Bekleme kipindeki dinleyiciye dokunulmaz ("Hey Feride" tepside de duyar). */
export function windowHidden() {
  if (isActive()) close();
  orb(true);
}

/** Her yerden çağırma kısayolu (Ctrl+Alt+Boşluk ya da yedeği): dinlemeye geçer; Feride konuşuyorsa susturur; dinliyorsa kapatır. */
export function summon() {
  if (L?.mode === 'active') {
    if (L.player.busy || L.pendingTts) {
      stopSpeaking(false);
      L.sent = null;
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
    if (!S.settings?.voice?.wake_word || micLent) {
      wakeError = '';
      if (L?.mode === 'standby') teardown();
      renderStatusbar();
      return;
    }
    if (L) { if (L.warm) prepareClips(); renderStatusbar(); return; }
    wakeError = '';
    renderStatusbar();
    // Bu arada canlı sohbet açıldıysa ya da ses tanıtılıyorsa mikrofon oradadır.
    if (await ready(false) && !L && !micLent) {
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

/** "Hey Feride" dinleyicisi açılamadı. Bilgisayar yeni açılırken ilk deneme boşa çıkabilir: ikincisi de olmazsa bulutsu kızarır. */
function wakeFailed(why) {
  wakeError = why;
  if (retry.n === 1) trouble();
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
  speaker = st.speaker || null;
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
    floor: -60, near: -60, inSpeech: false, loudMs: 0, riseMs: 0, silenceMs: 0, uttMs: 0, utt: [], pre: [], preMs: 0, peakDb: -100,
    frameMs: 21, micDb: -100, raf: 0, text: '', inCode: false, codeSaid: false, pendingTts: 0,
    ttsChain: Promise.resolve(), agentDone: true, approval: null, bargeIn: store('live.bargein') !== false,
    lastActivity: performance.now(), quietUntil: 0, greetUntil: 0, checking: false, parts: [], seg: null,
    spec: null, hush: false, warm: false, closeAfterSpeech: false, ignoreRun: false, waitingSend: false, holdMs: 0, workSub: '',
    hist: new Float32Array(HIST_FRAMES), histN: 0, wakeInside: false, uttId: 0, stab: false, stabAt: 0, stabKey: null, stabN: 0, stabLen: 0,
    vst: null, voiced: false, soft: false, voicedMs: 0, softMs: 0, lastVoicedMs: 0, waitAt: 0, waitSaid: false, prog: null,
    // Konuşma algılama ağı (yüklenemediyse null: her ses konuşma sayılır), çalıştığı süre ve süren sözün en yüksek olasılığı.
    vad: null, vadOn: false, vadUntil: 0, chance: 0,
    // Yazıya çevirme: bekleyenler, çevrilen, süren istek sayısı, kullanıcının son sözünün sıraya girdiği ve metne dökülen son
    // sözün bittiği an; belirsiz seslere verilen ara (bkz. weakMiss).
    queue: [], batch: [], running: 0, sttAt: 0, heardEnd: 0, weakN: 0, weakAt: 0,
    // Gönderim sırası, bekletilen metin; `sess` her canlı sohbette artar.
    sends: Promise.resolve(), held: null, sess: 0,
    // Son gönderilen sesli mesaj (bkz. continuesLast), yanıtın en erken seslendirileceği an ve onu bekleyen cümle.
    sent: null, amending: false, sniffing: false, speakAt: 0, gate: null, startAt: 0, open: false,
    // Feride konuşurken söylenmekte olan kısa söz, onun çevrilmesi, sırada bekleyen (bkz. shortWord) ve böyle duyulan son "dur".
    word: null, wordBusy: false, wordNext: null, cmd: null,
    // Süren araç işi ({at, told}), son sesin bittiği an ve bu turda bir şey söylendi mi (bkz. waitNotice).
    work: null, soundAt: 0, spoke: false,
    missed: [], missedSaid: false, note: null, frameAt: 0, still: 0, watch: 0,
    // Seslendirme: söylenmekte olan cümleler, kesilince kalanlar, son söylenenler (yankı denetimi), gürültüyle kesilme sayısı.
    saying: [], resume: [], said: [], cuts: 0, overPlay: false, uttApproval: null, clip: false,
    // Feride'nin sesinin duyulduğu son an. `leak`: o konuşurken mikrofona kaçan ses (bkz. measureLeak); `uttLeak`: süren sözden
    // önceki hali. `lead`: Feride konuşmaya başlayalı kaç ms'dir mikrofonda ses yok. `youDb`: kullanıcının son sözünün düzeyi.
    // `onAt`: mikrofonda konuşmaya benzer ses duyulan son an; `mixed`: bu ses Feride başlamadan önce de vardı.
    playedAt: -1e9, leak: { part: 0, db: -100, ms: 0 }, uttLeak: null, lead: 0, youDb: 0, onAt: -1e9, mixed: false,
    // Ortamdan söz olmayan ve dili kuşkulu bir ses gelen son an; izin sorusunun kaç kez yinelendiği, yanıt anlaşılmadı mı,
    // "evet" dendi ama diline bakılamadı mı.
    noisyAt: -1e9, doubtAt: -1e9, asks: 0, unclear: false, unchecked: false,
    // Kim konuşuyor: süren söz başkasının mı, bu sözdeki denetimler, arkadaki konuşmanın ve kullanıcının düzeyi (dB), ekrandaki
    // yok sayılan sözler, art arda yok sayılanlar, ses ayırma duraklatıldı mı
    // (auto: kendisi, user: kullanıcı), Feride'nin sesi kısıldı mı.
    foreign: false, probe: newProbe(0), bg: null, mineDb: null, skips: [], strikes: 0, paused: false, ducked: false,
    // Kime söylendi: başkasının, Feride'nin ve Feride'ye söylenmeyen son sözün anı; yanıtın "[bana değil]" olabilecek başı.
    otherAt: -1e9, herAt: -1e9, asideAt: -1e9, sniff: null, lvlN: 0,
  };
}
const newProbe = (at) => ({ busy: false, at, tailAt: 0, n: 0, mine: false, others: 0, turn: 0 });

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
    else wakeFailed(`Mikrofon açılamadı: ${e.message}`);
    if (L === me) teardown();
    return false;
  }
  if (L !== me) { me.mic.stop(); return false; }
  watchMic(me);
  loadNet().then((net) => { me.vad = new Vad(net); }).catch((e) => console.error(e));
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
    else wakeFailed(`Konuşma tanıma başlatılamadı: ${e.message}`);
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
      wakeFailed(`Mikrofon açılamadı: ${e.message}`);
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
  orb();
}

/** Canlı sohbet kapandı: başka sohbetlerdeki işler modeli beklemeden kullanabilir. */
function released() {
  S.rpc.call('voice.released').catch(() => {});
}

/** Bekleme kipinden canlı sohbete geç (uyandırma sözcüğü ya da kısayol). */
function activate({ via = 'wake', command = '', who = '' } = {}) {
  if (!L || L.mode !== 'standby') return;
  L.mode = 'active';
  L.via = via;
  L.seg = null;
  L.parts = [];
  buildUi();
  enterActive();
  if (talking()) setState('hearing');
  renderStatusbar();
  // "Hey Feride"yi kim söylerse söylesin Feride uyanır; arkasından söylenen istek ise ancak kullanıcınınsa yapılır.
  who = judge(who);
  if (command && who !== 'other') {
    L.player.chime('ok');
    handleText(command, { endAt: performance.now() - WAKE_END_MS, who });
    return;
  }
  if (command) showSkip(command, 'other');
  greet();
}

function enterActive() {
  L.sess++;
  L.queue = [];
  L.held = null;
  L.sent = null;
  L.note = null;
  L.resume = [];
  L.cuts = 0;
  Object.assign(L, { foreign: false, skips: [], strikes: 0, paused: false, sniff: null });
  showGuard();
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
  if (!talking() && L.warm) playClip('ack');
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
    waitAt: 0, prog: null, held: null, sent: null, work: null, word: null, foreign: false, ducked: false, skips: [], queue: [],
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
  const skipBox = h('div', { class: 'live-skips' });
  const guard = h('button', { class: 'live-guard tiny hidden', onclick: guardClick });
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
      guard,
      h('span', { class: 'muted small nowrap grow' }, modelName || ''),
      h('button', { class: 'icon-btn', title: 'Kapat (Esc)', onclick: close }, icon('x'))),
    h('div', { class: 'live-stage' }, orb, label, sub),
    h('div', { class: 'live-transcript' }, you, her),
    skipBox,
    approvalBox,
    h('div', { class: 'live-controls' }, muteBtn, stopBtn, endBtn),
    h('div', { class: 'live-hint tiny muted' }, 'Görev sürerken konuşursan söylediğin ajana ek talimat olarak gider; "dur" dersen durur. '
      + 'Sesli komutlar: "sus", "kapat" ya da "görüşürüz", "yeni sohbet", "modeller neler", "… modeline geç", "düşünmeyi aç/kapat", "diğer işi durdur"'
      + `${speaker ? ', "yalnızca beni dinle"' : ''}.`),
    h('label', { class: 'check tiny muted live-opt', title: 'Açıkken Feride konuşurken konuşmaya başlarsan susar. Hoparlör sesi mikrofona kaçıp kendi sözünü kesiyorsa kapat ya da kulaklık kullan.' },
      barge, 'Konuşurken sözünü kesebileyim'));
  Object.assign(L, { el, orb, label, sub, you, her, skipBox, guard, approvalBox, muteBtn });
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
  orb(prev === 'preparing' && s === 'standby'); // "Hey Feride" dinlemeye hazır
  if (!L.el) { if (prev !== s) renderStatusbar(); return; } // bekleme kipinde ekran yok
  L.el.dataset.state = L.muted && (s === 'listening' || s === 'hearing') ? 'muted' : s;
  L.label.textContent = L.muted && s === 'listening' ? STATE_LABEL.muted
    : s === 'hearing' && guarding() && !L.probe.mine ? 'Duyuyorum…' : STATE_LABEL[s] || s; // kim olduğu henüz belli değil
  if (s === 'listening') setSub(idleSub());
  if (s === 'thinking' && prev !== 'thinking') setSub(L.workSub || '');
  if (s === 'hearing' || s === 'transcribing') setSub('');
  if (s === 'approval') {
    // Uzun söz tek sözcükten daha iyi anlaşılır. Bunu Feride sesli önermez: kendi sesinin yankısı izin sanılmasın.
    const yes = L.unclear || separating() ? '"Evet, izin veriyorum"' : '"Evet"';
    setSub(`${L.unclear ? 'Anlayamadım. ' : ''}${yes} ya da "hayır" de, veya aşağıdan seç.`);
  }
  if (s === 'speaking') setSub(L.bargeIn ? 'Araya girmek için konuşmaya başla ya da küreye dokun.' : 'Susturmak için küreye dokun.');
}

function setSub(t) { if (L?.sub) L.sub.textContent = t; }

/** Ekranı o anki gerçek duruma getirir (kullanıcı konuşuyor mu, söz çevriliyor mu, Feride konuşuyor mu…). */
function settle() {
  setState(L.approval ? 'approval' : talking() ? 'hearing' : pending() ? 'transcribing' : L.player.busy ? 'speaking'
    : L.agentDone ? 'listening' : 'thinking');
}

/** Dinlerken gösterilen satır: kısa süreli bir not (ör. "duydum ama anlayamadım") varsa o. */
function idleSub() {
  if (L.muted) return 'Konuşmak için mikrofonu aç (M).';
  if (L.inSpeech && L.foreign) return 'Başka biri konuşuyor; seni bekliyorum.';
  return L.note && performance.now() < L.note.until ? L.note.text : 'Konuşabilirsin.';
}

function toggleMute() {
  if (!L || L.mode !== 'active') return;
  L.muted = !L.muted;
  L.mic.setMuted(L.muted);
  L.muteBtn.classList.toggle('off', L.muted);
  L.muteBtn.innerHTML = '';
  L.muteBtn.append(icon(L.muted ? 'micOff' : 'mic'));
  orb();
  if (L.muted && L.inSpeech) { L.inSpeech = L.foreign = false; L.utt = []; L.spec = null; release(); }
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
  if (L.gate && L.frameAt >= L.speakAt) { L.gate(); L.gate = null; }
  const db = levelDb(f);
  L.micDb = db;
  if (L.mode === 'active' && ++L.lvlN % 3 === 0) sendLevel(db);
  const ms = L.frameMs;
  // İnsan sesine benzerlik (perdeli titreşim): uğultu, hışırtı ve tıkırtı konuşma sayılmaz, Whisper'a gönderilmez
  // (gürültüde Whisper olmayan sözler uydurabiliyor).
  const vr = voicing(f, L.mic.rate, L.vst);
  L.vst = vr.st;
  f.v = db > L.floor + 6 ? vr.v : 0;
  f.p = speechChance(f, db);
  L.voiced = f.v > VOICED;
  L.soft = f.v > SOFT;
  // Gürültü tabanı: son ~5 saniyedeki ses düzeylerinin alt %10'u. Konuşmadaki kısa duraklamalar tabanı gösterir;
  // sürekli bir uğultu (fan, klima) ise birkaç saniyede taban sayılır ve konuşma sanılıp durmadan işlenmez.
  if (!L.muted) {
    L.hist[L.histN % HIST_FRAMES] = db;
    L.histN++;
    if (L.histN % 12 === 0) {
      L.floor = recentDb(HIST_FRAMES, 0.1);
      L.near = recentDb(70, 0.4);
    }
  }
  if (!L.inSpeech) {
    L.pre.push(f);
    L.preMs += ms;
    while (L.preMs > PRE_MS && L.pre.length > 1) { L.pre.shift(); L.preMs -= ms; }
  }
  if (L.mode === 'standby') standbyFrame(f, db, ms);
  else {
    if (L.waitAt || L.work) waitNotice();
    activeFrame(f, db, ms);
  }
}

/** Konuşanın ses düzeyi: durum bulutsusu sesle birlikte kabarır (saniyede ~15 kez). */
function sendLevel(db) {
  const x = L.player.busy ? L.player.level() : L.muted ? -100 : db;
  window.ipc?.postMessage(`lvl:${Math.max(0, Math.min(1, (x + 60) / 45)).toFixed(2)}`);
}

/** Çerçevenin konuşma olasılığı (0..1). Sessizlikte hesaplanmaz: "Hey Feride" bütün gün dinler. */
function speechChance(f, db) {
  if (!L.vad) return 1;
  if (L.inSpeech || db > L.floor + 6) L.vadUntil = L.frameAt + 500;
  if (L.frameAt > L.vadUntil) { L.vadOn = false; return 0; }
  if (!L.vadOn) { L.vadOn = true; L.vad.reset(); for (const x of L.pre.slice(-14)) L.vad.push(x, L.mic.rate); }
  return L.vad.push(f, L.mic.rate);
}

/** Çerçevelerin en yüksek konuşma olasılığı ve insan sesine benzerliği `min`i aşanların süresi. */
const chanceOf = (frames) => frames.reduce((m, f) => Math.max(m, f.p), 0);
/**
 * Ne kadar net bir konuşma? Konuşma parçalarının olasılıkları logaritmik ölçekte ortalanır: 0,9 ile 0,999 ayrılsın. Kalabalık
 * uğultusu ve yaratık sesleri de konuşmaya benzer ama ondan bu kadar emin olunmaz: 238 oyun sesinde en çok 3,1 çıktı,
 * yakından söylenen sözlerin %95'inde MURKY'nin üstünde.
 */
const clarity = (frames) => {
  const speech = frames.filter((f) => f.p >= CLEAR);
  return speech.reduce((s, f) => s + Math.min(6, Math.log(f.p / (1 - f.p))), 0) / (speech.length || 1);
};
const MURKY = 3.6;
const voicedIn = (frames, min, chance = 0) => frames.filter((f) => f.v > min && f.p >= chance).length * L.frameMs;

function trackSpeech(f, db, ms) {
  L.utt.push(f);
  L.uttMs += ms;
  L.peakDb = Math.max(L.peakDb, db);
  L.chance = Math.max(L.chance, f.p);
  // Müzik, oyun sesi ya da tıkırtı sözün sürdüğünü göstermez: olasılığı süren sözünkinin çok altındadır.
  const speech = f.p >= Math.max(NOISE, 0.3 * L.chance);
  if (L.voiced) L.voicedMs += ms;
  if (L.voiced && speech) { L.lastVoicedMs = L.uttMs; L.open = false; }
  if (L.soft) L.softMs += ms;
  L.lowMs = L.bg && db <= L.bg.db + 3 ? L.lowMs + ms : 0;
  // Sessizlik: gürültü tabanına yakın ya da konuşmanın tepe düzeyinin çok altında. Arkada başkası konuşurken kullanıcı
  // susunca düzey onunkine iner; söz orada biter.
  const quiet = Math.max(L.floor + 6, Math.min(L.peakDb - 24, L.floor + 14), overBg() ? L.bg.db + 3 : -200);
  if (db <= quiet || !speech) { L.silenceMs += ms; return; }
  L.silenceMs = 0;
  if (!L.spec) return;
  // Söz "s", "ş", "t" gibi titreşimsiz bir sesle sürüyor olabilir: yarım cümlede insan sesi hemen aranmaz.
  L.open = endLimit() === OPEN_MS;
  if (L.spec.shown) setSub('');
  L.spec = null;
}

/** Son `n` çerçevenin ses düzeylerinde `q` oranındaki sıra değeri. */
function recentDb(n, q) {
  const m = Math.min(n, L.histN);
  const a = Array.from({ length: m }, (_, i) => L.hist[(L.histN - 1 - i) % HIST_FRAMES]).sort((x, y) => x - y);
  return a[Math.floor(m * q)];
}

/**
 * Yüksek ses yeterince (`need` ms) sürdüyse konuşma başlamıştır. Kısa dalgalanmalar (hece araları) sayımı sıfırlamaz.
 * Sessiz çerçevede başlamaz: Feride susunca `need` küçülür, o sırada bitmiş kısa bir söz boş yere yeni söz sayılıyordu.
 */
function risen(loud, ms, need) {
  L.loudMs = loud ? L.loudMs + ms : Math.max(0, L.loudMs - ms * 0.5);
  L.riseMs = L.loudMs > 0 ? L.riseMs + ms : 0;
  return loud && L.loudMs >= need;
}

function beginSpeech() {
  L.inSpeech = true;
  L.uttId++;
  L.startAt = performance.now() - L.riseMs;
  // Sözün başı: sesin yükselmeye başladığı yerin biraz öncesi. Feride konuşurken algılama daha uzun sürer; sabit 450 ms
  // saklanınca ilk sözcük kesiliyordu.
  const keep = Math.max(450, L.riseMs + 300);
  while (L.preMs > keep && L.pre.length > 1) { L.pre.shift(); L.preMs -= L.frameMs; }
  L.foreign = false;
  L.probe = newProbe(Math.max(0, L.preMs - L.riseMs));
  L.overPlay = L.player.busy; // Feride konuşurken başladı: kendi sesinin yankısı olabilir
  if (!L.overPlay) L.word = null;
  L.uttLeak = leakBefore();
  L.uttApproval = L.approval?.id || null; // hangi onay sorusuna yanıt (sorudan önce başlayan söz yanıt sayılmaz)
  L.stabKey = null;
  L.stabN = 0;
  L.stabAt = 0;
  L.open = false;
  // Konuşmanın başlangıcı (algılanana kadar geçen süre) da konuşmadır: "Dur" gibi tek heceli komutlar kısa sayılıp atılmasın.
  L.holdMs = L.loudMs;
  L.utt = L.pre.slice();
  L.uttMs = L.preMs;
  L.voicedMs = voicedIn(L.utt, VOICED);
  L.softMs = voicedIn(L.utt, SOFT);
  L.chance = chanceOf(L.utt);
  L.lastVoicedMs = L.uttMs;
  L.peakDb = -100;
  L.silenceMs = 0;
  L.lowMs = 0;
  L.loudMs = 0;
  L.spec = null;
}

/** `back`: söz bu kadar ms önce bitti (bkz. splitAt). */
function endSpeech(back = 0) {
  const r = {
    frames: ownPart(L.utt, L.silenceMs), clip: cutTail(L.utt, L.silenceMs), foreign: L.foreign, ducked: L.ducked, spec: L.spec,
    speechMs: L.uttMs - L.preMs - L.silenceMs + (L.holdMs || 0), voicedMs: L.voicedMs, softMs: L.softMs, chance: L.chance,
    spoken: L.utt.filter((f) => f.p >= CLEAR).length * L.frameMs >= SPOKEN_MS,
    inside: L.wakeInside, overPlay: L.overPlay, leak: L.uttLeak, approval: L.uttApproval,
    // Konuşmanın başladığı ve sustuğu an (gürültüde sessizlik ölçülemez: son insan sesine bakılır).
    startAt: L.startAt, endAt: performance.now() - back - Math.max(L.silenceMs, L.uttMs - L.lastVoicedMs - 150),
  };
  // Konuşmanın duyulduğu son yer: ardından gelen gürültü sayılmaz.
  const after = L.utt.length - 1 - L.utt.findLastIndex((f) => f.p >= CLEAR);
  r.tail = performance.now() - back - after * L.frameMs - L.playedAt < TAIL_MS;
  L.inSpeech = false;
  L.foreign = false;
  L.wakeInside = false;
  L.utt = [];
  L.pre = [];
  L.preMs = 0;
  L.spec = null;
  return r;
}

/**
 * Yazıya çevirir. `purpose`: speech (bitmiş söz), word (Feride konuşurken kısa söz: "dur", "sus"), early (kısa duraklamada
 * erken çeviri; yalnızca boştaki ekran kartında), check (konuşma sürerken ara denetim), wake ("Hey Feride" denetimi). Ekran
 * kartı meşgulse early ve check atlanıp hata verir: üst üste binen işler asıl sözün çevrilmesini geciktirmesin. Dönüş:
 * {text, engine, who, ambient, turkish}; `who` (me | unsure | other) yalnızca kullanıcı sesini tanıttıysa vardır ve yazıya
 * çevirmenin yanında belirlenir (speaker.rs); zaten biliniyorsa istenmez. `ambient`: ortamdan geldiği anlaşılan metin (yabancı
 * dildeki konuşma, kalabalık uğultusundan uydurulan söz); `text` o zaman boştur.
 *
 * Net konuşmaya benzemeyen (`clear`, bkz. clarity) kayıttan söz çıkınca kayıt gerçekten Türkçe mi diye de bakılır (`turkish`:
 * olasılığı). Oyundaki, filmdeki yabancı konuşma ise nettir ve yedide biri Türkçe bir söz gibi yazılır ("Yes" → "Evet."): öyle
 * bir ses duyulduktan sonra, izin sorulurken ve konuşma akışı dışında (ilk sözde, uzun sessizlikten sonra) her kaydın diline
 * bakılır. ~0,3 sn sürdüğünden sessiz odadaki karşılıklı konuşmada yapılmaz.
 */
async function transcribe(frames, purpose = 'speech', who = true, clear = clarity(frames)) {
  const wav = encodeWav(frames, L.mic.rate);
  const me = L;
  const t0 = performance.now();
  me.running++;
  try {
    // Konuşma tarayıcıda zaten ayrıldı: sunucudaki ikinci VAD kapalı (kaydı bütünüyle atabiliyordu).
    const noisy = t0 - me.noisyAt < NOISY_MS;
    const flowing = me.heardEnd > 0 && t0 - me.lastActivity < EXPECT_MS;
    const check = !['wake', 'word'].includes(purpose) && (clear < MURKY || !!me.approval || noisy || !flowing);
    const doubt = t0 - me.doubtAt < DOUBT_MS ? 'keep' : noisy && !justAsked() ? 'drop' : 'answers';
    const r = await S.rpc.call('voice.transcribe', {
      audio: bytesToB64(wav), mime: 'audio/wav', vad: false, purpose, who, check, doubt, info: true,
    });
    me.sttRough = r.engine === 'cpu-fast'; // küçük modelle, kabaca çevrildi
    const noise = !r.text && purpose !== 'word' && frames.length * me.frameMs >= NOISE_MS && chanceOf(frames) >= CLEAR;
    if (r.ambient || noise) me.noisyAt = performance.now();
    return r;
  } finally {
    // Son çevirinin süresi: ekran kartı model sunucusuyla meşgulken uzar; uzun konuşmadaki ara denetimler seyrekleşir.
    me.sttMs = performance.now() - t0;
    me.running--;
  }
}

// ------------------------------------------------ bekleme kipi ("Hey Feride")
function standbyFrame(f, db, ms) {
  const now = performance.now();
  nextCheck();
  // Feride'nin kendi sesi (ör. yanıtı sesli okuma) uyandırma sayılmasın.
  if (L.player.busy || Chat.isSpeaking()) L.quietUntil = now + 600;
  if (!L.inSpeech) {
    if (now < L.quietUntil) { L.loudMs = 0; return; }
    if (!risen(db > Math.max(L.floor + 10, -55), ms, 120)) return;
    beginSpeech();
    L.seg = { next: WAKE_STEP_MS, checked: 0, vAt: 0, frames: null };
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
      const win = L.utt.slice(from);
      seg.checked = L.utt.length;
      seg.vAt = L.voicedMs;
      if (worthHearing(chanceOf(win))) windowCheck(win, seg, from);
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
    const chance = chanceOf(part);
    if (chance < NOISE) return;
    L.parts.push({ frames: part, anywhere, seg, chance });
    while (L.parts.length > 1 && L.parts.reduce((n, p) => n + p.frames.length, 0) * ms > WAKE_MAX_MS) L.parts.shift();
    nextCheck();
  }
}

/** Sıradaki parçaları denetler. Önceki denetim sürerken ya da belirsiz seslere ara verilmişken bekleyenler tek kayıt olur. */
function nextCheck() {
  const { parts } = L;
  const chance = Math.max(...parts.map((p) => p.chance));
  if (!parts.length || L.checking || !worthHearing(chance)) return;
  L.parts = [];
  if (parts.length === 1) runCheck(parts[0].frames, parts[0].anywhere, chance);
  else runCheck(joinClips(parts.map((p) => p.frames), L.mic.rate, GAP_MS), true, chance);
}

/** Bu olasılıktaki ses şimdi yazıya çevrilsin mi? Belirsiz seslere üst üste boş çıktıkça uzayan aralar verilir. */
const worthHearing = (chance) => chance >= CLEAR || (chance >= NOISE && performance.now() >= L.weakAt);

/** Belirsiz bir sesten söz çıkmadı. */
function weakMiss() {
  const now = performance.now();
  L.weakN = now - L.weakAt > 20000 ? 1 : Math.min(3, L.weakN + 1);
  L.weakAt = now + L.weakN * WEAK_WAIT_MS;
}

/** Süren uzun bir sesin son penceresi: "Hey Feride" bulunursa sohbet hemen açılır, cümlenin sonu komut olur. */
function windowCheck(frames, seg, from) {
  const me = L;
  me.checking = true;
  transcribe(frames, 'wake').then((r) => r.text, () => '').then((t) => {
    me.checking = false;
    if (L !== me || me.mode !== 'standby') return;
    const cmd = meaningful(t) ? findWake(t) : null;
    if (cmd === null) { if (chanceOf(frames) < CLEAR) weakMiss(); return; }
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
    me.parts = me.parts.filter((p) => p.seg !== seg);
    fullCheck(seg.frames ? seg.frames.slice(from) : frames);
  });
}

async function runCheck(frames, anywhere, chance) {
  const me = L;
  me.checking = true;
  let cmd = null;
  let who = '';
  try {
    let text;
    ({ text, who } = await transcribe(frames, 'wake'));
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
    activate({ via: 'wake', command: cmd, who });
    return;
  }
  if (chance < CLEAR) weakMiss();
}

async function fullCheck(frames) {
  const me = L;
  me.checking = true;
  let r = { text: '' };
  try { r = await transcribe(frames); } catch { /* */ }
  me.checking = false;
  if (L !== me || me.mode !== 'standby') return;
  activate({ via: 'wake', command: findWake(r.text) || '', who: r.who });
}

// ------------------------------------------------ canlı sohbet
function activeFrame(f, db, ms) {
  const now = performance.now();
  if (heldReady()) sendHeld();
  runQueue();
  // Söylenen yazıya çevrilirken de dinlenir: hemen ardından söylenen söz kaybolmaz.
  if (L.muted || L.state === 'preparing') return;
  // Uyandırmayla/kısayolla açılan sohbet bir süre konuşulmazsa beklemeye döner.
  if (L.via !== 'manual' && !talking() && L.state === 'listening' && L.agentDone && !L.player.busy && !L.pendingTts
    && !L.batch.length && now - L.lastActivity > IDLE_MS) {
    if (S.settings?.voice?.wake_word && !wakeError) toStandby(true);
    else { L.player.chime('bye'); teardown(); }
    return;
  }
  const playing = L.player.busy;
  const on = db > L.floor + 10 && L.soft;
  if (!L.inSpeech) f.leak = L.leak;
  if (playing) {
    // Feride başlarken zaten süren ses onun yankısı olamaz: sessizlik gelene kadar ölçülmez.
    if (now - L.playedAt > 200) L.mixed = now - L.onAt < 300;
    else if (L.mixed) L.mixed = on || now - L.onAt < 300;
    if (L.mixed || now - L.playedAt > 200) L.lead = 0;
    L.playedAt = now;
    if (!L.inSpeech && !L.mixed) measureLeak(on, db, ms);
  }
  if (on) L.onAt = now;
  // Feride konuşmaya başlayınca süren belirsiz ses orada biter: kendi sesinin yankısı ona karışıp kullanıcının sözü sanılmasın.
  if (playing && L.inSpeech && !L.foreign && !talking()) endUtterance();
  // Feride konuşurken araya girmek için daha kararlı bir ses gerekir (hoparlör sesi mikrofona kaçabilir). Yankı aynı yanıtı iki
  // kez kestiyse o yanıt bitene kadar sesle kesilmez (küre ve Boşluk yine keser); gürültü kestiyse bkz. wary.
  if (playing && !L.inSpeech && (!L.bargeIn || (L.cuts >= 2 && leakBefore().part > 0.4))) {
    if (L.bargeIn) shortWord(f, db, -36, ms);
    return;
  }
  // "Evet, dinliyorum" gibi kısa yanıtlar çalınırken hemen konuşmaya başlanır: ilk sözler kaçmasın.
  const thr = playing ? cutLevel() : Math.max(L.floor + 10, -58);
  if (!L.inSpeech) {
    // Feride konuşurken yalnızca insan sesi araya girebilir (kapı, klavye gibi gürültüler sözünü kesmesin).
    if (risen(db > thr && (!playing || L.voiced), ms, playing ? (L.clip ? 200 : 300) : 130)
      && (!playing || chanceOf(L.pre.slice(-Math.ceil(L.riseMs / ms))) >= CLEAR)) { startUtterance(); return; }
    if (playing || L.word) shortWord(f, db, Math.min(thr, -36), ms);
    return;
  }
  const before = L.chance;
  trackSpeech(f, db, ms);
  if (before < CLEAR && L.chance >= CLEAR) speechFound();
  if (guarding() && !L.probe.busy && L.chance >= CLEAR && !(playing && !L.bargeIn)) {
    if (faded() && L.uttMs - L.probe.tailAt >= 400) probe(L.lowMs);
    else if (L.uttMs - L.silenceMs - L.probe.at >= PROBE_MS) probe();
  }
  if (L.foreign) { foreignFrame(f, db, ms, playing); return; }
  if (L.word) shortWord(f, db, -36, ms); // araya giren sözün başı: "dur" olabilir
  const speechMs = L.uttMs - L.preMs - L.silenceMs + (L.holdMs || 0);
  // Kısa bir duraksamada konuşma şimdiden yazıya çevrilir; sessizlik sürerse bu sonuç kullanılır (~0,5 sn kazanç). Metin,
  // cümlenin bitip bitmediğini de gösterir.
  if (!L.spec && L.silenceMs >= 350 && speechMs >= MIN_SPEECH_MS && L.softMs >= MIN_HUMAN_MS && canCheck()) L.spec = early();
  const limit = endLimit();
  if (L.spec?.state === 'open' && L.silenceMs >= END_MS && !L.spec.shown) { L.spec.shown = true; setSub('Seni bekliyorum, devam et.'); }
  // Gürültülü ortamda ses düzeyi düşmez, konuşmanın bittiği sessizlikten anlaşılamaz: insan sesinin kesilmesi de
  // bitiş sayılır. İnsan sesi hiç yoksa (uğultu, tıkırtı, hışırtı) kayıt Whisper'a gönderilmeden atılır.
  if (L.uttMs >= 1500 && (L.softMs < MIN_HUMAN_MS || L.chance < NOISE)) { discardUtterance(); return; }
  if (L.voicedMs >= 100 && L.uttMs - L.lastVoicedMs >= (L.open ? OPEN_MS : limit) + 100) { endUtterance(); return; }
  // Arkada müzik varken insan sesi de kesilmeyebilir: uzun konuşmada metin ara ara çıkarılır; iki denetimde aynıysa
  // konuşma bitmiş sayılır, ikisinde de anlamlı söz yoksa ses atılır.
  // Her denetim konuşmanın tamamını yeniden çevirir: çeviri yavaşken (ekran kartı meşgul) sıklığı azalır, yoksa
  // istekler konuşma tanımada birikir ve söylenenler dakikalarca geç yazıya döker.
  if (!L.stab && L.uttMs >= (L.wakeInside ? 2000 : 4000) && now - L.stabAt >= Math.max(1500, 2 * (L.sttMs || 0)) && canCheck()) stabilityCheck();
  if (L.silenceMs >= limit) endUtterance();
  else if (L.uttMs >= 30000) {
    // 30 sn kesintisiz ses: çoğunlukla müzik ya da TV. Sohbet sürerken anlamlı söz duyulduysa ya da motor meşgul olduğundan
    // hiç denetlenemediyse kullanıcı uzun konuşuyordur; söylediği atılmaz.
    if ((L.stabKey || (L.stabKey === null && talking())) && now - L.lastActivity < 45000) endUtterance();
    else { note('Uzun süredir kesintisiz ses var (müzik ya da televizyon olabilir). Seni dinliyorum.'); discardUtterance(); }
  }
}

/**
 * Feride konuşurken araya girmek için gereken düzey (dB): kullanıcının son sözünden biraz aşağısı. Feride'nin sesi mikrofona
 * kaçıyorsa ya da bu henüz bilinmiyorsa yüksek tutulur.
 */
function cutLevel() {
  const low = Math.max(L.floor + 14, -46);
  if (L.clip) return low;
  const { part, ms } = leakBefore();
  const safe = ms >= TAIL_MS && part < 0.1;
  return Math.min(Math.max(L.floor + 20, -36), safe ? Math.max(low, L.youDb - 12) : 0);
}

/**
 * Feride konuşurken sesi mikrofona kaçıyor mu (bkz. isTail)? `part`: ne kadar sürekli (0–1), `db`: düzeyi, `ms`: ne kadar
 * bakıldı. Yankı, o konuşmaya başladıktan en geç TAIL_MS sonra gelir: o zamana kadar sessizlik bir şey göstermez, sürerse yankı
 * yoktur.
 */
function measureLeak(on, db, ms) {
  if (L.lead < TAIL_MS) {
    L.lead = on ? TAIL_MS : L.lead + ms;
    if (!on) {
      if (L.lead >= TAIL_MS) L.leak = { part: 0, db: -100, ms: TAIL_MS };
      return;
    }
  }
  const { part, db: top, ms: seen } = L.leak;
  L.leak = { part: part + (ms / Math.min(800, seen + ms)) * ((on ? 1 : 0) - part), db: Math.max(db, top - ms / 100), ms: seen + ms };
}

/** Ses yükselmeye başlamadan önceki ölçü: araya giren kullanıcının sesi (ilk hecesinin kısık başı da) Feride'nin kaçan sesi sayılmasın. */
const leakBefore = () => L.pre[Math.max(0, L.pre.length - Math.ceil((L.riseMs + 200) / L.frameMs))]?.leak || L.leak;

/** Konuşma sürerken yapılan çeviri. `state`: metne göre cümlenin durumu (bkz. sentenceState); çeviri sürerken boştur. */
function early() {
  const spec = { p: null, state: '', shown: false };
  const asked = justAsked();
  spec.p = transcribe(ownPart(L.utt, L.silenceMs), 'early').catch(() => null).then((r) => {
    spec.state = r ? sentenceState(r.text, { asked }) : 'none';
    return r;
  });
  return spec;
}

/** Süren söz şimdi yazıya çevrilebilir mi? Motor meşgulse ya da çevrilmeyi bekleyen söz varsa hayır: o iş geciktirilmez. */
const canCheck = () => !L.running && !L.batch.length && !L.queue.some((u) => !weak(u)) && worthHearing(L.chance);

/** Kaydın sonundaki `silence` ms sessizliğin 150 ms'si kalır. */
const cutTail = (frames, silence) => frames.slice(0, -Math.max(1, Math.floor((silence - 150) / L.frameMs)));
/** Arkada başkası konuşuyorsa kullanıcı sustuktan sonraki ses çevrilmez: ötekinin sözü karışmasın. */
const ownPart = (frames, silence) => (overBg() ? cutTail(frames, silence) : frames.slice());

/** Sözün bitmiş sayılması için gereken sessizlik. Erken çeviri sürüyorsa sonucu beklenir: o metin nasılsa gerekecek. */
const endLimit = () => (L.spec && (!L.spec.state || L.spec.state === 'open') ? OPEN_MS : END_MS);

/** Feride az önce soru sordu mu? Kısa bir yanıt ("yarın için") o zaman tam cümledir. */
function justAsked() {
  const s = L.said[L.said.length - 1];
  return !!s && !s.clip && performance.now() - s.at < 20000 && /\?["'”’)\s]*$/.test(s.text);
}

const isStop = (text) => ['stop', 'hush'].includes(voiceCommand(text)?.kind);

/** Feride'nin az önce söylediği sözcükler. */
function saidWords() {
  const now = performance.now();
  return new Set(norm(L.said.filter((x) => now - x.at < 12000).map((x) => x.text).join(' ')).split(' '));
}

/**
 * Feride az önce bunu söyledi mi? Öyleyse duyulan, hoparlörden kaçan kendi sesi olabilir. Sözcüklerin en az yarısına bakılır:
 * "bir" gibi sözcükler her cümlede geçer.
 */
function saidIt(text) {
  const said = saidWords();
  const words = norm(text).split(' ');
  const stops = words.filter(isStop);
  const key = stops.length ? stops : words;
  return key.filter((x) => said.has(x)).length * 2 >= key.length;
}

const STOP_WORD = /^(dur|sus)$/;
/** "Dur", Feride'nin kaçan sesiyle karışınca böyle de yazılıyor ("Duş.", "Feride durak."). */
const STOP_BLUR = /^(sus|dur(ak?|art?)?|d[ou]s|dosu)$/;

/**
 * Kayıtta "dur" ya da "sus" gibi bir komut varsa metni, yoksa boş. Feride'nin kaçan sözcükleri ayıklanır ("Bir varmış bir yokmuş.
 * Sus."); yanında yanlış yazılmış bir iki sözcük kalabilir ("Dur art."). `like`: komut sayılacak sözcük.
 */
async function hearStop(frames, like = STOP_WORD) {
  const me = L;
  const { text } = await transcribe(frames, 'word').catch(() => ({ text: '' }));
  if (L !== me) return '';
  if (isStop(text)) return saidIt(text) ? '' : text;
  const said = saidWords();
  const words = norm(text).split(' ').filter((x) => x !== 'feride' && !said.has(x));
  const word = words.length <= 3 && words.find((x) => like.test(x));
  if (!word) return '';
  return word === 'sus' ? word : 'dur';
}

/**
 * Feride'nin sözünü kesen kısa ses komut olarak çıkmadıysa bir kez de yalnızca komut aranır: "dur" ve "sus" onun sesiyle
 * karışınca boş ya da "cevabınız" gibi anlamsız yazılabiliyor ("Feride, dur artık" → "Meri de dur artık").
 */
function stopWord(u, text) {
  const clear = voiceCommand(text) || (u.approval && approvalAnswer(text)); // "evet" beklemeden iletilir
  const max = norm(text).split(' ').some(isStop) ? REPLY_MAX_MS : WORD_MAX_MS;
  return u.overPlay && u.speechMs <= max && !clear ? hearStop(u.frames) : '';
}

/**
 * Feride konuşurken söylenen kısa söz: sözü kesilmeden yazıya çevrilir. "Dur" ya da "sus" ise hemen susar. Yanıta yeni
 * başlamışken söylendiyse kullanıcının sözünün devamıdır ("…nüfusu yetmiş" … "iki milyon"); o sırada sözünü bitirdiyse
 * karşılıktır (sorunun sonuna denk gelen "olur"). Ötekiler yok sayılır.
 */
function shortWord(f, db, thr, ms) {
  let w = L.word;
  if (!w) {
    if (db <= Math.max(thr, L.near + 6)) return;
    // Sözün başı ön kayıtta.
    const at = performance.now();
    w = L.word = {
      frames: (L.inSpeech ? L.utt : L.pre).slice(-Math.ceil(450 / ms)), at, ms: 0, loud: 0, voiced: 0, quiet: 0, peak: -100, chance: 0,
      leak: leakBefore(), near: L.near, reply: continuesLast({ startAt: at }),
    };
  } else {
    w.frames.push(f);
  }
  w.ms += ms;
  w.peak = Math.max(w.peak, db);
  w.chance = Math.max(w.chance, f.p);
  // Kalabalıkta, oyunda ses hiç kesilmez: söz, düzeyi tepesinin ya da ortamın hemen üstüne inince ya da ses insanınkine
  // benzemeyince biter.
  const low = w.reply ? w.peak - 14 : Math.max(w.peak - 10, L.near + 4);
  const loud = db > Math.max(thr, low) && f.p >= Math.max(NOISE, 0.3 * w.chance);
  if (loud) { w.loud += ms; w.quiet = w.reply ? 0 : Math.max(0, w.quiet - 3 * ms); if (L.soft) w.voiced += ms; } else w.quiet += ms;
  const long = w.ms > REPLY_MAX_MS;
  if (!long && w.quiet < WORD_END_MS) return;
  L.word = null;
  overheard(w);
  if (long) return;
  if (w.loud < WORD_MIN_MS || w.voiced < WORD_VOICED_MS || w.chance < NOISE) return;
  Object.assign(w, { gen: L.gen, startAt: w.at, endAt: performance.now() - w.quiet });
  // Aynı anda tek çeviri. O sırada söylenenlerin en yükseği bekletilir (kullanıcı mikrofona yankıdan ve oyun sesinden yakındır):
  // çeviri yavaşken "dur" bir yankı parçasının ardında kalıp atılıyordu.
  if (!L.wordBusy) checkWord(w);
  else if (!L.wordNext || w.peak > L.wordNext.peak) L.wordNext = w;
}

/**
 * Feride konuşurken duyulan, onun sözünü kesmeyen ses başka birinin konuşmasıysa bu akılda tutulur: kullanıcının ardından
 * söylediği ona yanıt olabilir (bkz. aimedAt). Feride'nin sesi mikrofona kaçıyorsa bakılmaz: o da "başkası" çıkardı.
 */
function overheard({ frames, voiced, chance, quiet, leak }) {
  const me = L;
  if (!guarding() || me.sniffing || voiced < 500 || chance < CLEAR || leak.ms < TAIL_MS || leak.part >= 0.1) return;
  const at = performance.now() - quiet;
  me.sniffing = true;
  S.rpc.call('voice.who', { audio: bytesToB64(encodeWav(frames, me.mic.rate)) }).catch(() => null).then((r) => {
    me.sniffing = false;
    if (L === me && r?.who === 'other') me.otherAt = Math.max(me.otherAt, at);
  });
}

/**
 * Kısa sözün kendisi: kaydın en yüksek yeri ile ona bitişik yüksek ses. İki yanında ses yavaşça kısılır ve sessizlik konur:
 * oradaki gürültü ve Feride'nin kaçan sesi söze karışıyordu ("dur" → "Bir durma."). Söz bir komuttan uzunsa boş döner.
 * `drops`: en yüksek yerinden bu kadar (dB) alçak olan da sözdendir; söz uzun çıkarsa bir sonraki denenir.
 */
function crest({ frames, near }, drops = [16, 12, 9]) {
  const ms = L.frameMs;
  const db = frames.map(levelDb);
  const top = db.reduce((best, x, i) => (x > db[best] ? i : best), 0);
  for (const drop of drops) {
    const low = Math.max(db[top] - drop, near + 4);
    let [from, to] = [top, top];
    for (let i = top; i >= 0 && (from - i) * ms < WORD_END_MS; i--) if (db[i] > low) from = i;
    for (let i = top; i < db.length && (i - to) * ms < WORD_END_MS; i++) if (db[i] > low) to = i;
    if ((to - from) * ms > WORD_MAX_MS) continue;
    const still = Array(Math.ceil(400 / ms)).fill(new Float32Array(frames[0].length));
    const lead = Math.min(from, Math.ceil(100 / ms));
    const tail = Math.min(frames.length - 1 - to, Math.ceil(150 / ms));
    return [...still, ...softEdges(frames.slice(from - lead, to + 1 + tail), lead, tail), ...still];
  }
  return null;
}

async function checkWord(w) {
  const me = L;
  const { sess } = me;
  me.wordBusy = true;
  const same = () => L === me && me.mode === 'active' && me.sess === sess;
  const here = () => same() && me.gen === w.gen && !talking();
  // Komut, o sırada söz sürse de geçerlidir: gürültüde "dur" ile arkasından gelen ses tek söz sayılabiliyor.
  const valid = () => same() && me.heardEnd <= w.endAt;
  const reply = () => here() && w.voiced >= 150 && !me.foreign && !me.approval && (continuesLast(w) || (!me.player.busy && !me.pendingTts));
  // Kullanıcının sözü sayılacak metin ipuçsuz çeviriden alınır: ipucu, gürültüden söz uydurtuyor (bkz. voice.rs).
  const own = async () => {
    const r = await transcribe(w.frames).catch(() => null);
    if (!r || L !== me || saidIt(r.text) || isTail(r.text, w)) return null;
    if (r.who === 'other' && guarding() && meaningful(r.text) && !isStop(r.text) && w.leak.part < 0.1) {
      me.otherAt = Math.max(me.otherAt, w.endAt);
      showSkip(r.text, 'other');
    }
    return here() && (isStop(r.text) || (r.who !== 'other' && meaningful(r.text) && reply())) ? r : null;
  };
  const early = reply();
  let r = early ? await own() : null;
  const core = !r && valid() && crest(w);
  if (core) r = { text: await hearStop(core, STOP_BLUR) };
  if (!r?.text && !early && reply()) r = await own(); // Feride sözünü bu sırada bitirdi
  const next = me.wordNext;
  me.wordBusy = false;
  me.wordNext = null;
  if (r?.text && (here() || (isStop(r.text) && valid()))) {
    cutOff(w.endAt);
    if (isStop(r.text)) me.cmd = { text: r.text, endAt: w.endAt };
    stopSpeaking(false);
    handleText(r.text, { startAt: w.startAt, endAt: w.endAt, who: r.who });
  } else if (next && same()) {
    checkWord(next);
  }
}

/** Süren ses söz değil: atılır. Sonu ön kayıtta kalır; tam o sırada başlayan sözün ilk hecesi kaybolmasın. */
function discardUtterance() {
  dropUtterance();
  nothingHeard();
}

function dropUtterance(keepMs = 450) {
  const pre = L.utt.slice(-Math.ceil(keepMs / L.frameMs));
  endSpeech();
  Object.assign(L, { pre, preMs: pre.length * L.frameMs });
}

/** Uygulanan kısa söz `endAt`te bitti: kayıttan çıkar ki sonraki sözün başında yinelenmesin. Ondan sonrası kalır. */
function cutOff(endAt) {
  const ms = performance.now() - endAt;
  if (L.inSpeech) {
    if (!L.foreign && L.startAt < endAt) dropUtterance(ms);
    return;
  }
  L.pre = L.pre.slice(-Math.ceil(ms / L.frameMs));
  L.preMs = L.pre.length * L.frameMs;
}

function stabilityCheck() {
  const me = L;
  const id = me.uttId;
  const n = me.utt.length;
  me.stab = true;
  me.stabAt = performance.now();
  transcribe(me.utt.slice(), 'check').catch(() => null).then((r) => {
    me.stab = false;
    if (L !== me || me.mode !== 'active' || !me.inSpeech || me.uttId !== id) return;
    if (!r) return; // denetim yapılamadı (ekran kartı meşgul): "söz yok" sayılmaz, konuşma atılmaz
    const key = meaningful(r.text, me.voicedMs) ? norm(r.text) : '';
    if (key && key === me.stabKey) {
      const state = sentenceState(r.text, { asked: justAsked() });
      if (state === 'open' && ++me.stabN < 2) return; // yarım cümle: kullanıcı düşünüyor olabilir, bir denetim daha
      // Son metin kullanılır, yeniden çevrilmez. Metin ilk denetimden beri değişmedi: ondan sonraki ses (müzik ya da kullanıcının
      // tam o sırada başladığı sözcük) metinde yoktur, sonraki sözün başı olur. İlk denetimde yarım olan sözcük metindedir.
      const cut = me.stabLen + Math.ceil(300 / me.frameMs);
      me.spec = { p: Promise.resolve(r), state };
      if (voicedIn(me.utt.slice(cut), SOFT, NOISE) < MIN_HUMAN_MS) { endUtterance(); return; }
      splitAt(cut);
      settle();
      return;
    }
    if (!key && !talking()) weakMiss();
    if (!key && me.stabKey === '') { discardUtterance(); return; }
    me.stabKey = key;
    me.stabN = 0;
    me.stabLen = n;
  });
}

/** Süren kaydı `cut` çerçevesinden böler: öncesi bitmiş söz olarak işlenir, sonrası yeni söz olarak sürer. */
function splitAt(cut) {
  const me = L;
  const rest = me.utt.splice(Math.max(1, Math.min(cut, me.utt.length)));
  const restMs = rest.length * me.frameMs;
  Object.assign(me, {
    uttMs: me.uttMs - restMs, silenceMs: 0, voicedMs: voicedIn(me.utt, VOICED), softMs: voicedIn(me.utt, SOFT), chance: chanceOf(me.utt),
    lastVoicedMs: (me.utt.findLastIndex((f) => f.v > VOICED) + 1) * me.frameMs,
  });
  endUtterance(restMs);
  Object.assign(me, { pre: rest, preMs: restMs, loudMs: voicedIn(rest, SOFT), riseMs: restMs });
  beginSpeech();
}

/** Bir ses başladı. Konuşma olduğu anlaşılana dek (çoğunlukla başında bellidir) Feride'yi etkilemez. */
function startUtterance() {
  beginSpeech();
  if (talking()) speechFound();
}

/**
 * Duyulan ses konuşma: öncesindeki gürültü ayrılır. Kullanıcının sözü olduğu anlaşılana dek Feride'nin susmayıp sesini kıstığı
 * durumlar için bkz. wary.
 */
function speechFound() {
  const at = leadEnd();
  if (at > 0) splitAt(at);
  if (wary() && (L.player.busy || L.pendingTts)) { L.ducked = true; L.player.duck(true); } else hold();
  settle();
}

/** Süren kayıtta konuşmanın 450 ms öncesi: ondan önceki en az 700 ms'de konuşma yoktur. Bulunamazsa 0. */
function leadEnd() {
  const gap = Math.ceil(700 / L.frameMs);
  for (let i = L.utt.length - 1, low = 0; i >= 0; i--) {
    low = L.utt[i].p < NOISE ? low + 1 : 0;
    if (low === gap) return i + gap - Math.ceil(450 / L.frameMs);
  }
  return 0;
}

/**
 * Feride'nin sözü kesilir ama görev durmaz: söylenen yazıya çevrilince ya ek talimat olur ya da "dur" ise durdurur. Duyulan
 * söz değilse (gürültü, yankı) Feride kaldığı cümleden sürdürür.
 */
function hold() {
  release();
  if (L.player.busy || L.pendingTts) {
    const rest = L.saying.map((x) => x.text);
    const tail = L.text;
    stopSpeaking(false);
    L.resume = rest;
    L.text = tail;
  }
  if (Chat.isRunning() && !L.hush) L.hush = 'speech';
}

/** Kısılan ses eski düzeyine döner. */
function release() {
  if (!L.ducked) return;
  L.ducked = false;
  L.player.duck(false);
}

/** Söz bitti: yazıya çevrilmek üzere sıraya girer. Mikrofon bu sırada dinlemeyi sürdürür. */
function endUtterance(back = 0) {
  const me = L;
  if (me.probe.mine && me.probe.turn && !back) {
    // Sözün sonunu başkası söylemiş görünüyor: iki parça ayrı ayrı çevrilir ve denetlenir.
    me.spec = null;
    splitAt(me.probe.turn);
  }
  const u = endSpeech(back);
  if (u.speechMs < MIN_SPEECH_MS || u.softMs < MIN_HUMAN_MS || u.chance < NOISE) { if (!back) nothingHeard(); return; }
  if (u.spec?.state === 'none') u.spec = null; // erken çeviri yapılamadı
  me.queue = me.queue.filter((x) => !weak(x) || u.endAt - x.endAt < BATCH_MS); // motor çok yavaşsa eski gürültüler birikmesin
  me.queue.push(u);
  if (u.spoken && !notMine(u)) me.sttAt = performance.now();
  settle();
  runQueue();
  if (separating() && me.queue.includes(u)) askWho(u);
}

// ------------------------------------------------ yazıya çevirme sırası
// Aynı anda tek çeviri yapılır. O sırada biten sözler bekler ve sıra gelince tek kayıtta gider: Whisper her kaydı 30 saniyelik
// pencereyle işlediğinden üç kısa kaydın birleşiği bir kayıt kadar sürer. Eskiden her ses ayrı işti; oyun açıkken biriken
// gürültüler gerçek sözü bir dakikadan uzun bekletiyordu.

const weak = (u) => u.chance < CLEAR;
/** Başkasının sözü mü? Denetimi bitmediyse söz sürerken anlaşılan geçerlidir (bkz. probe). */
const notMine = (u) => (u.who ? u.who === 'other' : u.foreign);
/** Kullanıcının çevrilen ya da sırada bekleyen sözü var mı? Başkasınınki ve belirsiz sesler yanıtı bekletmez. */
const pending = () => [...L.batch, ...L.queue].some((u) => u.spoken && !notMine(u));

/** Bekleyen sözü kim söyledi? Başkasınınki, kullanıcının sözüyle aynı kayda girmesin ve onun önüne geçmesin. */
function askWho(u) {
  const me = L;
  S.rpc.call('voice.who', { audio: bytesToB64(encodeWav(u.frames, me.mic.rate)) }).then((r) => {
    u.who = r?.who || '';
    if (L === me && me.mode === 'active' && notMine(u)) nothingHeard();
  }).catch(() => {});
}

/**
 * Sıradaki iş: izin yanıtı, kullanıcının sözü, başkasınınki, belirsiz ses. Aynı türden bekleyenler birlikte gider; izin yanıtı,
 * Feride konuşurken başlayan (yankı olabilir), erken çevrilen ve sahibi henüz bilinmeyen söz tek başına.
 */
function nextBatch() {
  const rank = (u) => (weak(u) ? 3 : notMine(u) ? 2 : u.approval ? 0 : 1);
  const alone = (u) => u.solo || u.spec || (u.approval && !weak(u)) || u.overPlay || u.inside || (separating() && !u.who);
  const top = Math.min(...L.queue.map(rank));
  const [first, ...rest] = L.queue.filter((u) => rank(u) === top);
  if (top === 1 && !first.spec && talking() && L.uttMs < TOGETHER_MS) return [];
  if (top === 3 && (performance.now() < L.weakAt || L.player.busy || talking())) return [];
  const batch = [first];
  let n = first.clip.length;
  for (const u of alone(first) ? [] : rest) {
    n += u.clip.length;
    if (alone(u) || n * L.frameMs + batch.length * GAP_MS > BATCH_MS) break;
    if (notMine(u) === notMine(first) && u.approval === first.approval) batch.push(u);
  }
  return batch;
}

/** Birlikte çevrilen sözler tek söz sayılır; hepsi kesin kullanıcınınsa onundur. */
function merged(batch) {
  if (batch.length === 1) return batch[0];
  const sum = (k) => batch.reduce((s, u) => s + u[k], 0);
  const who = notMine(batch[0]) ? 'other' : batch.every((u) => u.who === 'me') ? 'me' : 'unsure';
  return {
    ...batch[0], endAt: batch.at(-1).endAt, frames: batch.flatMap((u) => u.frames), clips: batch.map((u) => u.clip), who: batch[0].who && who,
    speechMs: sum('speechMs'), voicedMs: sum('voicedMs'), chance: Math.max(...batch.map((u) => u.chance)), ducked: batch.some((u) => u.ducked), foreign: batch.some((u) => u.foreign),
  };
}

/** Motor boşsa sıradaki işi başlatır; her ses çerçevesinde denenir. */
function runQueue() {
  const me = L;
  if (me.batch.length || !me.queue.length) return;
  const batch = nextBatch();
  if (!batch.length || (me.running && !batch[0].spec)) return;
  me.queue = me.queue.filter((u) => !batch.includes(u));
  me.batch = batch;
  const { sess } = me;
  const u = merged(batch);
  (u.spec ? u.spec.p : Promise.resolve(null))
    // Birlikte çevrilenlerin biri netse kayıt söz sayılır: yanındaki uğultu, kullanıcının sözünü eletmesin.
    .then((r) => r || (u.clips ? transcribe(joinClips(u.clips, me.mic.rate, GAP_MS), 'speech', !u.who, Math.max(...u.clips.map(clarity)))
      : transcribe(u.frames, 'speech', !u.who)))
    .then((r) => sureYes(u, r))
    .then(async (r) => ({ ...r, text: (await stopWord(u, r.text || '')) || (r.text || '').trim() }))
    .catch((error) => ({ error }))
    .then((r) => {
      me.batch = [];
      if (L !== me || me.mode !== 'active' || me.sess !== sess) return;
      // Birlikte çevrilenler ortam sesi çıktıysa içlerindeki net sözler tek tek çevrilir: kullanıcınınki, oyundaki yabancı bir
      // konuşmanın yanında elenmesin.
      const clear = r.ambient && u.clips ? batch.filter((x) => clarity(x.clip) >= MURKY) : [];
      if (!clear.length) { heard(u, r); return; }
      for (const x of clear) x.solo = true;
      me.queue.unshift(...clear, ...batch.filter((x) => !x.solo));
      runQueue();
    })
    .catch((e) => console.error(e));
}

/**
 * Dili kuşkulu "evet" (bkz. DOUBT), arkasındaki gürültüden ayrılıp bir kez daha dinlenir: kalabalıkta söylenen tek sözcüğün
 * Türkçe olduğu çoğu kez anlaşılamıyordu.
 */
async function sureYes(u, r) {
  const doubtful = r.turkish >= DOUBT[0] && r.turkish < DOUBT[1] && approvalAnswer(r.text) === 'allow';
  const word = doubtful && u.approval && !u.who && !r.who && crest({ frames: u.frames, near: L.near }, [24, 16, 12]);
  const again = word && (await transcribe(word, 'speech', false).catch(() => null));
  return again?.turkish >= DOUBT[1] && approvalAnswer(again.text) === 'allow' ? { ...r, turkish: again.turkish } : r;
}

/** Yazıya çevrilen söz. */
function heard(u, r) {
  const me = L;
  const who = u.who || r.who;
  const words = r.text || r.ambient || '';
  // Kullanıcının tanınan sesi Feride'nin yankısı olamaz: konuşan tanınana kadar Feride kısık sesle sürdürdüğünden sözler üst
  // üste gelir.
  const echo = !r.error && who !== 'me' && ((u.overPlay && isEcho(words, u.tail)) || (u.tail && isTail(words, u)));
  const asked = !!u.approval && me.approval?.id === u.approval;
  // "Dur" uygulandı, bu da onun devamı ("… bir dakika", "… artık"): mesaj değildir.
  if (me.cmd && u.startAt - me.cmd.endAt < 1000 && isStop(`${me.cmd.text} ${words}`)) { nothingHeard(); return; }
  if (!echo && r.turkish >= DOUBT[0] && r.turkish < DOUBT[1]) me.doubtAt = performance.now();
  // Tanınan kullanıcının cümlesi ortam sesi değildir. Bir iki sözcük ise öksürüğünden de uydurulabilir; izinde de emin olunur.
  const mine = who === 'me' && !asked && words.split(' ').length > 2;
  // "Dur", "sus" ve "Hey Feride" gürültüden uydurulmuyor: uğultunun içinde söylenince de geçerlidir.
  const ambient = !!r.ambient && !echo && !mine && !isStop(words) && findWake(words) === null;
  if (ambient || r.error || echo || !meaningful(words, u.voicedMs)) {
    if (weak(u)) weakMiss();
    if (ambient) showSkip(words, 'ambient', !asked);
    if (echo) {
      me.leak = { ...me.leak, part: 1 };
      if (u.overPlay && !u.ducked) me.cuts = 2;
    } else if (!u.foreign && who !== 'other') missedSpeech(r.error, u, ambient);
    nothingHeard();
    const answer = asked && ambient && approvalAnswer(words);
    if (answer) askAgain(answer === 'allow' ? UNSURE_TEXT : UNCLEAR_TEXT);
    return;
  }
  u.text = words;
  u.who = judge(who, u);
  if (u.who === 'other' && !isStop(words)) { skipOther(words, u); return; }
  if (weak(u)) {
    me.weakN = 0;
    if (u.who !== 'me') u.who = 'unsure';
    // Ondan sonra söylenen söz çoktan işlendi: araya ya da sona eklenirse o sözü bozar.
    if (u.startAt < me.heardEnd && !isStop(words)) { showSkip(words, 'late'); nothingHeard(); return; }
  }
  me.heardEnd = Math.max(me.heardEnd, u.endAt);
  me.youDb = loudness(u.frames, 0.75);
  // Feride'nin sesi mikrofona kaçıyorsa ya da kaçıp kaçmadığı bilinmiyorsa üstüne gelen kısa söz kendi yankısı olabilir.
  const overlap = u.overPlay && words.split(' ').length < 3 && (u.leak.ms < TAIL_MS || u.leak.part > 0.4);
  if (u.overPlay && !overlap) me.leak = u.leak;
  if (me.ducked || u.foreign) hold();
  me.strikes = 0;
  me.missedSaid = false;
  me.note = null;
  if (asked) voiceApproval(words, u.who, r.turkish, overlap);
  else handleText(words, u);
}

/** Söz çıkmadı: bekletilen metin varsa gönderilir, Feride'nin yarım kalan sözü sürer, ekran önceki duruma döner. */
function nothingHeard() {
  if (!talking() && !pending()) {
    release();
    if (heldReady()) { sendHeld(); return; }
    if (!L.held) resumeSpeaking();
  }
  settle();
}

/** Duyulan ses söz değilmiş: kesilen ve bu arada gelen yanıt kaldığı cümleden seslendirilir. */
function resumeSpeaking() {
  const rest = L.resume;
  L.resume = [];
  if (L.hush === 'speech') L.hush = false;
  if (L.hush) return; // "sus" dendi ya da yeni talimat verildi: eski yanıt okunmaz
  if (rest.length && L.approval && L.asks && ++L.asks > MAX_ASKS) return; // yarıda kesilen yineleme de sayılır (bkz. askAgain)
  if (rest.length) L.cuts++;
  for (const t of rest) say(t, true);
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
  return norm(text).split(' ').length >= 3 || L.resume.length > 0 || (L.ducked && L.saying.length > 0);
}

/**
 * Feride susar susmaz biten söz onun son cümlesinden mi (gecikmeli hoparlör)? O konuşurken sesi mikrofona da geliyorsa
 * (`leak`) ve söz ondan yüksek değilse metne bakılmaz: başı kesik sözcük yanlış yazılabilir ("kapattım" → "Evet."). Soru
 * sorduysa yalnızca cümlenin sonu yankı sayılır: yanıtta sorunun sözcükleri geçebilir ("Yarın olur mu?" … "olur").
 */
function isTail(text, { leak, frames }) {
  const last = L.said.at(-1);
  if (!last || voiceCommand(text)) return false;
  if (leak.part > 0.4 && loudness(frames, 0.9) < leak.db + 6) return true;
  return last.end && /\?["'”’)\s]*$/.test(last.text) ? tailOf(text, last.text) : echoOf(text, last.text);
}

// ------------------------------------------------ kim konuşuyor?
// Kullanıcı sesini tanıttıysa (Ayarlar > Ses) yalnızca o dinlenir. Karar her sözde yazıya çevirmenin yanında verilir; emin
// olunmayan söz kullanıcının sayılır, başkasınınki ekranda kalır ve tek dokunuşla gönderilir. Söz sürerken de ara ara bakılır:
// başkasının konuşması Feride'nin sözünü kesmesin, yanıtını bekletmesin, kullanıcının sözüne karışmasın.

/** Yalnızca kullanıcı mı dinleniyor? */
const separating = () => !!(S.settings?.voice?.only_me && speaker?.enrolled);
const guarding = () => separating() && !L.paused;
/** Araya giren ses hemen kesmesin mi: yalnızca kullanıcı dinleniyor ya da gürültü bu yanıtı iki kez boş yere kesti. */
const wary = () => guarding() || L.cuts >= 2;
/** Kullanıcı ya da henüz kim olduğu anlaşılmayan biri mi konuşuyor? Belirsiz ses konuşma sayılmaz. */
const talking = () => L.inSpeech && !L.foreign && L.chance >= CLEAR;
/** Kullanıcı, arkadaki konuşmadan belirgin biçimde yüksek sesle mi konuşuyor? */
const overBg = (gap = BG_DB) => !!L.bg && !L.foreign && L.mode === 'active' && L.mineDb - L.bg.db >= gap && performance.now() - L.bg.at < BG_MS
  && (L.probe.mine || L.peakDb >= L.mineDb - 3);
/** Ses bir süredir arkadaki konuşmanın düzeyinde mi? Kullanıcı susmuş da olabilir, sesini alçaltmış da. */
const faded = () => overBg(4) && L.lowMs >= END_MS && L.silenceMs < 200 && L.uttMs - L.lowMs - L.preMs >= MIN_SPEECH_MS;

/** Kaydın ses düzeyi (dB): sessiz çerçeveler dışında `q` oranındaki sıra değeri. */
function loudness(frames, q) {
  const db = frames.map(levelDb).filter((x) => x > L.floor + 6).sort((a, b) => a - b);
  return db.length ? db[Math.min(db.length - 1, Math.floor(db.length * q))] : -100;
}

/** Süren sözün son parçası kimin (bkz. voice.who)? `tail`: yalnızca sesin alçaldığı bu kadar ms'ye bakılır (bkz. faded). */
function probe(tail = 0) {
  const me = L;
  const p = me.probe;
  const end = me.utt.length;
  const frames = me.utt.slice(-Math.ceil((tail || PROBE_WIN_MS) / me.frameMs));
  p.busy = true;
  if (tail) p.tailAt = me.uttMs;
  else p.at = me.uttMs;
  S.rpc.call('voice.who', { audio: bytesToB64(encodeWav(frames, me.mic.rate)) }).catch(() => null).then((r) => {
    p.busy = false;
    if (L !== me || !me.inSpeech || me.probe !== p || !guarding()) return;
    if (tail && r?.who !== 'other') return;
    p.n++;
    if (r?.who === 'other') {
      me.bg = { db: loudness(frames, 0.9), at: performance.now() };
      // Kullanıcının başladığı söz ancak iki denetim üst üste başkasını gösterirse bölünür: onunki orada bitmiştir. Ses de o
      // sırada alçaldıysa biri yeter.
      if (p.mine || me.wakeInside || tail) {
        if (tail) p.turn = end - frames.length;
        else p.turn ||= turnPoint(end);
        if (++p.others < 2 && !tail) return;
        me.spec = null;
        splitAt(p.turn);
      }
      me.foreign = true;
      if (!pending()) { release(); if (!me.held) resumeSpeaking(); }
    } else if (r?.who === 'me') {
      me.mineDb = loudness(frames, 0.75);
      if (me.foreign) splitAt(turnPoint(end));
      Object.assign(me.probe, { mine: true, others: 0, turn: 0 });
      hold();
    } else if (me.ducked && p.n >= 2) hold(); // anlaşılamadı: kullanıcı sayılır
    settle();
  });
}

/** Konuşanın değiştiği yer: denetlenen pencerenin (`end`: sonu) ortasına yakın en sessiz an. */
function turnPoint(end) {
  const n = (ms) => Math.round(ms / L.frameMs);
  let best = 0;
  let at = Math.max(1, end - n(1500));
  for (let i = Math.max(1, end - n(1900)); i < end - n(1000); i++) {
    let s = 0;
    for (let j = i - 2; j <= i + 2; j++) s += levelDb(L.utt[Math.max(0, j)]);
    if (s < best) { best = s; at = i; }
  }
  return at;
}

/** Başkası konuşurken: kullanıcı daha yakından söze girerse yeni söz başlar; "dur" ve "sus" herkesten geçerlidir. */
function foreignFrame(f, db, ms, playing) {
  const near = db > L.bg.db + 6;
  if (!(playing && !L.bargeIn) && risen(near && L.voiced, ms, 250)) {
    splitAt(L.utt.length - Math.ceil((L.riseMs + 150) / ms));
    if (L.player.busy || L.pendingTts) { L.ducked = true; L.player.duck(true); } else hold();
    settle();
    return;
  }
  shortWord(f, db, L.bg.db + 6, ms);
  if (L.silenceMs >= END_MS || L.uttMs >= 30000) endUtterance();
}

/** Yazıya çevrilen sözün sahibi: me | unsure | other; kullanıcı sesini tanıtmadıysa boş. */
function judge(who, u = {}) {
  if (!who) return '';
  if (who === 'other') {
    if (u.frames) L.bg = { db: loudness(u.frames, 0.9), at: performance.now() };
    // Duraklatılmışken herkes dinlenir. "Hey Feride" uzun bir sesin ortasında duyulduysa kayıtta başkaları da vardır.
    return guarding() && !(u.inside && matchWake(u.text) === null) ? who : 'unsure';
  }
  if (who === 'me') {
    if (ownerMic !== L.mic.label) store('live.ownerMic', ownerMic = L.mic.label);
    if (u.frames) L.mineDb = loudness(u.frames, 0.75);
    if (L.paused === 'auto') { L.paused = false; showGuard(); note('Sesini tanıdım; yine yalnızca seni dinliyorum.'); }
  }
  return who;
}

/** Başkasının sözü: mesaj olmaz, ekranda kalır. Yanılma payı için bkz. STRIKES. */
function skipOther(text, u) {
  L.otherAt = Math.max(L.otherAt, u.endAt);
  const asked = !!u.approval && L.approval?.id === u.approval;
  // Kısa sözde ses güç ayırt edilir: tek başına "hayır" kullanıcının olabilir. Sayılmaz ama sessiz de kalınmaz.
  const answer = asked && approvalAnswer(text);
  if (answer === 'allow' || (answer && text.trim().split(/\s+/).length < 3)) {
    nothingHeard();
    askAgain(answer === 'allow' ? UNSURE_TEXT : UNCLEAR_TEXT);
    return;
  }
  // Kullanıcının sesi bu mikrofonda tanınmışken yok sayılan söz büyük olasılıkla gerçekten başkasınındır. Aynı sözü yineleyen
  // ya da Feride'ye seslenen kişi ise sesi yanlış tanınan kullanıcı olabilir.
  const again = L.skips.some((x) => performance.now() - x.at < 30000 && echoOf(text, x.text));
  if (L.mic.label !== ownerMic || again || /\b(feride|duyuyor musun|duymuyor musun)\b/.test(norm(text))) L.strikes++;
  showSkip(text, 'other', !asked);
  nothingHeard();
  if (L.strikes < STRIKES) return;
  L.strikes = 0;
  L.paused = 'auto';
  showGuard();
  say('Son sözleri başkasının sandım. Yanılmış olabilirim; şimdilik herkesi dinliyorum. Sen söylediysen yineler misin?');
}

const SKIP_LABEL = { other: 'Başka biri konuştu, yok saydım:', aside: 'Bana söylemediğini düşündüm:', late: 'Bunu tam duyamadım, iletmedim:', ambient: 'Ortamdan gelen bir ses sandım, iletmedim:' };

/** Yanıtlanmayan söz ekranda kalır; "Gönder" onu kullanıcının sözü olarak iletir. Ortam seslerinden yalnızca sonuncusu durur. */
function showSkip(text, why, send = true) {
  if (why === 'ambient') L.skips.filter((x) => x.why === why).forEach(dropSkip);
  const row = h('div', { class: 'live-skip small' },
    h('span', { class: 'grow', title: text }, h('span', { class: 'muted' }, SKIP_LABEL[why]), ` ${text}`),
    send ? h('button', { class: 'btn sm', onclick: () => {
      if (!L || L.mode !== 'active') return;
      dropSkip(item);
      L.strikes = 0;
      hold();
      handleText(text, { sure: true });
    } }, 'Gönder') : null);
  const item = { text, row, send, why, at: performance.now() };
  L.skips.unshift(item);
  L.skipBox?.prepend(row);
  if (L.skips.length > 20) dropSkip(L.skips[20]);
}

function dropSkip(item) {
  item.row.remove();
  L.skips = L.skips.filter((x) => x !== item);
}

/** Üstteki düğme: kim dinleniyor? Ses tanıtılmadıysa tanıtmayı önerir. */
function showGuard() {
  if (!L.guard) return;
  const on = guarding();
  L.guard.classList.toggle('hidden', !speaker);
  L.guard.classList.toggle('off', !on);
  L.guard.textContent = on ? 'Yalnızca seni dinliyor' : speaker?.enrolled ? 'Herkesi dinliyor' : 'Sesini tanıt';
  L.guard.title = on ? 'Bu sohbette herkesi dinlesin (izinleri yine yalnızca sen verebilirsin)'
    : speaker?.enrolled ? 'Yalnızca seni dinlesin' : 'Feride sesini tanısın; televizyon ya da başkaları konuşunca karışmasın';
  if (L.state === 'listening') setState('listening');
}

function guardClick() {
  if (!L) return;
  if (!speaker?.enrolled) introduceAndReturn();
  else if (guarding()) togglePaused();
  else listenOnlyMe(false);
}

function togglePaused() {
  if (!L) return;
  L.paused = L.paused ? false : 'user';
  L.strikes = 0;
  showGuard();
}

// ------------------------------------------------ kime söylendi?
// Yalnızca kullanıcı dinlenirken onun odadaki başka biriyle konuştuğu da anlaşılmaya çalışılır. Açık durumda Feride susar;
// belirsizse söz işaretlenerek modele gider ve model kendisine söylenmediyse "[bana değil]" yazar (bkz. prompt.rs). İzin
// sorularında kullanılmaz.

function aimedAt(text, who) {
  if (!guarding() || S.settings.voice.addressee === false) return 'her';
  const now = performance.now();
  return addressee(text, {
    asked: justAsked(), unsure: who !== 'me', herAgo: now - L.herAt, asideAgo: now - L.asideAt, otherAgo: L.inSpeech && L.foreign ? 0 : now - L.otherAt,
  });
}

/** Söz Feride'ye söylenmemiş: mesaj olmaz, ekranda kalır; yarım kalan yanıtı varsa sürer. */
function turnedAside(text) {
  L.asideAt = performance.now();
  showSkip(text, 'aside');
  nothingHeard();
}

/** Model de sözün kendisine söylenmediğini anladı: mesaj sohbetten çıkar. */
async function turnAway() {
  const me = L;
  const { sent } = me;
  Object.assign(me, { sniff: null, sent: null, ignoreRun: Chat.isRunning(), agentDone: true, work: null, waitAt: 0, hush: false });
  if (sent.rest) { me.resume = sent.rest.resume; me.text = sent.rest.text; }
  turnedAside(sent.text);
  for (let i = 0; i < 20 && !sent.turn; i++) await new Promise((r) => setTimeout(r, 50)); // numara henüz gelmediyse
  if (sent.turn && sent.session === Chat.currentId()) await Chat.withdrawLast(sent.turn);
}

/** "Sana söyledim" deyince gönderilecek, az önce yok sayılan söz. */
const lastSkip = () => L.skips.find((x) => x.send && performance.now() - x.at < 60000);

/** Dinleme satırında kısa süreli not. */
function note(text, ms = 8000) {
  L.note = { text, until: performance.now() + ms };
  if (L.state === 'listening') setSub(text);
}

/**
 * İnsan sesi duyuldu ama yazıya dökülemedi: kullanıcı duyulmadığını sanmasın. Ekranda hemen yazar. Sesli olarak yalnızca
 * konuşması beklenirken (sohbet açıldıktan ya da Feride sustuktan sonraki 20 sn), ikinci kez olunca ve ardından sessizlik
 * gelirse bir kez söyler: konuşan kişi yanıt bekler; oyun, televizyon ve kalabalık sesi ise sürer. Yoksa Feride gürültüyle
 * konuşup duruyordu. Öksürük gibi kısa seslerde ve üst üste gelen belirsiz seslerde hiç uyarı yok. `ambient`: söz çıktı ama
 * ortamdan geldiği sanıldı (ekranda zaten yazar, bkz. showSkip).
 */
function missedSpeech(error, u, ambient) {
  if (error) toast(`Konuşma tanıma: ${error.message}`, 'err', 8000);
  if (u.approval && u.approval === L.approval?.id) { if (error || !weak(u)) missedAnswer(); return; }
  if (!error && ((weak(u) && L.weakN > 1) || (!ambient && (u.speechMs < 700 || voicedIn(u.frames, VOICED, weak(u) ? 0 : CLEAR) < 300)))) return;
  const me = L;
  const now = performance.now();
  me.missed = me.missed.filter((t) => now - t < MISSED_MS);
  me.missed.push(now);
  if (!ambient) {
    note(error ? 'Şu an söylediğini yazıya çeviremedim. Bir daha söyler misin?'
      : 'Bir ses duydum ama söz çıkaramadım. Konuştuysan biraz daha yakından söyler misin?');
  }
  if (me.missedSaid || me.missed.length !== 2 || now - me.lastActivity > EXPECT_MS || talking()) return;
  const { sess, uttId } = me;
  setTimeout(() => {
    if (L !== me || me.mode !== 'active' || me.sess !== sess || me.uttId !== uttId || me.missed.length !== 2) return;
    if (!me.agentDone || pending() || me.resume.length || me.approval || me.player.busy || me.pendingTts) return;
    me.missedSaid = true;
    say(error ? 'Şu an söylediğini yazıya çeviremedim. Bir daha söyler misin?'
      : 'Seni duydum ama anlayamadım. Biraz daha yakından söyler misin?');
  }, QUIET_MS);
}

/**
 * Yazıya dökülen söz: seslenme atılır, sesli komutsa hemen uygulanır, değilse ajana gider. `u`: sözün başladığı ve bittiği
 * an (`startAt`, `endAt`), seslenmenin sözün ortasında olabileceği (`inside`), kimin söylediği (`who`, bkz. judge), Feride'ye
 * söylendiğinin kesin olduğu (`sure`).
 */
function handleText(raw, u = {}) {
  if (!L) return;
  // "Hey Feride, …" diye başlayan cümlede seslenme atılır (müzik/TV sürerken uyandıysa seslenmeden öncesi de).
  const w = u.inside ? findWake(raw) : matchWake(raw);
  let text = w === null ? raw : w;
  let cmd = text ? voiceCommand(text) : null;
  if (cmd?.kind === 'meant' && !lastSkip()) cmd = null;
  const to = u.sure || w !== null || cmd ? 'her' : aimedAt(text, u.who);
  if (to === 'aside') { turnedAside(text); return; }
  L.lastActivity = performance.now();
  const rest = to === 'maybe' ? { resume: L.resume, text: L.text } : null;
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
    runCommand(cmd, u.who).catch((e) => console.error(e)).finally(() => {
      if (!L || L.mode !== 'active' || talking() || pending()) return;
      if (heldReady()) sendHeld(); else if (!L.held) resumeSpeaking();
    });
    return;
  }
  const now = performance.now();
  const prev = L.held;
  if (prev) text = text ? joinParts(prev.text, text) : prev.text;
  const state = sentenceState(text, { asked: justAsked() });
  const endAt = u.endAt ?? now;
  L.held = {
    text, state, at: prev?.at ?? now, startAt: prev?.startAt ?? u.startAt ?? now, endAt, until: state === 'open' ? endAt + OPEN_MS : 0,
    aside: to === 'maybe' && (!prev || prev.aside), rest: prev?.rest || rest,
  };
  L.you.textContent = text;
  if (heldReady()) sendHeld(); else settle();
}

/**
 * Bekletilen metin gönderilebilir mi? Yarım cümlenin devamı biraz beklenir. Kullanıcı sözünü sürdürüyorsa ya da ardından
 * söylediği henüz çevriliyorsa da beklenir: parçalar birleşsin.
 */
function heldReady() {
  const m = L.held;
  if (!m) return false;
  const now = performance.now();
  const cap = m.state === 'open' ? HOLD_OPEN_MS : HOLD_MS;
  if (pending()) return now - Math.max(m.at, L.sttAt) > cap || now - m.at > HOLD_MAX_MS;
  return now >= (talking() ? m.at + cap : m.until);
}

/** Bekletilen metni gönderir. */
function sendHeld() {
  const m = L.held;
  L.held = null;
  if (!talking() && !L.approval) setState('thinking');
  queueSend(m);
}

/** Gönderimler sırayla yapılır: aynı sohbette iki istek çakışmasın. */
function queueSend(m) {
  const me = L;
  const sess = me.sess;
  me.sends = me.sends.then(() => (L === me && me.mode === 'active' && me.sess === sess ? deliver(m) : null)).catch((e) => console.error(e));
}

/**
 * Bu söz, yanıtı henüz duyulmamış son mesajın devamı mı? Feride "bitti" sanıp yanıta hazırlanırken kullanıcı sözünü
 * sürdürmüştür. Araç çalışmaya başladıysa değildir: yaptığı geri alınamaz, söz ek talimat olur.
 */
function continuesLast({ startAt }) {
  const s = L.sent;
  if (!s?.turn || s.tool || s.session !== Chat.currentId() || !startAt) return false;
  return startAt - s.endAt < JOIN_GAP_MS && (!s.heardAt || startAt - s.heardAt < HEARD_MS);
}

async function deliver(m) {
  const { text } = m;
  L.cuts = 0;
  if (continuesLast(m)) {
    // İki parça tek mesaj olur; ilk parçaya hazırlanan yanıt hiç verilmemiş sayılır.
    const { sent } = L;
    const all = { ...m, text: joinParts(sent.text, text), startAt: sent.startAt, aside: sent.aside && m.aside, rest: sent.rest };
    L.you.textContent = all.text;
    if (await sendText(all, sent.turn)) return;
    if (!L || L.mode !== 'active') return;
  }
  if (Chat.isRunning() && !L.ignoreRun) {
    // Görev sürüyor: durdurmadan ek talimat olarak ver (Skydive gibi çalışırken yönlendirme).
    if (await Chat.steerText(text, { aside: !!m.aside })) {
      if (!L || L.mode !== 'active') return;
      L.hush = 'steer'; // ajan talimatı alana kadar eski yanıtın kalanı seslendirilmez
      L.her.textContent = '';
      L.workSub = 'Söylediğin ajana iletildi; bir sonraki adımda dikkate alacak.';
      if (L.work) L.work.told = 0;
      if (!talking() && !m.aside) playClip('ok');
      settle();
      if (L.state === 'thinking') setSub(L.workSub);
      return;
    }
    if (!L || L.mode !== 'active') return;
  }
  await sendText(m);
}

/** `amend`: yerine geçilecek son mesajın tur numarası (bkz. continuesLast). Dönüş: gönderildi mi. */
async function sendText({ text, state, startAt = 0, endAt = performance.now(), aside = false, rest = null }, amend = 0) {
  L.her.textContent = '';
  L.gen++;
  L.text = '';
  L.inCode = false;
  L.codeSaid = false;
  L.agentDone = false;
  L.resume = [];
  L.hush = talking() || pending() ? 'speech' : false; // kullanıcı hâlâ konuşuyorsa yanıt üstüne okunmaz
  // Sesli turda model kısa düşünür; kullanıcı "derin düşün" / "maksimum doğruluk" dediyse uzun düşünür (bkz. agent::thinking).
  L.workSub = /derin(lemesine)? düşün|iyice düşün|dikkatlice düşün|maksimum doğruluk|en derin/i.test(text || '')
    ? 'Derin düşünüyor; yanıt biraz gecikebilir.' : '';
  settle();
  if (L.state === 'thinking') setSub(L.workSub);
  if (amend) {
    L.ignoreRun = L.amending = Chat.isRunning(); // geri alınan turun kalan olayları yok sayılır
  } else {
    // Sözü kesilen tur kapanana kadar bekle (aynı sohbette tek görev çalışır).
    L.waitingSend = true;
    for (let i = 0; i < 50 && Chat.isRunning(); i++) await new Promise((r) => setTimeout(r, 100));
    if (!L) return false;
    L.ignoreRun = false;
    L.waitingSend = false;
  }
  if (!modelChosen()) {
    L.agentDone = true;
    say('Henüz bir model seçilmedi. Model Merkezi\'nden bir model seç ya da "modeller neler" diye sor.');
    return true;
  }
  L.waitAt = L.soundAt = performance.now();
  L.waitSaid = false;
  L.spoke = false;
  L.work = null;
  L.busy = null;
  L.busySaid = false;
  L.speakAt = state === 'maybe' ? endAt + MAYBE_MS : 0;
  L.sniff = aside ? '' : null;
  const sent = L.sent = { text, startAt, endAt, aside, rest, turn: 0, session: null, tool: false, heardAt: 0 };
  const turn = await Chat.sendText(text, { voice: true, amend, aside });
  if (!L) return !!turn;
  if (turn) {
    sent.turn = turn;
    sent.session = Chat.currentId();
    return true;
  }
  L.sent = null;
  L.waitAt = 0;
  L.ignoreRun = L.amending = false;
  L.agentDone = !Chat.isRunning();
  if (L.mode === 'active') settle();
  return false;
}

/** Yanıt gecikiyor: bir kez, nedenine göre sesli bilgi (yanıtın ilk sözcüğü ya da onay gelince beklenmez). */
function waitNotice() {
  if (L.state !== 'thinking' || L.hush || talking() || L.player.busy || L.pendingTts) return;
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
  if (st?.state === 'failed' && prev !== 'failed') trouble();
  if (st?.state === 'ready' && prev !== 'ready' && !Chat.isRunning()) Chat.prepare(L?.mode === 'active');
}

// ---------------------------------------------------------------- sesli komutlar
async function runCommand(cmd, who = '') {
  const running = Chat.isRunning();
  L.sent = null; // komuttan sonra söylenen, önceki mesajın devamı değildir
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
    case 'meant': {
      const skip = lastSkip();
      if (!skip) break;
      dropSkip(skip);
      L.strikes = 0;
      handleText(skip.text, { sure: true });
      break;
    }
    case 'enroll':
      if (speaker) introduceAndReturn(); else say(NO_SPEAKER_TEXT);
      break;
    case 'listen':
      if (cmd.only) await listenOnlyMe(true);
      else if (!guarding()) say('Zaten herkesi dinliyorum.');
      else if (who !== 'me') say('Sesini tanıyamadım; bunu yalnızca sen isteyebilirsin. Ekranın üstündeki düğmeyi de kullanabilirsin.');
      else { togglePaused(); say('Tamam, bu sohbette herkesi dinliyorum.'); }
      break;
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

/** "Yalnızca beni dinle": ayarı açar ya da duraklatmayı kaldırır; ses tanıtılmadıysa tanıtma penceresini açar. */
async function listenOnlyMe(aloud) {
  if (!speaker?.enrolled) { if (speaker) introduceAndReturn(); else say(NO_SPEAKER_TEXT); return; }
  if (!S.settings.voice.only_me) await saveSettings({ voice: { only_me: true } });
  if (!L) return;
  L.paused = false;
  L.strikes = 0;
  showGuard();
  if (aloud) say('Tamam, yalnızca seni dinliyorum.');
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
    if (ev.kind === 'done') {
      L.ignoreRun = false;
      L.agentDone = !L.waitingSend && !L.amending;
      L.amending = false;
      maybeListen();
    }
    return;
  }
  if (L.sent && (ev.kind === 'tool_start' || ev.kind === 'approval')) L.sent.tool = true;
  let { text } = ev;
  if (L.sniff !== null) {
    // Söz Feride'ye söylenmemiş olabilir: yanıtın başı "[bana değil]" olup olmadığı anlaşılana dek tutulur.
    if (ev.kind === 'discard') L.sniff = '';
    if (ev.kind === 'content') L.sniff += text;
    const no = L.sent ? notForHer(L.sniff, ev.kind === 'done' || ev.kind === 'tool_start') : false;
    if (no) { turnAway(); if (ev.kind !== 'done') return; }
    if (no === null) { if (ev.kind === 'content') return; } else if (!no) {
      text = L.sniff;
      L.sniff = null;
      if (ev.kind !== 'content') { L.her.append(text); L.text += text; }
    }
  }
  switch (ev.kind) {
    case 'start':
      L.agentDone = false;
      if (L.state === 'listening' || L.state === 'speaking') setState('thinking');
      break;
    case 'content':
      L.her.append(text);
      L.her.scrollTop = L.her.scrollHeight;
      // Kullanıcı konuşuyor ya da söylediği çevriliyor: yanıt biriktirilir; söz çıkmazsa kaldığı yerden okunur.
      if (!L.hush && (talking() || pending())) L.hush = 'speech';
      if (L.hush && L.hush !== 'speech') break;
      L.text += text;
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
      Object.assign(L, { hush: false, approval: ev, asks: 0, unclear: false, unchecked: false });
      showApproval(ev);
      say(APPROVAL_TEXT);
      break;
    case 'approval_resolved':
      if (L.work) L.work.at = performance.now(); // izin beklenen süre işten sayılmaz (bkz. waitNotice)
      if (L.approval?.id === ev.id) hideApproval();
      break;
    case 'done':
      if (!L.hush) pumpSentences(true); else if (L.hush !== 'speech') L.text = '';
      // Kullanıcı tam o anda konuşuyorsa yanıt bekletilir (bkz. resumeSpeaking).
      if (L.hush !== 'speech' || !(talking() || pending())) L.hush = false;
      L.workSub = '';
      L.agentDone = true;
      L.work = null;
      hideApproval();
      if (ev.error) say('Bir hata oluştu, ayrıntılar sohbette.');
      // Ek talimat görev biterken geldiyse ajana ulaşmadı: yeni mesaj olarak gönderilir.
      if (ev.unsent?.length) { queueSend({ text: ev.unsent.join('\n'), aside: !!ev.unsent_aside }); break; }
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
      if (before.trim()) say(before, true);
      if (!L.codeSaid) { L.codeSaid = true; say('Kodu ekranda gösteriyorum.', true); }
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
        if (rest.trim()) say(rest, true);
      }
      return;
    }
    const sentence = L.text.slice(0, cut);
    L.text = L.text.slice(cut);
    say(sentence, true);
  }
}

function speechText(t) {
  return t
    .replace(/\[(sesli[^\]]*|bana değil)\]\s*/gi, '') // sesli mesaj işaretleri (model yanlışlıkla yazarsa okunmasın)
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

/** Cümleyi seslendirir. `answer`: ajanın yanıtından (kısa bildirim değil). */
function say(raw, answer = false) {
  if (!L) return;
  const text = speechText(raw);
  if (!text || !/[\p{L}\p{N}]/u.test(text)) return;
  const me = L;
  const gen = L.gen;
  const item = { text, answer };
  L.spoke = true;
  L.saying.push(item);
  L.pendingTts++;
  // İstekler sırayla gider (TTS motoru tek iş parçacıklı); çalma sırası korunur.
  L.ttsChain = L.ttsChain.then(async () => {
    if (L !== me || gen !== me.gen) return;
    try {
      const b64 = await S.rpc.call('voice.speak', { text });
      // Söz bitmemiş olabilir (bkz. MAYBE_MS). Zamanlayıcı yerine ses çerçeveleri sayılır: pencere arkadayken yavaşlamazlar.
      if (L === me && performance.now() < me.speakAt) await new Promise((r) => { me.gate = r; });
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
  const said = { text: item.text, at: 0, end: 0, clip };
  return me.player.enqueue(b64, {
    start: () => {
      const now = performance.now();
      me.said = me.said.filter((x) => now - x.at < 20000);
      me.said.push(said);
      said.at = now;
      me.clip = clip;
      if (item.answer && me.sent) me.sent.heardAt ||= now;
    },
    end: () => { me.saying = me.saying.filter((x) => x !== item); said.end = performance.now(); if (!clip) me.herAt = said.end; },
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
  if (!L || L.mode !== 'active' || talking() || L.approval) return;
  if (L.player.busy || L.pendingTts > 0) return;
  if (L.closeAfterSpeech) { L.closeAfterSpeech = false; close(); return; }
  if (!L.agentDone) { if (L.state === 'speaking') setState('thinking'); return; }
  if (L.held || pending()) return; // söylenen birazdan gönderilecek
  L.cuts = 0;
  if (L.state !== 'listening') setState('listening');
}

function stopSpeaking(stopAgent) {
  L.gen++;
  L.speakAt = 0; // bekletilen cümle varsa atılır (bkz. MAYBE_MS)
  L.gate?.();
  L.gate = null;
  L.pendingTts = 0;
  L.text = '';
  L.saying = [];
  L.resume = [];
  L.ducked = false;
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
    L.sent = null;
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
 * Onay sorusuna sesli yanıt: yalnızca açık bir "evet" izin verir (bkz. approvalAnswer). Kullanıcı sesini tanıttıysa "evet"
 * ancak onun sesinden sayılır (ses ayırma duraklatılmışken de). Tanıtmadıysa kaydın Türkçe olduğu kesin olmalı (`turkish`):
 * kalabalık uğultusundan "Evet." uydurulabiliyor, İngilizce "yes" ise hep böyle yazılıyor. Emin olunamazsa yeniden sorulur.
 */
function voiceApproval(text, who, turkish, overlap) {
  L.you.textContent = text;
  // Kullanıcının sözü bitti: işin sonucu seslendirilir (konuşmaya başlayınca susturulmuştu).
  L.resume = [];
  if (L.hush === 'speech') L.hush = false;
  const a = approvalAnswer(text);
  // Diline iki kez üst üste bakılamadıysa (ekran kartı meşgul) ikincisi sayılır. `overlap`: Feride'nin kendi sesi olabilir
  // (bkz. heard).
  const sure = who ? who === 'me' : !overlap && (turkish >= DOUBT[1] || (turkish === undefined && L.unchecked));
  if (a === 'allow' && !sure) { L.unchecked = !who && turkish === undefined; askAgain(UNSURE_TEXT); }
  else if (a) Chat.answerApproval(L.approval.id, a, 'voice');
  else askAgain(UNCLEAR_TEXT);
}

/**
 * İzin yanıtı anlaşılmadı: soru en çok MAX_ASKS kez sesli yinelenir, ortamdaki konuşmaya (televizyon) durmadan yanıt
 * verilmesin. Ekrandaki soru durur, sonraki "evet" yine geçerlidir.
 */
function askAgain(text) {
  L.unclear = true;
  settle();
  if (++L.asks <= MAX_ASKS) say(L.asks < MAX_ASKS ? text : 'Yine anlayamadım. Ekrandan da seçebilirsin.');
}

/** İzin beklenirken yazıya dökülemeyen ses, kaçan bir "evet" olabilir: ekranda yazar, sessizlik gelirse soru yinelenir. */
function missedAnswer() {
  const me = L;
  const { sess, uttId, approval, asks } = me;
  me.unclear = true;
  setTimeout(() => {
    if (L !== me || me.mode !== 'active' || me.sess !== sess || me.uttId !== uttId || me.approval !== approval || me.asks !== asks) return;
    if (asks < MAX_ASKS && !pending() && !me.player.busy && !me.pendingTts) askAgain(UNCLEAR_TEXT);
  }, ASK_MS);
}
