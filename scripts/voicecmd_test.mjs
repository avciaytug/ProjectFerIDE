// Sesli komut ve "Hey Feride" ayrıştırıcısının testleri: node scripts/voicecmd_test.mjs
import { matchWake, findWake, voiceCommand, pickModel, norm, spokenDuration, approvalAnswer, echoOf, tailOf, sentenceState, joinParts, addressee, notForHer } from '../ui/js/voicecmd.js';
let fail = 0;
const eq = (name, got, want) => { const ok = JSON.stringify(got) === JSON.stringify(want); if (!ok) { fail++; console.log('HATA', name, '→', JSON.stringify(got), 'beklenen', JSON.stringify(want)); } };
// uyandırma
eq('a', matchWake('Hey Feride.'), '');
eq('b', matchWake('Hey, Feride!'), '');
eq('c', matchWake('Hey Feride, yarın hava nasıl olacak?'), 'yarın hava nasıl olacak?');
eq('d', matchWake('HEY FERİDE bana bir fıkra anlat'), 'bana bir fıkra anlat');
eq('e', matchWake('Hey Ferid.'), '');
eq('f', matchWake('Hey Veride, dur'), 'dur');
eq('g', matchWake('Ey Feride'), '');
eq('h', matchWake('Feride?'), '');
eq('i', matchWake('Feride geldi mi?'), null);
eq('j', matchWake('Merhaba nasılsın'), null);
eq('k', matchWake('Feride bir yapay zeka asistanıdır.'), null);
eq('l', matchWake('Heyferide'), '');
eq('m', matchWake('Hey Fer ide'), '');
eq('n', matchWake('Hey Fred'), null);
eq('o', matchWake('hey'), null);
eq('p', matchWake('Bugün Feride ile konuştum'), null);
eq('q', matchWake(''), null);
eq('r', matchWake('Hey Ferhat'), null);
// onay sorusuna sesli yanıt: yalnızca açık bir "evet" izin verir
for (const t of ['Evet.', 'Evet, izin veriyorum.', 'İzin ver', 'Onaylıyorum', 'Tamam, devam et.', 'Olur', 'Peki, yap', 'Tabii ki yapabilirsin'.replace(' ki', ''), 'Evet lütfen', 'Hadi yap']) eq(`onay ${t}`, approvalAnswer(t), 'allow');
for (const t of ['Anlayamadım. İzin veriyor musun?', 'Yine anlayamadım. Ekrandan da seçebilirsin.']) eq(`Feride'nin sözü ${t}`, approvalAnswer(t), null);
eq('izin veriyorum', approvalAnswer('Evet, izin veriyorum.'), 'allow');
for (const t of ['Hayır.', 'Hayır, yapma', 'İptal et', 'Dur', 'İzin verme', 'İzin vermiyorum', 'Tamam, vazgeç', 'Olmaz', 'İstemiyorum', 'Gerek yok', 'Devam etme', 'Onaylamıyorum']) eq(`ret ${t}`, approvalAnswer(t), 'deny');
for (const t of ['Ne yapıyorsun?', 'Yapıyor musun?', 'Devamını oku', 'Tamam ama önce fiyatı söyle', 'Olur mu?', 'Evet ya da hayır', 'Tamam mı?', 'Bunu yapınca ne olur?', 'Bu işlem için iznin gerekiyor', 'Yarın hava nasıl', 'Tamam şimdi şu dosyayı da düzenle', '']) eq(`belirsiz ${t}`, approvalAnswer(t), null);
// yankı: Feride'nin kendi sesi
const dedi = 'Yarın İstanbul\'da hava güneşli olacak. Sıcaklık on beş derece civarında.';
eq('y1', echoOf('Yarın İstanbul\'da hava', dedi), true);
eq('y2', echoOf('hava güneşli olacak', dedi), true);
eq('y3', echoOf('hava güneşi olacak', dedi), true);
eq('y4', echoOf('Peki ya Ankara?', dedi), false);
eq('y5', echoOf('Yarın Ankara\'da hava nasıl olacak?', dedi), false);
eq('y6', echoOf('', dedi), false);
eq('y7', echoOf('sıcaklık', dedi), true);
eq('y8', echoOf('Onu boş ver, bana müzik aç', dedi), false);
// komutlar
eq('c1', voiceCommand('Dur.'), { kind: 'stop' });
eq('c2', voiceCommand('Durdur lütfen'), { kind: 'stop' });
// Kısa sözün uzatılması ya da biraz yanlış yazılması
for (const t of ['Duuur!', 'Dürr.', 'Dur dur.', 'Durr, dur']) eq(`dur ${t}`, voiceCommand(t), { kind: 'stop' });
for (const t of ['Süs.', 'Suuss', 'Sus sus.']) eq(`sus ${t}`, voiceCommand(t), { kind: 'hush' });
for (const t of ['Feride dur.', 'Ferite, dur.', 'Dur Feride!', 'Dur artık.', 'Feride, dur artık!', 'Feride, yeter artık.', 'Tamam Feride, dur lütfen.', 'Hemen dur.', 'Dur bir dakika.', 'Bir dakika dur.', 'Hayır, dur.', 'Dursana Feride.'])
  eq(`dur ${t}`, voiceCommand(t), { kind: 'stop' });
