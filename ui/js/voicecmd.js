// Konuşmadan yazıya çevrilen metni yorumlar: "Hey Feride" uyandırma sözcüğü ve hemen uygulanan kısa sesli komutlar
// (dur, sus, kapat, yeni sohbet, model değiştir…). Saf işlevler; tarayıcıya ve sunucuya dokunmaz
// (testleri: node scripts/voicecmd_test.mjs).

/** Türkçe küçük harf, aksansız (ı→i, ş→s, ğ→g, ü→u, ö→o, ç→c). */
export function fold(s) {
  return String(s || '').toLocaleLowerCase('tr-TR').replace(/ı/g, 'i').normalize('NFD').replace(/\p{M}/gu, '');
}

/** Metnin sözcükleri (harf/rakam dizileri) ve metindeki konumları. */
function tokens(text) {
  return [...String(text || '').matchAll(/[\p{L}\p{N}]+/gu)].map((m) => ({ w: fold(m[0]), at: m.index }));
}

/** Sadeleştirilmiş metin: sözcükler tek boşlukla. */
export function norm(text) {
  return tokens(text).map((t) => t.w).join(' ');
}

function lev(a, b) {
  const m = a.length;
  const n = b.length;
  let prev = Array.from({ length: n + 1 }, (_, j) => j);
  for (let i = 1; i <= m; i++) {
    const cur = [i];
    for (let j = 1; j <= n; j++) cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
    prev = cur;
  }
  return prev[n];
}

const GREET = new Set(['hey', 'hay', 'hei', 'hej', 'he', 'hee', 'ey', 'eyy', 'hi', 'heyy', 'hayy', 'ei']);
// Whisper'a verilen bağlam ipucu ("Feride bir yapay zeka asistanıdır") gürültüde geri okunabiliyor: uyandırma sayılmaz.
const ECHO = /yapay zeka asistan|turkce bir konusma/;
const isName = (w, tol) => w.length >= 4 && lev(w, 'feride') <= tol;

/**
 * "Hey Feride …" ile mi başlıyor? Evetse uyandırma sözcüğünden sonra söyleneni (komut, yoksa '') döndürür; değilse null.
 * Gerçek bir Feride'den söz eden cümleler ("Feride geldi mi?") tetiklemez: "hey" gibi bir seslenme ya da yalnızca "Feride" gerekir.
 */
export function matchWake(text) {
  const t = tokens(text);
  if (!t.length) return null;
  const all = t.map((x) => x.w).join(' ');
  if (ECHO.test(all)) return null;
  const w = t.map((x) => x.w);
  let skip = wakeAt(w, 0);
  if (!skip && w.length === 1 && w[0] === 'feride') skip = 1;
  if (!skip) return null;
  if (skip >= t.length) return '';
  return String(text).slice(t[skip].at).trim();
}

/** i. sözcükte seslenme ("hey feride", "hey fer ide", "heyferide") başlıyorsa kaç sözcük sürdüğü; yoksa 0. */
function wakeAt(w, i) {
  const [a, b, c] = [w[i], w[i + 1], w[i + 2]];
  if (b !== undefined && GREET.has(a) && isName(b, 2)) return 2;
  if (c !== undefined && GREET.has(a) && isName(b + c, 1)) return 3; // "fer ide"
  if (/^(hey|hay|hei|ey)/.test(a) && isName(a.replace(/^(hey|hay|hei|ey)/, ''), 1)) return 1; // "heyferide"
  return 0;
}

/**
 * matchWake gibi, ama seslenme metnin ortasında da olabilir (müzik, TV ya da uzun konuşma sürerken söylenen
 * "Hey Feride"); seslenmeden önceki sözler atılır.
 */
export function findWake(text) {
  const first = matchWake(text);
  if (first !== null) return first;
  const t = tokens(text);
  if (!t.length || ECHO.test(t.map((x) => x.w).join(' '))) return null;
  const w = t.map((x) => x.w);
  for (let i = 1; i < w.length; i++) {
    const skip = wakeAt(w, i);
    if (skip) return i + skip >= t.length ? '' : String(text).slice(t[i + skip].at).trim();
  }
  return null;
}

const NUM = { bir: '1', iki: '2', uc: '3', dort: '4', bes: '5', alti: '6', yedi: '7', sekiz: '8', dokuz: '9', on: '10', yirmi: '20', otuz: '30', kirk: '40', elli: '50', altmis: '60', yetmis: '70', seksen: '80', doksan: '90' };
// Model adlarının Türkçe konuşmada duyulduğu biçimler.
const ALIAS = [
  [/\b(kuven|kuen|kven|kuvin|kuvven|kiven|kwen|kuyven|kuin)\b/g, 'qwen'],
  [/\b(cemma|gema|jemma|cema)\b/g, 'gemma'],
  [/\b(lama|lamma|yama)\b/g, 'llama'],
  [/\b(dip ?sik|dipsik|dipsiik)\b/g, 'deepseek'],
  [/\b(ci ?pi ?ti|cipiti|gpt) ?(o ?es ?es|oss|os)\b/g, 'gpt oss'],
  [/\b(mistıral|mistiral|mistrel)\b/g, 'mistral'],
  [/\b(fi|fay)\b/g, 'phi'],
  [/\b(ci el em|cielem)\b/g, 'glm'],
];

