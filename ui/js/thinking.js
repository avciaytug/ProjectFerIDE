// Düşünce seviyesi (aç/kapa değil, kademeli). Çekirdekteki `config::ThinkingLevel` ile aynı adlar.
export const LEVELS = [
  ['minimal', 'En az (düşünmeden)', 'Model doğrudan yanıt verir: en hızlı.'],
  ['low', 'Düşük', 'Kısa düşünür (~1 bin token).'],
  ['medium', 'Orta', 'Orta uzunlukta düşünür (~4 bin token).'],
  ['high', 'Yüksek', 'Uzun düşünür (~8 bin token).'],
  ['xhigh', 'Çok yüksek', 'Çok uzun düşünür (~16 bin token).'],
  ['max', 'En yüksek', 'Sınırsız düşünür: en isabetli, en yavaş.'],
];

// Düşünme bütçesi: 0 = seviyeye göre.
export const BUDGETS = [[0, 'Otomatik (seviyeye göre)'], [-1, 'Sınırsız'], [1000, '1.000 token'], [5000, '5.000 token'], [10000, '10.000 token']];

/** Ayarlardaki geçerli seviye (eski aç/kapa ayarından da türetilir). */
export function currentLevel(settings) {
  const a = settings?.agent || {};
  return a.thinking_level || (a.thinking ? 'max' : 'minimal');
}

export function levelLabel(v) {
  return LEVELS.find((l) => l[0] === v)?.[1] || v;
}

/** Kaydedilecek ayar parçası (eski sürümler için aç/kapa da güncellenir). */
export function levelPatch(v) {
  return { agent: { thinking_level: v, thinking: v !== 'minimal' } };
}

export const HINTS = 'Mesajınızda "hızlı cevap ver" derseniz o yanıtta az, "derin düşün" derseniz çok, "maksimum doğruluk" derseniz sınırsız düşünülür. Canlı sesli sohbette model, ayrıca istenmedikçe kısa düşünür.';