for (const t of ['Feride sus.', 'Sus Feride.', 'Sus artık.', 'Artık sus.', 'Bir sus lütfen.', 'Sus artık Feride.', 'Tamam, sessiz ol lütfen.', 'Artık konuşma.']) eq(`sus ${t}`, voiceCommand(t), { kind: 'hush' });
for (const t of ['Feride.', 'Tamam.', 'Tamam Feride.', 'Tamam artık.', 'Feride durum ne?', 'Dur, önce raporu bitir.', 'Dur bakalım, yarın hava nasıl?', 'Bir konuşma.', 'Arabayı durdur.', 'Hata çıkarsa dur.', 'Bir dakika.'])
  eq(`komut değil ${t}`, voiceCommand(t), null);
for (const t of ['Durum', 'Dürüm', 'Süslü', 'Durum nedir?', 'Susadım']) eq(`değil ${t}`, voiceCommand(t), null);
eq('ret Dürr', approvalAnswer('Dürr.'), 'deny');
eq('c3', voiceCommand('İptal et'), { kind: 'stop' });
eq('c4', voiceCommand('Sus.'), { kind: 'hush' });
eq('c5', voiceCommand('Görüşürüz!'), { kind: 'bye' });
eq('c6', voiceCommand('Teşekkürler, bu kadar.'), { kind: 'bye' });
eq('c7', voiceCommand('Yeni sohbet aç'), { kind: 'new_chat' });
eq('c8', voiceCommand('Düşünmeyi aç'), { kind: 'thinking', on: true });
eq('c9', voiceCommand('Düşünme modunu kapat'), { kind: 'thinking', on: false });
eq('t1', voiceCommand('Düşünce seviyesini yüksek yap'), { kind: 'thinking_level', level: 'high' });
eq('t2', voiceCommand('düşünce seviyesini çok yüksek yap.'), { kind: 'thinking_level', level: 'xhigh' });
eq('t3', voiceCommand('Düşünmeyi en yüksek yap'), { kind: 'thinking_level', level: 'max' });
eq('t4', voiceCommand('düşünce seviyesi orta olsun'), { kind: 'thinking_level', level: 'medium' });
eq('t5', voiceCommand('Düşünce seviyesini artır'), { kind: 'thinking_step', dir: 1 });
eq('t6', voiceCommand('düşünce seviyesini düşür'), { kind: 'thinking_step', dir: -1 });
eq('t7', voiceCommand('Derin düşün ve bu hatayı bul'), null);
eq('c10', voiceCommand('Hangi modeli kullanıyorsun?'), { kind: 'which_model' });
eq('c11', voiceCommand('Modeller neler?'), { kind: 'list_models' });
eq('c12', voiceCommand('Gemma modeline geç'), { kind: 'model', name: 'gemma' });
eq('c13', voiceCommand('Modeli Qwen 3 yap'), { kind: 'model', name: 'qwen 3' });
eq('c14', voiceCommand('Kuven modelini aç'), { kind: 'model', name: 'kuven' });
eq('c15', voiceCommand('Testleri çalıştır, hata çıkarsa dur'), null);
eq('c16', voiceCommand('Bu dosyayı aç ve oku'), null);
eq('c17', voiceCommand('Dosyayı kapat'), null);
eq('c18', voiceCommand('Yeni modeli yükle'), null);
eq('c19', voiceCommand('Modeli değiştir Gemma'), { kind: 'model', name: 'gemma' });
// model seçimi
const models = [
  { name: 'gemma-4-26B-A4B-it-Q4_K_M.gguf', path: 'a' },
  { name: 'Qwen3-8B-Q8_0.gguf', path: 'b' },
  { name: 'Qwen3.8-27B-UD-Q8_K_XL.gguf', path: 'c' },
  { name: 'gpt-oss-20b-mxfp4.gguf', path: 'd' },
];
eq('m1', pickModel('gemma', models)?.path, 'a');
eq('m2', pickModel('kuven 3 8b', models)?.path, 'b');
eq('m3', pickModel('qwen 27b', models)?.path, 'c');
eq('m4', pickModel('ci pi ti os', models)?.path, 'd');
eq('m5', pickModel('mistral', models), null);
eq('m6', pickModel('gemma dört', models)?.path, 'a');
// sözle söylenen sayılar ve aynı modelin farklı nicemlemeleri
const mine = ['Huihui-Qwen3.8-27B-abliterated-Q4_K.gguf', 'Huihui-Qwen3.8-27B-abliterated-Q8_0.gguf', 'gemma-4-12b-it-Q8_0.gguf',
  'gemma-4-26B-A4B-it-Q8_0.gguf', 'gemma-4-31B-it-Q4_K_M.gguf', 'gemma-4-31B-it-Q8_0.gguf'].map((n) => ({ name: n, path: n }));