function modelWords(s) {
  // Nicemleme eki (Q4_K_M, IQ3_XS, Q8_0, F16…) ve uzantı ayırt edici değil: atılır.
  let t = fold(s).replace(/\.gguf$/, '').replace(/(^|[-_. ])(i?q\d(?:_[a-z0-9]+)*|b?f(?:16|32))(?=$|[-_. ])/g, ' ');
  t = t.replace(/[^a-z0-9]+/g, ' ');
  for (const [re, to] of ALIAS) t = t.replace(re, to);
  t = t.replace(/([a-z])(\d)/g, '$1 $2').replace(/(\d)([a-z])/g, '$1 $2');
  // Sözle söylenen sayılar: "otuz bir" → 31, "yirmi altı" → 26, "on iki" → 12.
  const out = [];
  for (const x of t.split(' ').filter(Boolean).map((w) => NUM[w] || w)) {
    const prev = out[out.length - 1];
    if (/^[1-9]$/.test(x) && /^[1-9]0$/.test(prev || '')) out[out.length - 1] = String(Number(prev) + Number(x));
    else out.push(x);
  }
  return out.filter((x) => !/^[a-z]$/.test(x) && !/^(it|instruct|gguf|ud|xl|chat|hf)$/.test(x));
}

/** Dosya adındaki nicemleme düzeyi (Q8_0 → 8, Q4_K_M → 4, F16 → 16; yoksa 0). */
function quantLevel(name) {
  const m = /(?:^|[-_.])(?:i?q(\d)|b?f(16|32))(?=$|[-_.])/i.exec(String(name || ''));
  return m ? Number(m[1] || m[2]) : 0;
}

/** Söylenen model adına en çok benzeyen yerel model ({name, path} listesinden); emin değilse null. */
export function pickModel(spoken, models) {
  const q = modelWords(spoken);
  if (!q.length) return null;
  let best = null;
  let bestScore = 0;
  for (const m of models || []) {
    const mt = modelWords(m.name || '');
    let score = 0;
    for (const x of q) {
      if (mt.includes(x)) score += /^\d+$/.test(x) ? 2 : 3;
      else if (x.length >= 3 && mt.some((y) => y.length >= 3 && (y.startsWith(x) || x.startsWith(y)))) score += 1;
    }
    // Eşitlikte daha yüksek nicemleme (aynı modelin Q8'i Q4'ünden önce) seçilir.
    if (score > bestScore || (score > 0 && score === bestScore && quantLevel(m.name) > quantLevel(best.name))) {
      best = m;
      bestScore = score;
    }
  }
  return bestScore >= 3 ? best : null;
}

// Canlı sohbeti kapatma: vedalaşma ya da "kapat" fiili. Bir nesne söylendiyse canlı sohbetle ilgili olmalı ("canlı
// oturum modunu kapat", "sesli sohbeti bitir", "canlı moddan çık"); "dosyayı kapat", "tarayıcıyı kapat" ajana gider.
// Nesne sözcükleri küçük duyma hatalarına dayanıklı eşleşir ("İkânlı oturu modunu kapat" → canlı oturum modunu kapat).
const BYE_PHRASE = /^(gorusuruz|gorusmek uzere|hosca kal|gule gule|bay bay|bye bye|iyi geceler|bu kadar|simdilik bu kadar|bugunluk bu kadar|bu kadar yeter|beklemeye gec|bekleme moduna gec|uyku moduna gec|dinlemeyi birak|beni dinlemeyi birak)$/;
const BYE_FILLER = new Set(['tamam', 'peki', 'hadi', 'haydi', 'lutfen', 'artik', 'simdi', 'hemen', 'feride', 'hey', 'tesekkurler',
  'tesekkur', 'ederim', 'ediyorum', 'sagol', 'sag', 'ol', 'eyvallah', 'istiyorum', 'rica', 'evet']);
// Yalnızca "… kapat" yapısında atılır ("bu kadar" vedalaşmasını bozmasın).
const BYE_POINTER = new Set(['bu', 'su', 'sen', 'bakalim']);
const LIVE_WORDS = ['canli', 'sesli', 'oturum', 'oturumu', 'oturumunu', 'sohbet', 'sohbeti', 'sohbetten', 'konusma', 'konusmayi',
  'konusmadan', 'mod', 'modu', 'modunu', 'moddan', 'modundan', 'dinleme', 'dinlemeyi', 'dinlemeden', 'mikrofon', 'mikrofonu'];
