// Konuşmadan yazıya çevrilen metni yorumlar: "Hey Feride" uyandırma sözcüğü ve hemen uygulanan kısa sesli komutlar
// (dur, sus, yeni sohbet, model değiştir…). Saf işlevler; tarayıcıya ve sunucuya dokunmaz (testleri tools/ altında).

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

const NUM = { bir: '1', iki: '2', uc: '3', dort: '4', bes: '5', alti: '6', yedi: '7', sekiz: '8', dokuz: '9', on: '10', yirmi: '20', otuz: '30', kirk: '40', elli: '50', yetmis: '70' };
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
  return t.split(' ').filter(Boolean).map((x) => NUM[x] || x)
    .filter((x) => !/^[a-z]$/.test(x) && !/^(it|instruct|gguf|ud|xl|chat|hf)$/.test(x));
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
    if (score > bestScore) { best = m; bestScore = score; }
  }
  return bestScore >= 3 ? best : null;
}

/**
 * Hemen uygulanan kısa sesli komutlar. Yalnızca cümlenin tamamı komutsa eşleşir; böylece "testleri çalıştır, hata
 * çıkarsa dur" gibi istekler ajana gider.
 */
export function voiceCommand(text) {
  const s = norm(text);
  if (!s || s.split(' ').length > 8) return null;
  if (/^(tamam |hayir |lutfen )?(dur|durdur|durun|dur dur|iptal|iptal et|vazgec|vazgectim|birak|yeter|stop|gorevi durdur|isi durdur|durdur onu|hemen dur)( lutfen)?$/.test(s)) return { kind: 'stop' };
  if (/^(tamam )?(sus|sessiz ol|sesini kes|kes sesini|biraz sus|sus artik|konusma)( lutfen)?$/.test(s)) return { kind: 'hush' };
  if (/^(tamam |tesekkurler |tesekkur ederim |sagol |sag ol )?(kapat|kapan|gorusuruz|gorusmek uzere|hosca kal|bu kadar|simdilik bu kadar|canli sohbeti kapat|dinlemeyi birak|dinlemeyi kapat)$/.test(s)) return { kind: 'bye' };
  if (/^(yeni (bir )?sohbet( ac| baslat| olustur)?|sohbeti sifirla|yeni konusma( baslat| ac)?)$/.test(s)) return { kind: 'new_chat' };
  if (/^(dusunme(yi)?|dusunme modunu|dusunerek calismayi) (ac|etkinlestir)$/.test(s)) return { kind: 'thinking', on: true };
  if (/^(dusunme(yi)?|dusunme modunu|dusunerek calismayi) (kapat|kapa)$/.test(s)) return { kind: 'thinking', on: false };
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