eq('m7', pickModel('gemma otuz bir', mine)?.path, 'gemma-4-31B-it-Q8_0.gguf');
eq('m8', pickModel('gemma yirmi altı', mine)?.path, 'gemma-4-26B-A4B-it-Q8_0.gguf');
eq('m9', pickModel('gemma on iki', mine)?.path, 'gemma-4-12b-it-Q8_0.gguf');
eq('m10', pickModel('gemma 31b', mine)?.path, 'gemma-4-31B-it-Q8_0.gguf');
eq('m11', pickModel('kuven yirmi yedi', mine)?.path, 'Huihui-Qwen3.8-27B-abliterated-Q8_0.gguf');
eq('m12', voiceCommand('Gemma yirmi altı modeline geç.'), { kind: 'model', name: 'gemma yirmi alti' });
// başka sohbetteki işi durdurma (sesli soru onu beklerken)
const so = { kind: 'stop_others' };
eq('so1', voiceCommand('Diğer işi durdur.'), so);
eq('so2', voiceCommand('Öbür görevi iptal et.'), so);
eq('so3', voiceCommand('Arka plandaki işleri durdur lütfen.'), so);
eq('so4', voiceCommand('Diğerlerini durdurur musun?'), so);
eq('so5', voiceCommand('Hey Feride, diğer sohbetteki işi durdur.'), so);
eq('so6', voiceCommand('Diğer sohbeti kapat.'), so);
eq('so7', voiceCommand('Tamam, öteki işi bırak.'), so);
eq('so8', voiceCommand('Tüm diğer işleri durdur.'), so);
eq('nso1', voiceCommand('İşi durdur.'), { kind: 'stop' });
eq('nso2', voiceCommand('Durdur.'), { kind: 'stop' });
eq('nso3', voiceCommand('Diğer dosyayı kapat.'), null);
eq('nso4', voiceCommand('Başka bir şarkı aç.'), null);
eq('nso5', voiceCommand('Diğer modeli kapat.'), null);
eq('nso6', voiceCommand('Tüm işleri durdur.'), null);
eq('nso7', voiceCommand('Canlı sohbeti kapat.'), { kind: 'bye' });
eq('n1', norm('Hey, FERİDE!  Işık'), 'hey feride isik');
// metnin ortasında seslenme (müzik/TV sürerken)
eq('fw1', findWake('Müzik çalıyor ve hey Feride müziği kapat.'), 'müziği kapat.');
eq('fw2', findWake('bugün hava çok güzel, hey Feride.'), '');
eq('fw3', findWake('Feride geldi mi?'), null);
eq('fw4', findWake('Hey Feride, yarın?'), 'yarın?');
eq('fw5', findWake('Ali ile Feride geldi'), null);
eq('fw6', findWake('Bu Türkçe bir konuşmadır. Feride bir yapay zeka asistanıdır.'), null);
eq('fw7', findWake('falan filan hey fer ide saat kaç'), 'saat kaç');
eq('fw8', findWake('Dün akşam arkadaşlarla sahile yürüdük'), null);
eq('fw9', findWake('Feride.'), '');
// canlı sohbeti kapatma
const bye = { kind: 'bye' };
eq('b1', voiceCommand('Canlı oturum modunu kapat.'), bye);
eq('b2', voiceCommand('Sesli sohbeti kapatır mısın?'), bye);
eq('b3', voiceCommand('Canlı moddan çık.'), bye);
eq('b4', voiceCommand('Tamam, kapatabilirsin.'), bye);
eq('b5', voiceCommand('Feride, canlı sohbeti kapat lütfen.'), bye);
eq('b6', voiceCommand('Oturumu sonlandır.'), bye);
eq('b7', voiceCommand('Sohbeti bitirelim.'), bye);
eq('b8', voiceCommand('Kapat.'), bye);
eq('b9', voiceCommand('Görüşürüz Feride!'), bye);
eq('b10', voiceCommand('Hoşça kal.'), bye);
eq('b11', voiceCommand('Teşekkür ederim, şimdilik bu kadar.'), bye);
eq('b12', voiceCommand('Mikrofonu kapat.'), bye);
eq('b13', voiceCommand('Dinlemeyi bırak.'), bye);
eq('b14', voiceCommand('Canlı sohbeti kapat'), bye);
eq('b15', voiceCommand('Beklemeye geç.'), bye);
eq('b16', voiceCommand('İyi geceler.'), bye);
eq('b17', voiceCommand('Kapan.'), bye);
eq('b18', voiceCommand('Çıkış yap.'), bye);
eq('b20', voiceCommand('"İkânlı oturu" modunu kapat.'), bye); // Whisper'ın duyma hatası
eq('b21', voiceCommand('Şimdi bu oturumu kapat bakalım.'), bye);
eq('b22', voiceCommand('Canlı sohbetten çıkalım.'), bye);
// kapatma sayılmayanlar (ajana gider ya da başka komut)
eq('nb13', voiceCommand('Oyunu kapat.'), null);
eq('nb14', voiceCommand('Modeli kapat.'), null);
eq('nb15', voiceCommand('Sesi kapat.'), null);
eq('nb16', voiceCommand('Bu dosyayı kapat.'), null);
eq('nb17', voiceCommand('Canlı yayını kapat.'), null);
eq('nb18', voiceCommand('Ekranı kapat.'), null);
eq('nb1', voiceCommand('Tarayıcıyı kapat.'), null);
eq('nb2', voiceCommand('Bitir.'), null);
eq('nb3', voiceCommand('Kapatma!'), null);
eq('nb4', voiceCommand('Kapalı mı?'), null);
eq('nb5', voiceCommand('Düşünme modunu kapat.'), { kind: 'thinking', on: false });
eq('nb6', voiceCommand('Işıkları kapat.'), null);
eq('nb7', voiceCommand('Sesli sohbet nasıl çalışıyor?'), null);
eq('nb8', voiceCommand('Konuşma.'), { kind: 'hush' });
eq('b19', voiceCommand('Bu kadar yeter.'), bye);
eq('nb10', voiceCommand('Yeni sohbet aç'), { kind: 'new_chat' });
eq('nb11', voiceCommand('Karanlık modu kapat.'), null);
eq('nb12', voiceCommand('Teşekkürler.'), null);
// bekleme bildirimindeki süre
eq('d1', spokenDuration(114), '2 dakika');
eq('d2', spokenDuration(75), '1 buçuk dakika');
eq('d3', spokenDuration(25), '30 saniye');
eq('d4', spokenDuration(8), '10 saniye');
eq('d5', spokenDuration(50), '1 dakika');
eq('d6', spokenDuration(400), '6 buçuk dakika');
// Kendi sesinin yarım kalan yankısı
eq('yankı yarım 1', echoOf('Anlı.', 'Anladım.'), true);
eq('yankı yarım 2', echoOf('Evet, din', 'Evet, dinliyorum.'), true);
eq('yankı değil 1', echoOf('Anlat bana', 'Anladım.'), false);
eq('yankı değil 2', echoOf('Evet, dinle beni', 'Evet, dinliyorum.'), false);
// Söz bitti mi: bitmiş cümleye hemen yanıt verilir, yarım kalanda beklenir
for (const t of ['Yarın İstanbul\'da hava nasıl olacak?', 'Bana bir fıkra anlat.', 'Saat kaç', 'Bugün günlerden ne', 'Masaüstündeki rapor dosyasını oku.',
  'Bana yarın için bir liste yap.', 'Dün başladığımız işe devam edelim.', 'Bir hikaye anlat bana.', 'Bir daha söyle.', 'Bu dosyayı sil.', 'Sesi biraz aç.',
  'Teşekkür ederim.', 'Evet.', 'Hayır.', 'Tamam.', 'Dur.', 'Sus.', 'Evet, izin veriyorum.', 'Olur.', 'Peki, devam et.', 'Yok, gerek yok.', 'Feride.', 'İyi geceler.',
  'Kahve nasıl yapılır', 'Euro kaç lira', 'Sana bir şey soracağım.', 'Hayır, öbürü.', 'Emin değilim.', 'Bana kendini tanıt.', 'Beş dakika sonra hatırlat.',
  'Söyle bana yarın havayı.', 'Bu benim.', 'Ben de.', 'Diğer işi durdur.', '']) eq(`bitti ${t}`, sentenceState(t), 'done');