const isLiveWord = (w) => LIVE_WORDS.includes(w)
  || (w.length >= 5 && LIVE_WORDS.some((x) => x.length >= 5 && lev(w, x) <= (w.length >= 6 ? 2 : 1)));
const CLOSE_VERB = /^(kapat(ir|irsin|abilir|abilirsin|abilirsiniz|alim|in|iniz|sana|iver|mani|manizi)?|kapa|kapan(sin|abilir|abilirsin|ir)?|cik(alim|abilir|abilirsin|in)?|cikis)$/;
// "Bitir", "sonlandır" tek başına görevle ilgili olabilir: yalnızca canlı sohbet söylendiyse kapatır.
const END_VERB = /^(bitir(elim|ebilir|ebilirsin|in)?|sonlandir(alim|abilir|abilirsin|in)?)$/;
const ASK_WORD = /^(misin|musun|misiniz|musunuz|mi|mu)$/;

function isBye(s) {
  if (BYE_PHRASE.test(s)) return true;
  let w = s.split(' ').filter((x) => !BYE_FILLER.has(x));
  if (!w.length) return false;
  if (BYE_PHRASE.test(w.join(' '))) return true;
  w = w.filter((x) => !BYE_POINTER.has(x));
  if (!w.length) return false;
  if (w.length > 1 && ASK_WORD.test(w[w.length - 1])) w = w.slice(0, -1);
  if (w.length > 1 && w[w.length - 1] === 'yap' && w[w.length - 2] === 'cikis') w = w.slice(0, -1);
  const verb = w[w.length - 1];
  const objs = w.slice(0, -1);
  if (!objs.every(isLiveWord)) return false;
  return CLOSE_VERB.test(verb) || (objs.length > 0 && END_VERB.test(verb));
}

// Başka sohbette çalışan işi durdurma: "diğer işi durdur", "öbür görevi iptal et", "arka plandaki işleri durdur",
// "diğer sohbeti kapat". Sesli soru başka bir sohbetin işini beklerken Feride bunu önerir.
const OTHER_WORD = /^(diger|digeri|digerini|digerleri|digerlerini|obur|oburu|oburunu|oburleri|oburlerini|oteki|otekini|otekileri|otekilerini|baska|baskalarini|arkadaki|arkaplandaki|tum|butun)$/;
const OTHER_TASK = /^(is|isi|isler|isleri|isini|islerini|gorev|gorevi|gorevler|gorevleri|gorevini|gorevlerini|sohbet|sohbeti|sohbetteki|sohbetdeki|sohbetleri|sohbetlerdeki|islem|islemi|islemleri|hepsini)$/;
const OTHER_STOP = /^(durdur(un|sana|ur|abilir|abilirsin)?|bitir|sonlandir|kes|iptal|kapat|birak)$/;
function isStopOthers(s) {
  let w = s.split(' ').filter((x) => !BYE_FILLER.has(x));
  while (w.length > 1 && /^(musun|misin|mi|mu|et|eder|edebilir|edebilirsin|edin|ediver|lutfen)$/.test(w[w.length - 1])) w = w.slice(0, -1);
  const at = w.indexOf('arka');
  if (at >= 0 && w[at + 1] === 'plandaki') w.splice(at, 2, 'arkaplandaki');
  if (w.length < 2 || !OTHER_STOP.test(w[w.length - 1])) return false;
  const mid = w.slice(0, -1);
  return mid.some((x) => OTHER_WORD.test(x) && x !== 'tum' && x !== 'butun') && mid.every((x) => OTHER_WORD.test(x) || OTHER_TASK.test(x));
}

/**
 * Hemen uygulanan kısa sesli komutlar. Yalnızca cümlenin tamamı komutsa eşleşir; böylece "testleri çalıştır, hata
 * çıkarsa dur" gibi istekler ajana gider.
 */
const LEVEL_WORDS = { 'en az': 'minimal', minimum: 'minimal', dusuk: 'low', orta: 'medium', yuksek: 'high', 'cok yuksek': 'xhigh', 'en yuksek': 'max', maksimum: 'max' };