for (const t of ['Yarın sabah için', 'Yarın sabah için.', 'Ben şimdi şey', 'Ama', 'Bir de', 'Bana bir', 'Masaüstündeki dosyaları.', 'Şu projedeki hataları', 'Yarın Ankara\'da',
  'İstanbul\'dan Ankara\'ya', 'Önce dosyayı açıp', 'Eve gelince', 'Bunu yaparken', 'Eğer hava güzel olursa', 'Bana şunu söyle,', 'Annemle babam için', 'Hani geçen gün konuştuğumuz',
  'Düşünüyorum da', 'Diyorum ki', 'Yani', 'Bir dakika, ııı', 'Sana sormak istediğim', 'Dün akşam izlediğimiz filmdeki', 'Bilgisayarı açtığımda', 'Oraya gitmeden',
  'Bana bir hikâye anlat ama', 'Hava güzelse gidelim çünkü', 'Dosyayı aç ve', 'Sabah kalktım, sonra...', 'Bu kadar.']) eq(`yarım ${t}`, sentenceState(t), 'open');
for (const t of ['Bu projenin toplam maliyeti', 'Geçen hafta yazdığımız raporun', 'Hava durumu']) eq(`belirsiz söz ${t}`, sentenceState(t), 'maybe');
// Feride soru sorduysa kısa parça tam yanıttır
for (const t of ['Yarın için', 'Ankara\'da', 'Bir', 'Mavi olanı', 'Akşama doğru']) eq(`yanıt ${t}`, sentenceState(t, { asked: true }), 'done');
for (const t of ['Şey', 'Mavi ama', 'Yani']) eq(`yarım yanıt ${t}`, sentenceState(t, { asked: true }), 'open');
eq('parça 1', joinParts('Yarın sabah için.', 'Bana alarm kur.'), 'Yarın sabah için Bana alarm kur.');
eq('parça 2', joinParts('Bana bir hikâye anlat.', 'Ama kısa olsun.'), 'Bana bir hikâye anlat. Ama kısa olsun.');
eq('parça 3', joinParts('Bugün hava…', 'nasıl?'), 'Bugün hava nasıl?');
// Söz kime söylendi: odada biri varken adıyla seslenilen Feride değildir; belirsizde model karar verir
for (const t of ['Yarın hava nasıl olacak?', 'Bana bir fıkra anlat', 'Anneme mesaj yaz', 'Ahmet\'e e-posta gönder', 'Yağmur yağacak mı?', 'Deniz seviyesi nedir?', 'Tamam teşekkürler'])
  eq(`Feride'ye ${t}`, addressee(t), 'her');