export function voiceCommand(text) {
  const s = norm(text);
  if (!s || s.split(' ').length > 8) return null;
  if (isStopOthers(s)) return { kind: 'stop_others' };
  // "Feride dur", "dur artık", "sus Feride": seslenme ve pekiştirme sözcükleri atılır.
  const bare = s.split(' ').filter((w) => !isName(w, 1) && !/^(hey|tamam|artik|lutfen|hadi|haydi|hemen)$/.test(w)).join(' ');
  if (/^(hayir )?((bir |bi )?(dakika )?du+r+(sana)?( du+r+| (bir |bi )?dakika| bekle| yapma| orada| hele| bakalim)*|durdur|durun|iptal|iptal et|vazgec|vazgectim|birak|yeter|stop|gorevi durdur|isi durdur|durdur onu)$/.test(bare)) return { kind: 'stop' };
  if (/^((bir |bi |biraz )?su+s+(sana)?( su+s+)*|sessiz ol|sesini kes|kes sesini|konusma)$/.test(bare)) return { kind: 'hush' };
  if (isBye(s)) return { kind: 'bye' };
  if (/^(yeni (bir )?sohbet( ac| baslat| olustur)?|sohbeti sifirla|yeni konusma( baslat| ac)?)$/.test(s)) return { kind: 'new_chat' };
  // Kimin dinleneceği ve "sana söyledim": Feride'nin yok saydığı son söz gönderilir.
  if (/^(feride )?(artik |bundan sonra |simdi )?(yalnizca|sadece|yalniz|bir tek) beni dinle( lutfen)?$/.test(s)) return { kind: 'listen', only: true };
  if (/^(feride )?(artik |bundan sonra |simdi )?(herkesi|hepimizi|bizi) dinle( lutfen)?$/.test(s)) return { kind: 'listen', only: false };
  if (/^(feride )?(benim )?sesimi (yeniden |tekrar |bir daha )?(tani|taniman lazim|tanit|ogren|kaydet)( lutfen)?$/.test(s)) return { kind: 'enroll' };
  if (/^(feride )?(ben )?(onu |bunu )?(sana|seninle) (ben )?(soyluyorum|soyledim|diyorum|dedim|konusuyorum|konustum|sordum|soruyorum)( feride| ben)?$/.test(s)) return { kind: 'meant' };
  if (/^(dusunme(yi)?|dusunme modunu|dusunerek calismayi) (ac|etkinlestir)$/.test(s)) return { kind: 'thinking', on: true };
  if (/^(dusunme(yi)?|dusunme modunu|dusunerek calismayi) (kapat|kapa)$/.test(s)) return { kind: 'thinking', on: false };
  // Düşünce seviyesi: "düşünce seviyesini yüksek yap", "düşünmeyi en yüksek yap", "düşünce seviyesini artır".
  const lv = s.match(/^(?:dusunce seviyesi(?:ni)?|dusunme seviyesi(?:ni)?|dusunceyi|dusunmeyi) (en az|minimum|dusuk|orta|yuksek|cok yuksek|en yuksek|maksimum)(?: yap| olsun| ayarla| sec)?$/);
  if (lv) return { kind: 'thinking_level', level: LEVEL_WORDS[lv[1]] };
  if (/^(dusunce seviyesi(ni)?|dusunme seviyesi(ni)?|dusunceyi|dusunmeyi) (artir|yukselt|arttir|cogalt)$/.test(s)) return { kind: 'thinking_step', dir: 1 };
  if (/^(dusunce seviyesi(ni)?|dusunme seviyesi(ni)?|dusunceyi|dusunmeyi) (azalt|dusur|indir)$/.test(s)) return { kind: 'thinking_step', dir: -1 };
  if (/^(su an |simdi )?hangi model(i|le|de)? ?(kullaniyorsun|calisiyorsun|acik|yuklu|kullaniliyor)?$/.test(s) && s.includes('hangi')) return { kind: 'which_model' };
  if (/^((hangi |yuklu |yerel )?modeller(i|im)? ?(neler|say|listele|var|nedir)?|model listesi)$/.test(s)) return { kind: 'list_models' };
  let m = s.match(/^(?:modeli|model) (.+?) (?:yap|olsun|sec|ac|baslat|yukle|kullan|olarak degistir|ile degistir)$/);
  if (m) return { kind: 'model', name: m[1] };
  m = s.match(/^(.+?) model(?:ine|ini|i|e|e gec)? ?(?:gec|ac|baslat|yukle|kullan|sec)$/);
  if (m && !/^(bu|su|o|baska|yeni|diger)$/.test(m[1])) return { kind: 'model', name: m[1] };
  m = s.match(/^modeli (?:degistir|degis) (.+)$/);
  if (m) return { kind: 'model', name: m[1] };
  return null;
}

// Onay sorusuna yanıtlar. İzin yalnızca açık bir "evet"le verilir: "ne yapıyorsun", "tamam ama önce …", "olur mu" izin
// sayılmaz (yeniden sorulur).
const YES_WORD = /^(evet|evett|onayla|onayliyorum|onayladim|onay|tamam|tamamdir|olur|olsun|peki|tabii|tabi|elbette|aynen|kabul|uygun|yap|yapabilirsin|yapsin|devam|izin|isterim|istiyorum)$/;
const NO_WORD = /^(hayir|yok|olmaz|olmasin|istemiyorum|istemem|reddet|reddediyorum|iptal|du+r+|durdur|vazgec|vazgectim|kalsin|birak|bosver|sakin|onaylamiyorum|onaylama|yapma|yapmasin|etme|etmesin|verme|vermiyorum|vermem|gerek)$/;
const DOUBT_WORD = /^(mi|mu|misin|musun|ama|fakat|ancak|once|ne|neden|niye|nicin|nasil|hangi|kim|nerede|nereye|kac|bekle|sonra|degil|eger|belki|galiba|bilmiyorum|emin)$/;
const YES_FILLER = /^(et|edebilirsin|ediyorum|ver|veriyorum|verdim|lutfen|hadi|haydi|feride|hey|sen|ben|bunu|bu|isleme|islemi|islem|icin|sana|hemen|simdi|ya|ki)$/;
// Açık izin cümlesi: "evet, dosyayı silmene izin veriyorum". İşin adı da geçebilir.
const YES_CLEAR = /^(evet|tamam|olur|peki|tabii?( ki)?|elbette)( \S+){0,6} izin (veriyorum|verdim)$/;

/** Onay sorusuna sesli yanıt: 'allow' | 'deny' | null (anlaşılmadı ya da şarta bağlı: yeniden sorulur). */
export function approvalAnswer(text) {
  const w = norm(text).split(' ').filter(Boolean);
  if (!w.length) return null;
  const yes = w.some((x) => YES_WORD.test(x));
  const no = w.some((x) => NO_WORD.test(x));
  if (no && w.includes('evet')) return null; // "evet ya da hayır"
  if (no) return 'deny';
  if (!yes || w.some((x) => DOUBT_WORD.test(x))) return null;
  // İzin cümlesi kısadır ve yalnızca izinle ilgili sözcükler içerir.
  return YES_CLEAR.test(w.join(' ')) || w.every((x) => YES_WORD.test(x) || YES_FILLER.test(x)) ? 'allow' : null;
}

const alike = (a, b) => a === b || (a.length >= 4 && b.length >= 4 && lev(a, b) <= (Math.min(a.length, b.length) >= 7 ? 2 : 1));

/** Duyulan söz, az önce söylenenin (`said`) parçası mı: hoparlörden mikrofona kaçan kendi sesi (yankı)? */
export function echoOf(heard, said) {
  const h = norm(heard).split(' ').filter(Boolean);
  const t = norm(said).split(' ').filter(Boolean);
  if (!h.length || !t.length) return false;
  // Kendi sesi araya girilmiş sayılınca susar: duyulan son sözcük yarım kalmış olabilir ("dinliyorum" → "din").
  const cut = (a, b) => a.length >= 3 && a.length <= 5 && b.length > a.length && a.slice(0, 3) === b.slice(0, 3);
  // En uzun ortak alt dizi (sözcük sırası korunur, araya giren yanlış duyulmuş sözcükler atlanır).
  let prev = new Array(t.length + 1).fill(0);
  h.forEach((x, i) => {
    const cur = [0];
    const eq = (b) => alike(x, b) || (i === h.length - 1 && cut(x, b));
    for (let j = 1; j <= t.length; j++) cur[j] = eq(t[j - 1]) ? prev[j - 1] + 1 : Math.max(prev[j], cur[j - 1]);
    prev = cur;
  });
  return prev[t.length] >= Math.max(1, Math.ceil(h.length * 0.75));
}

/**
 * Duyulan söz, az önce biten cümlenin (`said`) sonu mu: sesi geç veren hoparlörden (Bluetooth, televizyon) gelen yankı? İlk
 * sözcüğün başı kesilmiş olabilir ("büyümüş" → "yümüş"). Sorudaki seçenek ("Kırmızı mı, mavi mi?" → "mavi") cümlenin sonu
 * değildir.
 */
export function tailOf(heard, said) {
  const h = norm(heard).split(' ').filter(Boolean);
  const end = norm(said).split(' ').filter(Boolean).slice(-h.length);
  if (!h.length || end.length < h.length) return false;
  return h.every((x, i) => alike(x, end[i]) || (i === 0 && x.length >= (h.length > 1 ? 2 : 3) && end[i].endsWith(x)));
}

/** Kalan süre, seslendirmek için yuvarlanmış: 114 → "2 dakika", 75 → "1 buçuk dakika", 25 → "30 saniye". */
export function spokenDuration(secs) {
  if (secs < 50) return `${Math.max(10, Math.round(secs / 10) * 10)} saniye`;
  const halves = Math.round(secs / 30);
  const m = Math.floor(halves / 2);
  return halves % 2 ? `${m} buçuk dakika` : `${m} dakika`;
}

const setOf = (s) => new Set(s.split(/\s+/).filter(Boolean));