for (const t of ['Anne, yemek hazır mı?', 'Baba, geliyor musun?', 'Çocuklar, sessiz olun', 'Anne!']) eq(`başkasına ${t}`, addressee(t), 'aside');
for (const t of ['Yemek hazır mı anne?', 'Oğlum, kapıyı kapat.'])
  { eq(`başkasına ${t}`, addressee(t, { otherAgo: 5000 }), 'aside'); eq(`belki ${t}`, addressee(t), 'maybe'); }
eq('nerede anne', addressee('Kumanda nerede anne?', { otherAgo: 5000 }), 'aside');
eq('elinden ne', addressee('Elinde anne?', { otherAgo: 5000 }), 'maybe');
eq('yazdırılan metin', addressee('Anne, akşam geç kalacağım.', { asked: true, herAgo: 2000 }), 'maybe');
for (const t of ['Canım, çay koyar mısın?', 'Zeynep telefonun çalıyor', 'Deniz, buraya gel', 'Anne sütü nasıl artırılır?', 'Anne yemek hazır mı?', 'Alo, nasılsın?']) eq(`belki ${t}`, addressee(t), 'maybe');
eq('karşılık', addressee('Olur, akşam gideriz.', { otherAgo: 3000 }), 'maybe');
eq('konuşma sürüyor', addressee('Tamam geliyorum.', { asideAgo: 6000 }), 'maybe');
eq('kullanıcının sesi', addressee('Evi biraz toplayalım.', { otherAgo: 60000 }), 'her');
eq('benzeyen ses', addressee('Evi biraz toplayalım.', { otherAgo: 60000, unsure: true }), 'maybe');
eq('uzaktan söyleyen kullanıcı', addressee('Evi biraz toplayalım.', { unsure: true }), 'her');
eq('soruya yanıt', addressee('Mavi olsun.', { asked: true, herAgo: 2000, otherAgo: 9000 }), 'her');
eq('araya giren', addressee('Mavi olsun.', { asked: true, herAgo: 9000, otherAgo: 2000 }), 'maybe');
eq('adıyla', addressee('Feride, anneme ne alsam?', { otherAgo: 1000, asideAgo: 1000 }), 'her');
eq('adıyla 2', addressee('Anne, dur. Feride, bize bir şarkı aç.', { otherAgo: 1000 }), 'her');
for (const t of ['[bana değil]', 'Bana değil.', '[Bana değil] Annenle konuşuyorsun.']) eq(`değil ${t}`, notForHer(t), true);
for (const t of ['', '[', '[bana', 'Bana de']) eq(`bekle ${t}`, notForHer(t), null);
for (const t of ['Bana göre', 'Tamam', '[bana kalırsa']) eq(`yanıt ${t}`, notForHer(t), false);
eq('bitti', notForHer('[bana', true), false);
eq('sana söyledim', voiceCommand('Sana söylüyorum Feride.')?.kind, 'meant');
eq('yalnızca beni', voiceCommand('Artık yalnızca beni dinle.')?.only, true);
eq('herkesi', voiceCommand('Herkesi dinle.')?.only, false);
eq('sesimi tanı', voiceCommand('Sesimi yeniden tanı.')?.kind, 'enroll');
for (const t of ['Beni dinle', 'Herkesi dinleyen bir program yaz', 'Sana bir şey sordum']) eq(`komut değil ${t}`, voiceCommand(t), null);
for (const t of ['Evet, tabii ki izin veriyorum.', 'Evet, dosyayı silmene izin veriyorum.', 'Tabii ki.', 'Evet Feride, bunu yapabilirsin.']) eq(`uzun onay ${t}`, approvalAnswer(t), 'allow');
for (const t of ['Evet ama önce bak, izin veriyorum', 'Sesini tam seçemedim. İznini biraz daha uzun bir cümleyle söyler misin? Ekrandan da seçebilirsin.', 'Seçemedim', 'İznini biraz daha', 'Ekrandan da seçebilirsin']) eq(`onay değil ${t}`, approvalAnswer(t), null);
// Geç gelen hoparlör sesinin sonu
eq('yankı sonu 1', tailOf('Ağaç büyümüş.', 'Ertesi sabah kocaman bir ağaç büyümüş.'), true);
eq('yankı sonu 2', tailOf('yümüş', 'Ertesi sabah kocaman bir ağaç büyümüş.'), true);
eq('yankı sonu 3', tailOf('Mavi.', 'Kırmızı mı olsun, mavi mi?'), false);
eq('yankı sonu 4', tailOf('ağaç', 'Ertesi sabah kocaman bir ağaç büyümüş.'), false);
eq('yankı sonu 5', tailOf('', 'Tamam.') || tailOf('Peki tamam.', 'Tamam.'), false);
eq('yankı sonu 6', tailOf('nasılsın', 'İyiyim, teşekkür ederim. Sen nasılsın?'), true);
eq('yankı sonu 7', tailOf('aç büyümüş', 'Ertesi sabah kocaman bir ağaç büyümüş.'), true);
console.log(fail ? `${fail} hata` : 'hepsi geçti');
process.exit(fail ? 1 : 0);