// ---------------------------------------------------------------- kime söylendi?
// Canlı sohbet açıkken kullanıcı odadaki başka biriyle de konuşur. Seslenmeler (küçük harf, aksansız): birincilerle Feride'ye
// seslenilmez, ikincilerle seyrek seslenilir; üçüncüler ve kişi adları her ikisi de olabilir.
const FAMILY = /^(anne(cigim)?|baba(cigim)?|cocuklar|dede(cigim)?|babaanne|anneanne|teyze(cigim)?|amca(cigim)?|yenge|karicigim|kocacigim)$/;
const KIN = new RegExp(`${FAMILY.source}|^(oglum|kizim|yavrum)$`);
const CALL = /^(canim|hayatim|askim|tatlim|birtanem|bebegim|kanka|kardesim|hocam|dostum|arkadasim|arkadaslar|beyler|gencler|abi|abla|agabey|abicigim|ablacigim|dayi|hala|komsu|usta|kaptan)$/;
const PERSON = setOf(`ahmet mehmet mustafa ali huseyin hasan ibrahim ismail osman yusuf murat omer ramazan halil suleyman abdullah mahmut
  salih kemal recep hakan serkan emre burak cem efe eymen yigit kerem kaan berk ozan tolga ugur volkan orhan bulent
  erdem ercan erhan erkan fatih furkan gokhan ilker koray metin necati oguz okan polat rifat selim sinan soner tamer
  tuncay turgut veli yasin zafer fatma ayse emine hatice zeynep elif meryem serife zehra hanife merve esra busra
  kubra tugba ozlem yasemin hulya songul filiz gulay nuray pinar sibel sevim aysel aylin asli basak burcu buse ceren
  cigdem didem dilek ebru esin gamze gizem gonca hande irem leyla melek melike melis merih nazli nermin nese nilgun
  nurcan oya pelin rana seda selin sema sena sevda sevil sila simge sinem tuba tulay yeliz yonca zerrin aytac
  arda atakan aziz baran batuhan cihan cengiz cuneyt dogukan engin enes eren gurkan harun ilhan irfan kadir mesut
  musa nihat nuri rasim riza sami semih serdar serhat sedat sezer taner tarik tayfun yavuz yilmaz azra ecrin alperen
  miran asaf goktug`);
// Sözlük anlamı da olan adlar: ancak virgülle seslenildiyse ("Deniz, buraya gel").
const PERSON_WORD = setOf(`alper aras asya baris bora can defne deniz derya dogan duru ece ela eylul gul hira kader levent masal mert mine
  mira nehir nil nur onur oyku poyraz ruzgar savas sevgi sultan toprak tuna ufuk umut yagmur yaprak`);

/**
 * Canlı sohbette söylenen söz kime? 'her': Feride'ye. 'aside': odadaki başka birine ("Anne, …"; ötekilerde odada biri de
 * konuştuysa). 'maybe': söze bakıp model karar versin. `asked`: Feride az önce soru sordu; `herAgo`, `otherAgo`, `asideAgo`: Feride'nin,
 * başka birinin, en son da Feride'ye söylenmeyen sözün üzerinden geçen süre (ms). `unsure`: söyleyenin kullanıcı olduğu kesin değil.
 */
export function addressee(text, { asked = false, unsure = false, herAgo = Infinity, otherAgo = Infinity, asideAgo = Infinity } = {}) {
  const raw = String(text || '').trim();
  const w = norm(raw).split(' ');
  if (w.includes('feride') || voiceCommand(raw)) return 'her';
  // "Anne, çay var mı?", "Çay var mı anne?", "Zeynep telefonun çalıyor."
  const [first, last] = [w[0], w[w.length - 1]];
  const comma = /^\p{L}+\s*[,!]/u.test(raw) || w.length === 1;
  // Feride az önce soru sorduysa yazdırılan bir metin olabilir ("Ne yazayım?" … "Anne, geç kalacağım.").
  if (comma && FAMILY.test(first) && !(asked && herAgo < 12000)) return 'aside';
  const calls = (is) => (comma && is(first)) || (w.length > 1 && is(last));
  const kin = calls((x) => KIN.test(x));
  // "Elinden ne…" ile "elinde anne" aynı duyulur; "Kumanda nerede anne?" ise seslenmedir.
  const before = w[w.length - 2] || '';
  const maybeNe = last === 'anne' && /[dt][ae]$/.test(before) && !QUESTION.has(before);
  if (kin && !maybeNe && Math.min(otherAgo, asideAgo) < 60000) return 'aside';
  if (kin || calls((x) => CALL.test(x) || PERSON.has(x)) || (comma && PERSON_WORD.has(first)) || first === 'alo'
    || (/^\p{L}+\s/u.test(raw) && (KIN.test(first) || PERSON.has(first)))) return 'maybe';
  if (asked && herAgo < Math.min(otherAgo, 12000)) return 'her';
  // Sesi kullanıcınınkine benzeyen biri her sözünde ayırt edilemez.
  return otherAgo < (unsure ? 120000 : 12000) || asideAgo < 20000 ? 'maybe' : 'her';
}

/** Model "[bana değil]" mi yazıyor (bkz. prompt.rs, SESLİ SOHBET)? Yanıtın başına bakılır; henüz belli değilse null. */
export function notForHer(answer, complete = false) {
  const s = norm(answer);
  if (/^bana degil\b/.test(s)) return true;
  return complete || !'bana degil'.startsWith(s) ? false : null;
}

// ---------------------------------------------------------------- söz bitti mi?
// Türkçede cümle çoğunlukla çekimli bir eylemle biter. Söz bir bağlaçla, "şey" gibi bir dolguyla, zarf-fiille ("gidip",
// "gelince") ya da yüklemi hiç söylenmemiş bir tümleçle ("masaüstündeki dosyayı") duruyorsa kullanıcı düşünüyordur.
// Bunlarla biten söz her durumda yarımdır.
const OPEN_HARD = setOf(`ve veya yahut veyahut ile ama amma fakat ancak lakin cunku zira yani sey seyi mesela ornegin hatta ayrica
  ustelik eger sayet hem diye ise iken e ee eee eeee i ii iii a aa aaa ih hm hmm mm mmm ah hani oysa halbuki neyse dolayisiyla yoksa`);
// Bunlarla biten söz, öncesinde yüklem ya da soru sözcüğü yoksa yarımdır ("yarın sabah için", "saat beşe kadar").
const OPEN_SOFT = setOf(`icin gibi kadar gore dolayi ragmen dair iliskin hakkinda ilgili olarak sonra once zaman en daha cok pek hangi
  her bazi butun tum kendi bu su o benim senin onun bizim sizin onlarin itibaren boyunca beri karsi dogru uzere yerine disinda icinde`);
const QUESTION = setOf(`ne neden niye nicin nasil nerede nereye nereden neresi kim kimin kime kimi kimler kimdir kac kacta kaci kacinci
  hangi hangisi mi mu misin musun miyim muyum miyiz muyuz misiniz musunuz midir mudur neler nedir neymis neydi naber`);
const PREDICATE = setOf(`var yok degil lazim gerek gerekli sart mumkun olur olmaz tamam evet hayir peki lutfen merhaba selam gunaydin
  tesekkurler tesekkur sagol eyvallah iyiyim ister istemez yeter yeterli`);
// Çekimli eylemler; adlarla karışan birkaç sözcük aşağıda ayrılır.
const FINITE = /((iyor|uyor)(um|sun|uz|sunuz|lar)?|[ae]c(ak|ek|ag|eg)(im|um|iz|uz|sin|sun|siniz|sunuz|lar|ler)?|m[iu]s(im|um|sin|sun|iz|uz|siniz|sunuz|lar|ler|t[iu].*)?|(d|[fstkchp]t)[iu](m|n|k|niz|nuz|lar|ler)?|m[ae]li(yim|sin|yiz|siniz|lar|ler)?|[aeiu]r(im|um|sin|sun|iz|uz|siniz|sunuz)|m[ae]z(sin|siniz|lar|ler)?|m[ae]m|m[ae]y[iu]z|[ae]bilir.*|([ae]y|[ae]l)im|s[iu]n(lar|ler)?|[dt][iu]r(lar|ler)?|..s[ae]n[ae])$/;
const NOT_FINITE = setOf(`simdi kendi yedi kedi hadi haydi alti parti adi cadi ordu kutu ciddi maddi ebedi icin gun dun cun butun uzun
  yarin sorun kadin altin gelecek icecek yiyecek giyecek tum yari ait kart kurt sokak bugun`);
// Sık kullanılan emirler (ek almadan): "Söyle bana yarın havayı" gibi devrik cümlelerde yüklem baştadır.
const IMPERATIVE = setOf(`ac kapat soyle anlat oku goster bul ara cal baslat gonder ekle sil hatirlat kur al ver et yap git gel dur sus
  hesapla cevir ozetle listele kaydet indir oynat tekrarla acikla karsilastir oner duzelt duzenle olustur hazirla incele arastir
  yukle paylas sor say sec gec don bekle dinle konus temizle tasi kopyala yapistir buyut kucult artir azalt birak ol unut getir gotur
  koy tut cikar cik gir kal yaz bak dene devam unutma yapma etme acma alma verme gitme gelme soyleme silme kapatma ogret ogren
  bitir tamamla topla cikart ayarla degis kontrol guncelle calis yenile isle tani tanit izle kaldir sustur kes kis yak sondur dusun
  dusunme anlatsana soylesene uyar uyandir hatirla cevapla yanitla ilerle atla tikla bas oyna doldur sakla birlestir ayir uzat kisalt
  sadelestir iyilestir gelistir yedekle coz bagla esle durdur baglan gorustur toparla`);
const GERUND_NOUN = setOf(`grup tip ekip takip sahip galip garip tertip rakip nasip talip klip ayip kayip kulup mektup uslup gurup merak
  barak gerek yurek borek kurek direk erken dusunce ince yemek ekmek parmak irmak kaymak cakmak basamak emek demek`);
// Zarf-fiiller ve ad-fiiller: "gidip", "bakarak", "gelince", "yaparken", "geldikçe", "yapmadan", "geldiğinde", "olursa".
const GERUND = /(.[iu]p|[ae]r[ae]k|[iu]nc[ae]|(r|z|yor|mis|mus|cak|cek|var|yok)ken|[dt][iu]kc[ae]|m[ae]d[ae]n|[dt][iu]g[iu](m|n|m[iu]z|n[iu]z|lar[iu]n|ler[iu]n)?d[ae])$/;
const CONDITION = /(r|z|yor|mis|mus|[dt][iu]y|cak|cek|var|degil)s[ae](m|n|k|niz|lar|ler)?$/;
// Yüklemi söylenmemiş tümleçler: "yapmak", "istediğim", "dosyayı", "fiyatını", "masasına", "Ankara'da", "projenin".
const OBJECT = /(m[ae]k|[dt][iu]g[iu](m|n|m[iu]z|n[iu]z|lar|ler)?[iuae]?|[aeiu]y[iu]|[iu]n[iu]|l[ae]r[iu]|[iu]n[ae]|l[ae]r[ae]|[aeiu]y[ae]|[dt][ae]|[dt][ae]n|[dt][ae]ki|n[iu]n)$/;
const NOT_OBJECT = setOf(`iyi dayi kuyu buyu koyu duyu uyu yeni mini dini cini yine anne nine makine hazine ruya hikaye turkiye zaten
  neden birden aniden yeniden beden maden vatan burada orada surada nerede nereden da de hala tane saniye tarafta normalde aslinda
  galiba herhalde onda bende sende evde disarida iceride yukarida asagida`);

/**
 * Duran söz bitmiş mi? 'done': bitmiş; 'open': belirgin biçimde yarım; 'maybe': yüklem duyulmadı, ikisi de olabilir ("hava
 * durumu" ya da "bu projenin toplam maliyeti…"). `asked`: Feride az önce soru sordu; "yarın için" gibi kısa bir parça o
 * zaman tam yanıttır. 2824 gönüllü cümlesinde ölçüldü: bitmişlerin %2'si 'open', %10'u 'maybe'; rastgele yerden kesilmiş
 * cümlelerin %40'ı 'open', %45'i 'maybe'.
 */
export function sentenceState(text, { asked = false } = {}) {
  const raw = String(text || '').trim();
  const w = norm(raw.replace(/['’]/g, '')).split(' ').filter(Boolean);
  if (!w.length) return 'done';
  if (w.join(' ') === 'bu kadar') return 'open'; // sohbeti kapatır; "bu kadar … uzun süren ne?" ise yarım cümledir
  if (/\?["'”’)\s]*$/.test(raw) || voiceCommand(raw) || approvalAnswer(raw)) return 'done';
  const last = w[w.length - 1];
  const prev = w[w.length - 2] || '';
  const before = w.slice(0, -1);
  if (/(\.\.\.|…|[,;:–-])["'”’)\s]*$/.test(raw)) return 'open';
  if (OPEN_HARD.has(last)) return 'open';
  if (last === 'bir') return /^(on|yirmi|otuz|kirk|elli|altmis|yetmis|seksen|doksan|yuz|bin)$/.test(prev) || (asked && w.length === 1) ? 'done' : 'open';
  if (last === 'ki') return /^(de[dr]|di[yn]|oyle$|demek$|madem$|gor|duy|bil|var$)/.test(prev) ? 'open' : 'done';
  if (last === 'da' || last === 'de') {
    if (/^(ya|bir|hem|sonra|ayrica|ustune|yanina|arkasindan)$/.test(prev) || isPredicate(prev)) return 'open'; // "biliyorum da"
    return w.length <= 2 || before.some(isPredicate) ? 'done' : 'open';
  }
  if (asked && w.length <= 3) return 'done';
  if (GERUND.test(last) && !GERUND_NOUN.has(last) && last.length >= 4) return 'open';
  if (before.some(isPredicate)) return 'done';
  if (OPEN_SOFT.has(last)) {
    if (/^(benim|senin|onun|bizim|sizin|bu|su|o)$/.test(last) && /^(bu|su|o|evet|hayir|iste)$/.test(prev)) return 'done';
    return /^(bu|su|o) kadar$|^bir daha$/.test(`${prev} ${last}`) ? 'done' : 'open';
  }
  if (CONDITION.test(last)) return 'open';
  if (w.length < 2 || isPredicate(last) || /!["'”’)\s]*$/.test(raw) || /^(iyi|hayirli) (geceler|aksamlar|gunler|sabahlar)$/.test(w.join(' '))) return 'done';
  return OBJECT.test(last) && !NOT_OBJECT.has(last) && !GERUND_NOUN.has(last) ? 'open' : 'maybe';
}

/** Duraklayarak söylenen iki parçayı birleştirir: yarım kalan parçanın sonuna konuşma tanımanın koyduğu nokta atılır. */
export function joinParts(a, b) {
  const first = sentenceState(a) === 'done' ? a : a.replace(/[\s.…]+$/, '');
  return `${first} ${b}`.trim();
}

function isPredicate(x) {
  if (QUESTION.has(x) || PREDICATE.has(x) || IMPERATIVE.has(x) || x.startsWith('degil')) return true;
  return x.length >= 4 && !NOT_FINITE.has(x) && FINITE.test(x);
}
