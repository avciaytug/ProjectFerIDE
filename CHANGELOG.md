# Sürüm notları

## v5.4.45 beta — Linux'ta mikrofon çalışıyor; "Hey Feride" pencere kapatılınca da duyuyor

- **Linux'ta "Mikrofona erişilemedi: The request is not allowed…":** Linux'ta pencereyi çizen WebKitGTK, uygulama açıkça
  izin vermedikçe mikrofonu sormadan reddediyor. FerIDE artık kendi sayfasına bu izni veriyor. Canlı sohbet, sesle yazma,
  "Sesini tanıt" ve "Hey Feride" çalışıyor. Kamera ve ekran paylaşımı kapalı kalıyor.
- **Linux'ta tepsideyken "Hey Feride":** pencere gizlenince ya da küçültülünce WebKitGTK mikrofonu kapatıp sayfayı
  yavaşlatıyordu; artık arayüz arka planda çalışmayı sürdürüyor (X11 ve Wayland).
- **Windows ve Linux:** pencere X ile kapatılınca "Hey Feride" dinleyicisi de kapanıyordu (v5.4.41'den beri). Artık dinlemeyi
  sürdürüyor; yalnızca açık olan canlı sohbet bitiyor.

## v5.4.44 beta — Linux: llama.cpp, Ubuntu/Kubuntu 26.10'da da kuruluyor

- **"llama-server indirildi ama çalıştırılamadı: çıkış kodu 127 … libssl.so.3":** Ubuntu 26.10 OpenSSL 4'e geçti ve
  OpenSSL 3'ü artık kendiliğinden kurmuyor; llama.cpp'nin hazır derlemesi ise hâlâ onu istiyor. FerIDE eksik kitaplığı
  artık Ubuntu'nun kendi deposundan indirip llama.cpp'nin yanına koyuyor. Yönetici parolası gerekmez, sisteme dokunulmaz.
- Kitaplık böyle alınamazsa (ör. paket listesi hiç indirilmemişse) ve kurulumu siz başlattıysanız, sistem paketi yönetici
  parolasıyla kurulur. Fedora ve openSUSE'de de bu yol kullanılır. O da olmazsa FerIDE çalıştırılacak komutu yazar.
- Eksik kitaplık yüzünden eski llama.cpp derlemeleri boş yere indirilmiyor.

## v5.4.43 beta — Tepsideyken "Hey Feride", ekranda durum bulutsusu, daha çabuk açılış

- **"Hey Feride" pencere kapalıyken de çalışıyor:** FerIDE tepsideyken ya da simge durumundayken Windows onun arayüzünü
  yavaşlatmıyor; Feride uyanıyor, dinliyor ve sesli yanıt veriyor. Ayarlar → Ses → "Hey Feride" açık olmalıdır.
- **Durum bulutsusu (Windows):** pencere açık değilken ekranın üst ortasında, Feride'nin ne yaptığını gösteren, bulutsuya
  benzeyen bir ışık belirir. Yeşil dinliyor, mor çalışıyor, beyaz konuşuyor, mavi boşta, kırmızı ulaşılamıyor demektir.
  Sürekli durmaz: konuşma sürerken görünür, boştayken ve uzun işte birkaç saniye sonra solar. Tıklamalar altındaki pencereye
  geçer. Tam ekran oyun ve sunumda kendiliğinden belirmez. Ayarlar → Genel → **Durum bulutsusu**'ndan kapatılabilir.
- **Bilgisayar açılınca daha çabuk başlıyor:** FerIDE oturum açılır açılmaz başlıyor. Tepsi simgesi, bildirim ve bulutsu artık
  arayüzün yüklenmesini beklemiyor; MCP sunucuları da ilk 20 saniyede diski meşgul etmiyor.
- Ayarlar → Genel, FerIDE'nin oturum açıldıktan kaç saniye sonra başladığını da gösteriyor.

## v5.4.42 beta — Bilgisayar açılınca başlatma güvenilir hale geldi

- **Ayarlarda etkin olduğu halde FerIDE açılışta başlamıyordu:** Windows, internetten indirilmiş işareti taşıyan ya da
  "Yönetici olarak çalıştır" işaretli programları oturum açılışında hiç uyarı vermeden atlıyor, öbürlerini de yarım
  dakikaya kadar bekletiyor. FerIDE artık Windows'un Görev Zamanlayıcısı'yla, oturum açıldıktan birkaç saniye sonra
  başlıyor. Yönetici izni gerekmez.
- Seçeneği daha önce işaretlediyseniz yeniden işaretlemenize gerek yok; bu sürümü bir kez açmanız yeterli.
- `feride.exe` "Yönetici olarak çalıştır" işaretliyse Ayarlar bunu söyler ve **İşareti kaldır** düğmesi gösterir. Windows
  FerIDE'yi başka bir nedenle başlatamazsa nedeni aynı yerde yazar.
- Kayıt artık Görev Yöneticisi'nin "Başlangıç uygulamaları" listesinde değil, Görev Zamanlayıcısı'nda "FerIDE" adıyla
  durur. Kapatmak için Ayarlar → Genel yeterlidir; FerIDE'yi kaldırınca görev de silinir.

## v5.4.41 beta — X'e basınca FerIDE tepside çalışmayı sürdürüyor, açılışta başladığını bildiriyor

- **X artık FerIDE'yi kapatmıyor:** pencere gizlenir, FerIDE saatin yanındaki simgesiyle çalışmayı sürdürür. Yüklü model
  bellekte kalır, zamanlanmış görevler ve Telegram çalışır; açık canlı sohbet kapanır. Tamamen kapatmak için simgeye sağ
  tıklayıp **Çıkış**'ı seçin. Eski davranış için Ayarlar → Genel → **Pencere kapatılınca**'daki işareti kaldırın.
- **Bilgisayar açılınca başlama artık belli oluyor:** FerIDE arka planda başlayınca Windows bildirimi gösterir. Önceden
  hiçbir şey görünmüyordu, çünkü Windows 11 yeni simgeleri saatin yanındaki **^** okunun içinde saklıyor.
- Ayarlar → Genel → **Bilgisayar açılınca başlat**, FerIDE'nin son otomatik başlangıcının tarihini ve saatini gösterir.
  Windows başlangıç programlarını masaüstü göründükten bir süre sonra çalıştırır.

## v5.4.40 beta — Yeni logo, bilgisayar açılınca başlatma, saatin yanında FerIDE simgesi

- **Logo:** FerIDE'nin artık kendi "F" logosu var. Masaüstü ve Başlat menüsü kısayolunda, görev çubuğunda, pencere
  başlığında, Windows'un "Yüklü uygulamalar" listesinde ve arayüzde görünür. Önceden `feride.exe`'nin simgesi yoktu,
  kısayollar Windows'un boş program simgesiyle görünüyordu.
- **Bilgisayar açılınca başlat:** Ayarlar → Genel'deki kutucuğu işaretlerseniz FerIDE, oturum açtığınızda arka planda,
  pencere açmadan başlar. Varsayılan olarak kapalıdır, yönetici izni istemez. Windows'ta Görev Yöneticisi'nin
  "Başlangıç uygulamaları" ekranında da görünür; oradan kapatırsanız Ayarlar'da da kapalı görünür.
- **Sistem tepsisi:** FerIDE çalıştığı sürece saatin yanında simgesi durur. Tıklayınca pencere öne gelir; sağ tıklayınca
  çalışan sürüm, **FerIDE'yi aç** ve **Çıkış** görünür. Windows 11 yeni simgeleri saatin yanındaki **^** okunun içine
  koyar; simgeyi oradan görev çubuğuna sürükleyebilirsiniz.
- Pencere tepside gizliyken FerIDE'yi kısayoldan açarsanız ikinci bir pencere yerine o pencere gösterilir.
- Pencereyi **X** ile kapatmak eskisi gibi FerIDE'yi tamamen kapatır.

## v5.4.39 beta — FerIDE eksik ya da bozuk llama.cpp'yi kendisi onarıyor

**Kendi kendine onarım**

- FerIDE her açılışta llama.cpp'nin gerçekten çalıştığını denetliyor. Eksikse ya da açılmıyorsa siz bir şey yapmadan
  kuruyor. Windows'un istediği tek şey, Visual C++ gerekiyorsa bir yönetici onayı; reddederseniz açılışta yeniden sorulmaz.
- llama.cpp kurulduktan sonra açılmazsa Visual C++ çalışma zamanı en yeni sürüme yükseltilip yeniden deneniyor; yine
  açılmazsa bir gün kadar eski llama.cpp derlemesi deneniyor.
- Bağlantı koparsa indirme kendiliğinden yeniden başlıyor. İnternet yoksa onarım birkaç dakika içinde yeniden deneniyor.
- Kendi seçtiğiniz llama-server'a dokunulmuyor. Akıllı Uygulama Denetimi engelliyorsa FerIDE onu kapatamaz; nedenini söyler.

**llama.cpp kurulumu**

- **llama.cpp kurulamıyordu ("Arşiv açılıyor" yazısında kalıyordu):** güncel llama.cpp, Visual C++ çalışma zamanının
  14.40'tan eski sürümleriyle açılır açılmaz çöküyor. FerIDE bu kitaplıkların yalnızca var olup olmadığına bakıyor, eski
  sürümü "Kurulu" sayıyordu. Artık sürümüne de bakıyor ve eskiyse güncelliyor (tek yönetici onayı).
- Visual C++ çalışma zamanı artık llama.cpp'den önce kuruluyor. Önceden en sona kalıyordu; bu kitaplıkların hiç olmadığı
  bilgisayarda llama.cpp ilk denemede hep başarısız oluyordu.
- Yarıda kalmış ya da başka bir programın bozduğu Visual C++ kurulumu onarılıyor; bir kez denendi diye atlanmıyor.
- Kurulamayan bileşenin nedeni kendi satırında yazıyor ve günlüğe kaydediliyor. Akıllı Uygulama Denetimi engellediyse o da
  söyleniyor.

## v5.4.38 beta — Uzun sohbette dakikalarca bekletmiyor, yalnızca sizi dinleyebiliyor, sözünüzü yarıda kesmiyor

**Uzun sohbetler artık dakikalarca hazırlanmıyor**

- Uzun bir sohbette "Sohbet geçmişi hazırlanıyor" yazısı, sohbetin boyuna göre 3–5 dakika sürebiliyordu: model sohbetin
  tamamını baştan okuyordu. Son bir haftada eklenenlerle eski bir davranış bir araya gelince ortaya çıkan nedenler giderildi:
  - FerIDE eski ekran görüntülerini ve sayfa metinlerini sohbetin ortasından çıkarıyordu. Bu modeller ortası değişen sohbeti
    kaldığı yerden sürdüremez. Artık sohbetin modele gitmiş kısmına hiç dokunulmuyor, yalnızca sonuna ekleniyor.
  - Bellekten kazanmak için modelin geri dönebildiği nokta sayısı ikiye indirilmişti (v5.4.32). Gerçek sunucuda ölçüldü: en
    az üç gerekiyor.
  - Okunmuş sohbeti diskte saklayan özellik (v5.4.36), FerIDE'nin kapanmasını model çökmesi sanıp kendini bir hafta
    kapatıyordu.
- Qwen4 35B ile ölçüldü: baştan okunması 4–7 dakika sürecek 127 bin tokenlık eski bir sohbette ilk yanıt 21 saniyede,
  sonraki mesajların yanıtı yaklaşık 1 saniyede başladı. Başka bir sohbetten dönünce 2–3, FerIDE kapatılıp açılınca (model
  yüklendikten sonra) 4 saniye. Sayfa açtıran görevlerde yalnızca yeni sayfalar okundu.
- Bağlam dolduğunda eski kısım yine özetleniyor, ama artık en çok yaklaşık bir dakikada okunacak kadarı bırakılıyor; önceden
  kalan kısmın okunması 3–8 dakika sürebiliyordu. Bağlamın yüzde 70'i dolan sohbet, siz bir dakika ara verince kendiliğinden
  toparlanıyor; o sırada yazarsanız toparlama bırakılıyor ve yanıtınız beklemiyor.
- Sesli sohbette bağlam dolunca özet ya da modelin yeniden yüklenmesi beklenmiyor: eski kısmın yerine hemen kısa dökümü
  konuyor.
- Büyütülmüş bağlam artık yeni bir sohbetin ilk mesajında değil, model on dakika kullanılmayınca küçültülüyor (son sohbet
  küçük bağlama sığmayacaksa önce toparlanıyor). Önceden o mesaj, modelin yeniden yüklenmesini (bir iki dakika) bekliyordu.
- "Otomatik" bağlam en çok 256K'ya büyüyor. Daha büyüğünde her adım yavaşlıyor ve sohbetin okunmuş hali saklanamıyordu.
- Okunmuş hali herhangi bir nedenle yiten uzun sohbet baştan okunmuyor, eski kısmının dökümüyle sürüyor. Sohbet geçmişi hiçbir
  durumda silinmiyor; Feride eski ayrıntı gerektiğinde dosyadan bakabiliyor.

**Yalnızca sizi dinleme (isteğe bağlı)**

- Feride sesinizi tanıyabiliyor: televizyondaki konuşma, sokaktaki ya da odadaki başka biri mesaja dönüşmüyor. Canlı
  sohbeti ilk açtığınızda ekrandaki kısa metni okumanızı önerir (yarım dakika). Atlayabilir, sonra Ayarlar → Ses'ten ya da
  "sesimi tanı" diyerek yapabilirsiniz.
- Tanınan ses, FerIDE'yi o cihazda kullanan kişininkidir; her cihazda ayrıca tanıtılır. Ses kaydı saklanmaz; ses izi
  yalnızca o cihazda durur, başka kullanıcı hesapları açamaz, hiçbir yere gönderilmez ve tek tıkla silinir. Ek program
  kurulmaz.
- Hiçbir söz sessizce atılmaz. Feride emin değilse dinler; başkasının sözü sayarsa ekranda "Başka biri konuştu, yok saydım"
  yazar ve tek tıkla gönderebilirsiniz. Sizi art arda tanıyamazsa bu özelliği kendisi duraklatır ve söyler.
- Aynı mikrofona konuşan 100 gerçek kişinin sesiyle ölçüldü (yakından, uzaktan ve televizyon açıkken): sizin sözünüz yüz
  sözde birden az yok sayılıyor, başkasının sözü yüz sözde seksenden çok yakalanıyor. Bir iki sözcüklük sözden kimin
  konuştuğu zor anlaşılır; Feride onu daha sık dinler.
- "Dur" ve "sus" kimden gelirse gelsin çalışır. İzin sorusuna verilen "evet" ise yalnızca sizin sesinizden sayılır; emin
  değilse yeniden sorar.
- Sesle açılıp kapanır: "yalnızca beni dinle", "herkesi dinle".

**Başkasıyla konuştuğunuzu anlama**

- Sesinizi tanıttıysanız Feride odadaki birine söylediklerinizi ("Anne, yemek hazır mı?") üstüne alınmaz ve susar. Sözün
  içeriğine, adının geçip geçmediğine ve konuşmanın akışına bakar. Emin değilse yanıt verir; "sana söylüyorum" derseniz son
  sözünüzü yanıtlar. Sesi sizinkine benzediği için ayırt edilemeyen birinin sözüne de böyle bakar.

**Sözünüzü yarıda kesmeme**

- Cümlenin ortasında düşünmek için durduğunuzda Feride artık yanıta başlamıyor: söylediğinizin bitip bitmediğine metinden
  bakıyor, cümle yarımsa ("ve", "ama", "çünkü", "bana bir…") sizi bekliyor. Bitmiş cümlede eskisi kadar çabuk yanıt veriyor.
- Feride yanıta hazırlanırken ya da yanıta tam başlarken sözünüzü sürdürürseniz iki parça tek mesaj oluyor; ilk parçaya
  verilen yarım yanıt sohbette kalmıyor.

**Gürültüde ve oyun oynarken daha hızlı**

- Anlaşılmayan bir ses (gürültü, uzaktaki konuşma) işlemcide altı kez baştan çözülüyordu: üç saniyelik kayıt 40 saniye
  sürebiliyor, o sırada söylediğiniz de bekliyordu. Artık en çok iki kez çözülüyor.
- Bir sesin konuşma olup olmadığına artık yazıya çevrilmeden bakılıyor. Konuşmaya benzemeyen sesler (tıkırtı, uğultu, oyun
  seslerinin bir bölümü) konuşma tanımayı hiç meşgul etmiyor. Belirsiz sesler Feride'nin sözünü kesmiyor, izin sayılmıyor ve
  sizin sözünüzden sonraya kalıyor. Kısık sesle söyledikleriniz de böyle duyulur; sessizce atılmaz.
- Oyunda ve filmde konuşulan İngilizcenin yaklaşık yedide biri Türkçe bir söz gibi yazılıyordu; "yes" her seferinde "Evet."
  oluyordu. İlk sözün, uzun bir sessizlikten sonra gelen sözün ve yabancı bir konuşma duyulduktan sonra on dakika boyunca her
  sözün gerçekten Türkçe olup olmadığına bakılıyor. İzin sorusuna verilen yanıtta ise buna her zaman bakılıyor: kuşkulu bir
  "evet" gürültüden ayrılıp bir kez daha dinleniyor, yine emin olunamazsa izin sayılmıyor ve soru yineleniyor.
- Televizyon açıkken ya da arkada başkaları konuşurken söylediğiniz düzgün sözlerin yaklaşık altıda biri "Türkçe değil"
  sanılıp iletilmeyebiliyordu; düzeltildi. Sesinizi tanıttıysanız, tanınan sesinizle söylediğiniz cümle ortam sesi sayılmıyor.
- Kalabalık uğultusundan uydurulan sözler, ortam yeni gürültülenmişken de eleniyor. Ortamdan geldiği düşünülen son söz
  ekranda durur; sizinse tek tıkla gönderirsiniz. Feride kuşkuda kalıp elediyse bir dakika içinde yinelemeniz de yeter.
- Konuşma tanıma meşgulken söyledikleriniz tek tek değil, sırası gelince bir arada yazıya dökülüyor. İzin sorusuna verdiğiniz
  yanıt hiçbir sözle birleştirilmiyor.
- Feride konuşurken araya girip söylediğiniz kısa söz ("yok, gerek kalmadı", "evet, izin veriyorum") onun yankısı sanılıp
  atılabiliyordu; artık yerine ulaşıyor. Sorusu biter bitmez verdiğiniz kısa yanıt da yankı sanılmıyor.
- Oyun, kalabalık ya da müzik sesi sürerken söylenen "dur" ve "sus" çoğu kez duyulmuyordu: ortam susmadığı için sözün
  bittiği anlaşılmıyordu. Artık söz, arkasındaki sesten ayrılıyor; Feride'nin kendi sesi hoparlörden mikrofona kaçarken de
  daha iyi duyuluyor. "Dur bir dakika" da, Feride'nin cümlesinde "bir" geçti diye onun yankısı sanılmıyor.
- Oyun sesleri Feride'nin sözünü iki kez boş yere kestikten sonra söyledikleriniz o yanıt bitene kadar duyulmuyordu. Artık
  Feride böyle durumda susmuyor, sesini kısıp dinliyor; siz konuştuysanız susup yanıtlıyor. Kısık sesle de araya
  girebiliyorsunuz.
- Sesi yarım saniyeden uzun gecikmeyle veren hoparlörlerde de Feride kendi son sözcüğünü mesaj ya da izin saymıyor.
- Gürültü yarıda kesse de izin sorusu en çok üç kez sesli yineleniyor.
- "Bugün günlerden ne?" sorusu "Bugün günlerde anne." diye yazılıyordu; düzeltildi.
- Söylediklerinizin bir bölümü mesaja tırnak içinde yazılıyordu; artık tırnaksız yazılıyor.

## v5.4.37 beta — Feride gürültüye ve kendi sesine yanıt vermiyor, oyun açıkken sesli sohbet gecikmiyor

**Sesli sohbet**

- Önceki sürümde ortamdaki sesler "Altyazı M." ya da "Hayır. Hayır. Hayır." gibi sizin söylemediğiniz mesajlara dönüşüyor,
  Feride de bunlara yanıt veriyordu. Bulunan nedenler giderildi:
  - Konuşma tanımaya verilen ipucu metni: gürültüyü o metne benzeterek yazıyordu. Sohbette artık ipucu verilmiyor.
  - Konuşma tanıma, kalabalık uğultusundan ipucu olmadan da ara sıra "Şarkı söylüyor." gibi Türkçe cümleler uyduruyordu.
    Söz yakından ve net değilse ya da ortam gürültülüyse artık kayıtta gerçekten Türkçe konuşuluyor mu diye de bakılıyor.
    Denemelerde 276 oyun sesinin 14'ü mesaj oluyordu; yeni haliyle dinletilen 184 sesin hiçbiri olmadı.
  - Sesi geç veren hoparlörlerde (Bluetooth, televizyon) Feride kendi son sözcüğünü duyup yanıtlıyor, "Tamam." "Tamam." diye
    kendi kendine konuşmayı sürdürebiliyordu. Artık kendi sesinin sonunu tanıyor.
- İzin sorusuna verilen yanıtı anlayamazsa ya da "evet" dediğinizden emin olamazsa Feride soruyu yineliyor, sessizce
  beklemiyor. Yakından söylenen İngilizce bir "yep" gibi Türkçe olmadığı anlaşılan sözler de tek başına izin sayılmıyor.
  Ortamda konuşma sürse de soruyu durmadan yinelemiyor; ekrandaki soru yanıtlanana kadar duruyor.
- "Dur", "sus", "iptal" gibi kısa komutlar yine tanınıyor: yazılan söz bunlardan birine çok yakınsa ya da Feride'nin sözünü
  kesen kısa ses boş çıktıysa kayıt bir kez daha, yalnızca komut aranarak dinleniyor. Feride konuşurken söylediğiniz "dur",
  konuşma tanıma o sırada başka bir sesle meşgulse artık atılmıyor, sırasını bekliyor. "Feride dur", "dur artık", "sus
  Feride" gibi söyleyişler de hemen uygulanıyor; önceden modele mesaj olarak gidiyordu.
- Oyundaki ve videodaki kişilerin İngilizce konuşmalarının çoğu artık mesaj olmuyor. Şarkı ve film adları ile Türkçe söz
  geçen cümleler elenmiyor. Mikrofon düğmesiyle yazdırdığınız ve Telegram'dan gönderdiğiniz sesli mesajlarda böyle bir
  eleme yok.
- Gülme, esneme ve "aaah", "hımm" gibi sesler ile gürültüden uydurulan video vedaları ("Allah'a emanet olun", "beğenmeyi
  unutmayın") mesaj olmuyor.
- Sürekli gelen seste Feride "seni duydum ama anlayamadım" deyip durmuyor. Bunu yalnızca konuşmanız beklenirken ve bir kez
  sesli söylüyor; öbür durumlarda ekranda yazıyor.
- Oyun gibi ekran kartını dolduran bir program açıkken sesler sırada birikiyor, söylediğiniz söz bir dakikadan uzun süre
  bekleyebiliyordu. Artık birikmiyor: ekran kartı ve işlemci yarışıyor, önce bitiren kullanılıyor. Boş bellek azsa
  işlemci için ikinci bir konuşma modeli yüklenmiyor.
- Bilinen eksik: dil denetimi yapay Türkçe seslerle denendi. Çok gürültülü bir ortamda ya da uzaktan söylenen sözler, özellikle
  tek sözcükler ("tamam", "peki"), ortam sesi sanılabilir. Feride bunu ekranda yazar; biraz daha yakından yineleyin.
- Bilinen eksik: televizyondan ya da odadaki başka birinden gelen **Türkçe** konuşma hâlâ sizin sözünüz sanılabilir.
  Sessizlikten sonra başlayan net bir İngilizce cümle de ara sıra mesaj olabilir. Bunun için Feride'ye sesinizi
  tanıtabileceğiniz bir özellik hazırlanıyor. O zamana kadar canlı sohbeti kapalı tutup "Hey Feride" ile açabilirsiniz:
  beklerken duyduğu sesler mesaj olmaz.
- Bilinen eksik: hoparlörün sesi mikrofona çok karışıyorsa Feride konuşurken söylediğiniz "dur" kaçabilir. Küreye tıklamak ve
  Boşluk tuşu onu her zaman susturur.

## v5.4.36 beta — Sesli sohbet duyuyor ve bekletmiyor, sohbet geçmişi saniyeler içinde hazır

**Sesli sohbet**

- Feride söyleneni duymuyor ya da yanıtsız bırakıyordu. Bulunan nedenler giderildi:
  - Konuşma tanıma programının yerine konmuş bir ses süzgeci sözlerin çoğunu atıyor ve belleği dolduruyordu. FerIDE
    Windows'ta artık yalnızca kendi özgün programını çalıştırıyor; yerine konan dosyayı silmiyor.
  - Söz yazıya çevrilirken söylenenler kayboluyordu. Mikrofon artık o sırada da dinliyor.
  - Çöken bir ses motoru FerIDE yeniden açılana kadar kapalı kalıyordu. Artık kendiliğinden yeniden açılıyor.
  - Feride konuşurken söylenen kısa "dur" ve "sus" duyulmuyordu. Artık duyuluyor ve yaklaşık yarım saniyede susuyor.
  - "Evet", "dur", "iptal" gibi tek sözcükler gürültü sanılıp sessizce atılabiliyordu. Denemelerde kayıp yakından
    söylenince %3'ten sıfıra, kısık sesle söylenince %17'den %6'ya indi.
  - Onay sorusuna "evet" ya da "hayır" dendikten sonra işin sonucu seslendirilmiyordu.
- Canlı sohbet açılır açılmaz konuşabilirsiniz: ses motorları yüklenirken söylediğiniz ilk söz de yanıtlanıyor.
- Uzun sessizlik yok: internette arama gibi işlerde başlarken, 20 saniye sonra ve iş daha da uzarsa kısa bilgi veriyor.
- Bir gürültü sözünü kestiyse Feride kaldığı cümleden sürdürüyor. Hoparlörden gelen kendi sesini sizin sözünüz sanmıyor.
- Duyduğu ama anlayamadığı sözü bildiriyor: ekranda hemen, art arda olursa sesli.
- Klavye, kapı ve kâğıt sesinden uydurulan "İzlediğiniz için teşekkür ederim." gibi cümleler sizin sözünüz sanılıp
  Feride'ye gönderilmiyor.
- İzin yalnızca açık bir "evet"le veriliyor; "tamam ama önce…" ya da "olur mu?" izin sayılmıyor, yeniden soruluyor.
  Konuşma tanımaya verilen ipuçlarında "evet" geçmiyor; böylece bir gürültü izin sanılmıyor.
- Ekran kartı modelle meşgulken konuşma tanıma işlemciye geçiyor; üst üste binen çeviriler birbirini yavaşlatmıyor.
- "Hey Feride" açıkken mikrofon bağlantısı koparsa (uyku, kulaklık) dinleme kendiliğinden yeniden başlıyor.

**Sohbet geçmişi**

- Her yeni sohbetin başında modele okutulan sabit metin kısaldı (59 MCP aracı bağlıyken yaklaşık 20.200 token'dan
  7.050'ye) ve yalnızca bir kez okunuyor. Sonraki sohbetler ve FerIDE'nin sonraki açılışları onu diskten hazır alıyor.
- Modelin okuduğu sohbet diskte saklanıyor. Başka bir sohbete geçip dönünce, araya başka bir iş girince, bağlam
  büyütülünce ya da FerIDE kapanıp açılınca geçmiş baştan okunmuyor. Denemede uzun bir sohbet, FerIDE yeniden açılıp
  model yüklendikten sonra 3,5 saniyede yanıt vermeye başladı; önceden dakikalar sürebiliyordu.
- Okunmuş hali saklı olmayan çok uzun sohbetlerde (ör. önceki sürümlerden kalanlar) eski kısım baştan okunmuyor; yerine
  modele kısa bir dökümü veriliyor. Yazışmanın tamamı ekranda ve diskte duruyor, Feride gerekince içinde arıyor.
- Yeni bir gün, eklenen bir skill ya da değişen proje talimatı artık bütün geçmişi baştan okutmuyor; sıradaki mesajla
  bildiriliyor.
- Model yüklenince, canlı sohbet açılınca ve siz yazmaya başlayınca sohbet önceden hazırlanıyor.
- Sesli sohbetten sonra başka bir sohbete yazdığınız mesaj artık 45 saniye beklemiyor.
- Uzun sohbetler ekranda parça parça açılıyor ve her yanıttan sonra baştan çizilmiyor. Önceden büyük sohbetlerde ekran
  donuyor, o sırada mikrofon da duymuyordu.

**Güvenlik**

- Model ve ses sunucuları her açılışta değişen gizli bir anahtar istiyor. Bu bilgisayardaki başka programlar ya da açık
  bir web sayfası onları kullanamıyor.
- Ajan FerIDE'nin kendi program ve ayar dosyalarını hiçbir modda değiştiremiyor. Okuyabiliyor, çalıştırabiliyor ve
  çalışma klasöründeki bir kopyayla deneme yapabiliyor.
- Kullanıcı klasörünün tamamını silen komutlar hiçbir modda çalışmıyor.
- MCP araçlarına verilen dosya yolları da parola ve anahtar dosyası kurallarına uyuyor.

**Kararlılık**

- Ayar dosyasındaki tek bir bozuk değer artık bütün ayarları sıfırlamıyor.
- Yarım kalmış bir satır (elektrik kesintisi, çökme) sohbetin ardından gelen mesajı da götürmüyor.
- Kapanan MCP sunucusu gerekince yeniden başlatılıyor.
- Büyük klasörlerde arama "durdur" deyince hemen bitiyor, en çok 60 saniye sürüyor.
- Arama sitesi robot denetimi gösterdiğinde Feride yedek aramayı kullanıyor. O da sonuç vermezse bunu açıkça söylüyor ve
  ilgili siteyi doğrudan açmayı deniyor.
- FerIDE kapanırken pencere hemen kayboluyor, sohbetin saklanması arkada bitiyor. Bu sırada yeniden açarsanız bekliyor.
- Büyük fotoğraflar eklenirken küçültülüyor. Aynı saniyede silinen aynı adlı dosyalar çöpte birbirini ezmiyor.

**Geliştirme**

- `kv`: `Keeper` llama-server'ın `/slots` kaydetme/yükleme uçlarıyla iki tür durum saklar: istemin ortak başı (`temel-*`)
  ve sohbetler (`s-*`). `Trail` hangi durumun hangi isteğe yaradığını söyler. Her sorunda metin baştan okunur.
- `agent::prompt`: istem bölümlerden kurulur (`Prompt { fixed, own }`), sohbet boyunca değişmez (`Kept`, `prompt.json`);
  değişiklikler mesajdaki `info` alanıyla `[FerIDE bilgisi]` olarak gider. `context::shorten`: modele danışmadan kısaltma.
- `mcp::specs`: tanımları uzun olan MCP araçları tek bir `mcp` aracıyla sunulur; `McpManager::resolve` çağrıyı asıl araca
  çevirir, izin ve ekran asıl aracı görür.
- `llama`: `LLAMA_API_KEY`, `--cors-origins localhost`, `--slot-save-path`. `voice`: `genuine_server`, `Purpose`,
  `watch_exit`, kısa kayıtlarda ayrı ipucu. `deps`: değiştirilmiş konuşma sunucusunun yerine özgünü indirilir.
- `voice::clean_transcript`: uydurma cümleler aksansız, küçük harfli ve bütün cümle olarak karşılaştırılıyor ("İ" ile
  başlayanlar kaçıyordu, "altyazı ekle" gibi gerçek sözler ise eksiliyordu). `live.js`: `VOICED`, `SOFT`, `MIN_SPEECH_MS`.
- `permissions::changes_own_files`; `tools`: ağ ve MCP çağrıları iptal edilebilir, dosya taramaları ayrı iş parçacığında.
- `sessions::page`, `chat.load {last, before}`, `chat.info`, `chat.image`; `voice.released`.
- `util::write_durable`, `Settings::salvage`.
- Her onay sorusu ve yanıtın geldiği yer (ekran, ses, Telegram) günlüğe yazılıyor (`answer_approval`).
- `FERIDE_TEST_WINDOW=offscreen` gerçekten ekran dışında açıyor; önceden deneme penceresi ekranda görünüyordu.
- `scripts/voicecmd_test.mjs`: onay yanıtları, yankı ve uzatılmış "duuur" için yeni denemeler.

## v5.4.35 beta — YouTube'da video açma ve "Tam otonom" modunda izin sorulmaması

**Tarayıcıda video ve sayfa açma**

- Feride YouTube'da arıyor ama videoyu açmıyordu. Nedeni bulundu: YouTube'un sayfa düzeninde sayfanın ölçüleri sıfır
  görünüyor; FerIDE bu yüzden sayfayı boş sanıyor, ajan tıklayacağı videoları göremiyordu. Artık sonuçları okuyor, doğru
  videoya tıklıyor ve video FerIDE'nin Tarayıcı panelinde oynuyor. Aynı düzeni kullanan başka siteler de düzeldi.
- Videoya tıkladıktan sonra yeni sayfanın gelmesi bekleniyor. Önceden ajan bazen eski sayfanın başlığını görüyordu.
- Video açılınca Tarayıcı panelinin adres çubuğunda eski adres kalıyordu; düzeltildi.
- Ajan "açtım" demeden önce sayfanın başlığına ve adresine bakıyor.

**"Tam otonom" modu artık izin sormuyor**

- Bilgisayarı kullanma, gönderme, silme, paylaşma, indirme, abone olma ve zamanlanmış görev ekleme sorulmadan yapılıyor.
  Telegram'dan verdiğiniz görevler de onay beklemiyor.
- Yalnızca şunlar yine sorulur: para harcatan işlemler (ödeme, satın alma, rezervasyon, bağış, para gönderme), banka,
  ödeme, kripto ve bahis sitelerindeki onay düğmeleri, hesap silme, kimlik ve pasaport numarası girişi, parola ve anahtar
  dosyaları, sistem klasörlerine yazma ve ev ağınızdaki ya da bu bilgisayardaki adresler.
- Şifre, kart numarası ve doğrulama kodunu ajan hiçbir modda yazmaz.
- Öbür izin modlarında (Plan, Sor, Düzenlemelere izin ver) izinler eskisi gibi soruluyor.
- Odaktaki "Satın al" gibi bir düğmeye Enter ya da Boşluk ile basmak da artık soruluyor.

**Kendi tarayıcınıza dokunulmuyor**

- Ajan web sitelerindeki işleri FerIDE'nin kendi tarayıcısında yapıyor. Chrome, Edge gibi kendi tarayıcınızda işlem
  yapmaya kalkarsa durdurulup kendi tarayıcısına yönlendiriliyor; özellikle isterseniz sizinkini de kullanabilir.

**Geliştirme**

- `page.js`: görünür alan dışı denetimi `html`/`body` için yapılmıyor, sıfır yükseklikli kapsayıcılar atlanmıyor;
  sonuç yine boşsa ve sayfada metin varsa ölçülere bakmadan yeniden taranıyor (`loose`).
- `browser::settle`: belge aynı kalıp adres değiştiyse (tek sayfalı site) DOM'un durulması daha uzun bekleniyor.
- `webhost`: adres WebView2'nin `SourceChanged` olayından izleniyor.
- `safety`: `costly_label`, `costly_click`, `costly_key`, `money_site`. `agent::full_auto`. `computer`: `must_ask`,
  `own_browser`.
- Canlı tarayıcı testine YouTube benzeri sayfalar eklendi (sıfır yükseklikli gövde, yanıltıcı ölçüler, tek sayfalı
  site, video). Birbirinin geçici dosyasını silebilen iki kurulum testi artık sırayla çalışıyor.

## v5.4.34 beta — Qwen4 desteği ve Windows bellek sınırına karşı koruma

**Qwen4 35B-A3B artık açılıyor**

- FerIDE, kendi llama.cpp klasöründe kullandığından daha yeni bir sürüm bulursa açılışta ona geçiyor (bu bilgisayarda
  b12478 → b13269). Qwen4'ün kelime bölücüsü ("qwen4") yalnızca yeni sürümde var; eski sürümde model açılamıyordu.
  Yeni sürüm yalnızca çalışıyorsa ve ekran kartını görüyorsa kullanılıyor.
- Qwen4'ün 58 GiB'lık ağırlığının 20 GiB'ı, her kelimede yalnızca birkaç satırına bakılan büyük bir gömme tablosu
  (katman başına kelime gömmeleri). FerIDE artık bu tabloyu ekran kartına yüklenecekler arasında saymıyor ve dosyadan
  okunur bırakıyor (bellek eşleme). Önceki sürüm dosyayı belleğe okuyacaktı: 20 GiB RAM'e sığmaz, bilgisayar donardı.
  Qwen4 ekran kartında ~41 GiB yer tutuyor.
- Denendi (llama.cpp b13269, Vulkan): yanıtlar doğru, düşünme sınırı uygulanıyor. Qwen4'ün kendi MTP katmanı da
  çalışıyor: taslakların ~%79'u kabul edildi.
- Ana model Gemma 4 26B-A4B de yeni sürümde sorunsuz: Türkçe yanıt, resim tanıma ve düşünmeyi kapatma doğru. Gemma 4
  12B ile Huihui-Qwen3.8-27B + MTP eski sürüm kadar hızlı.

**Windows'un sanal bellek sınırına karşı koruma**

- Windows, ekran kartına yüklenen modelleri de sanal bellekten (RAM + sayfa dosyası) düşüyor. Bu bilgisayarda
  bunun pratik sınırı ~94 GB. FerIDE artık sayfa dosyasının daha ne kadar büyüyebileceğini de hesaba katıyor: en
  çok RAM'in 2 katı, diskte en az 20 GiB boş yer bırakarak.
- Uzman model ana modelin yanına sığmıyorsa ana model geçici olarak kapatılıyor, uzman öyle açılıyor. İş bitince ana
  model geri yükleniyor. Önceden Gemma 26B açıkken Huihui Q8 uzman yanına yüklenince bu sınır aşılıyordu. O zaman
  model ya da başka uygulamalar çökebiliyordu. Ana model başka bir işle meşgulken sığmayan uzman hiç açılmıyor;
  orkestratör işi kendisi yapıyor.
- Sınırı aşacak bir model açılmıyor; nedeni Türkçe açıklanıyor. Sınıra çok yakınsa uyarı çıkıyor.
- Büyük MoE modellerde sınır yetmezse ilk katmanların uzmanları otomatik olarak RAM'de, dosyadan eşlenmiş olarak
  tutuluyor; gerisi ekran kartında kalıyor. Model yine açılıyor, yalnızca biraz yavaş çalışıyor.

**Geliştirme**

- `hardware`: `commit_growable_bytes` (kayıt defterindeki `PagingFiles` + diskteki boş yer), `pagefile_growth`,
  `parse_paging_files`.
- `planner`: `LaunchPlan.commit_bytes` ve `commit_short`. `fit_commit`: yumuşak sınır = boş taahhüt + büyüme payı −
  6 GiB; sert sınır aşılırsa plan engellenir. MoE'de `--n-cpu-moe N --load-mode mmap --no-repack --no-host` ile yeni
  `moe-partial` yerleşimi.
- `gguf`: `host_bytes` (`per_layer_token_embd.weight`). `dense_bytes` bunu düşüyor. Büyük tabloda `--load-mode mmap
  --no-host` veriliyor; llama.cpp'nin varsayılanı Vulkan'da dosyayı eşlemiyor, belleğe okuyor.
- `deps`: `adopt_newest_llama`. Açılışta, model başlatılmadan önce, aynı arka uçtaki daha yeni ve çalışan derlemeye
  geçer. Yeni derlemenin `--version` ve `--list-devices` komutlarına 30 sn süre tanınır. Çalışmayan derleme bir daha
  denenmez.
- `core`: uzman planında `commit_short` varsa ana model kapatılıyor; ana model meşgulse uzman açılmıyor.
- 207 çekirdek testi geçiyor.

## v5.4.33 beta — Orkestratör ve uzman model, düşünce seviyesi, MTP ile hızlanma, canlı sohbet düzeltmeleri

**Orkestratör ve uzman model**

- FerIDE artık iki modeli birlikte kullanabiliyor. Hızlı ana model (orkestratör) günlük sohbeti, toplantı ve karar
  notlarını, kararları yapılacaklar listesine dökmeyi, kod mimarisini, hızlı yazılım işlerini ve yönlendirmeyi
  yapıyor. Derin kod mühendisliği (karmaşık hata ayıklama, zor algoritma, büyük ve riskli değişiklik), yüksek
  doğruluk isteyen hesaplama ve matematik, bilimsel analiz ve siber güvenlik gibi zor işleri yeni `uzmana_danis`
  aracıyla uzman modele veriyor. Uzman işi ayrı bir bağlamda yapıyor (dosya okuyup
  düzenleyebiliyor, komut çalıştırabiliyor) ve rapor döndürüyor; orkestratör sonucu size kendi sözleriyle aktarıyor.
- Uzman yalnızca gerekince yükleniyor ve boşta kalınca kapanıyor (varsayılan 10 dakika). Ana modelin yanına
  sığıyorsa ikisi birlikte açık kalıyor. Sığmıyorsa ana model, uzman çalışırken geçici olarak kapatılıyor ve iş
  bitince yeniden yükleniyor.
- Otomatik seçim: ana model hızlı bir MoE model ise (ör. Qwen4-35B-A3B, Gemma 4 26B-A4B), diskteki büyük yoğun
  modellerden uzman seçiliyor. Önce kendi hızlandırma katmanı olanlara, sonra büyüklüğe bakılıyor; bu bilgisayarda
  Huihui-Qwen3.8-27B Q8 seçiliyor. Ana model zaten büyük yoğun bir modelse uzman kullanılmıyor.
- Ana model yoğun bir modelse ve diskte hızlı bir MoE model varsa FerIDE bu düzeni bir kez öneriyor ("Evet, kullan").
- Ayarlar > Model: orkestratör, uzman model (Otomatik / Kapalı / seçilen model), uzmanın düşünce seviyesi, uzmanın
  boşta kapanma süresi ve uzmanın durumu. Uzman yüklüyken durum çubuğunda "Uzman hazır" yazıyor.
- Uzman sohbeti görmüyor; orkestratör işi ona tek başına anlaşılır biçimde yazıyor. Uzman yüklenemezse orkestratör
  işi kendisi yapıyor.
- Ajan, ana modelin sunucusu gibi uzman modelin sunucusunu da kapatamıyor.

**Düşünce seviyesi (aç/kapa yerine)**

- Mesaj kutusunun altındaki "Düşünme" anahtarının yerine düşünce seviyesi seçiliyor: En az (düşünmeden), Düşük,
  Orta, Yüksek, Çok yüksek, En yüksek. Seviyeler yaklaşık şu kadar düşünüyor: Düşük 1 bin, Orta 4 bin, Yüksek 8 bin,
  Çok yüksek 16 bin token, En yüksek sınırsız.
- Ayarlar > Model'de düşünme bütçesi de seçilebiliyor: Otomatik (seviyeye göre), Sınırsız, 1.000, 5.000 ya da
  10.000 token.
- Mesajda istenince yalnızca o yanıt için düşünme süresi değişiyor: "hızlı cevap ver" az, "derin düşün" ya da
  "dikkatlice düşün" çok, "maksimum doğruluk" sınırsız düşündürüyor. "Derin düşünmene gerek yok" gibi olumsuz
  cümleler derin düşünme isteği sayılmıyor.
- Canlı sesli sohbette model, ayrıca istenmedikçe en fazla 1 bin token düşünüyor; sesli yanıt gecikmiyor.
- Düşünme sınırı değişince sohbet yeniden işlenmiyor: model aynı talimatı alıyor, yalnızca düşünme süresi
  değişiyor. Şablonu destekleyen modellerde (ör. Qwen3.8) seviye şablona da bildiriliyor. Seviyeyi değiştirmek
  sohbeti bir kez yeniden işletebilir.
- Yeni sesli komutlar: "düşünce seviyesini yüksek yap", "düşünce seviyesini artır" ve "düşünce seviyesini düşür".
  "Düşünmeyi aç" Orta'ya çıkarıyor, "düşünmeyi kapat" En az yapıyor.
- Eski "Düşünme" ayarı korunuyor: bir seviye seçilene kadar açıksa En yüksek, kapalıysa En az sayılıyor.

**Hızlandırma: MTP (çok token tahmini)**

- Kendi tahmin katmanını taşıyan modeller (ör. Qwen 3.5 ve sonrası, Huihui-Qwen3.8-27B) bu katmanla çalışıyor:
  model sonraki birkaç kelimeyi önceden tahmin edip tek adımda doğruluyor. Ek indirme gerekmiyor, yanıtlar
  değişmiyor, yaklaşık 2,5 GB ek bellek kullanılıyor. Bu bilgisayarda ölçülen hızlar (saniyede token):
  - Huihui-Qwen3.8-27B Q4: 11-12'den 16,5-25'e.
  - Huihui-Qwen3.8-27B Q8: 6'dan 8,5-10'a.
- Ayarlar > Model > Hızlandırma: Otomatik ya da Kapalı. Model MTP ile açılamazsa FerIDE onu MTP'siz yeniden
  başlatıyor. Model Merkezi'nin planı MTP'nin belleğini de hesaba katıyor.
- Ayrı, küçük bir "taslak model" ile hızlandırma denendi ve eklenmedi:
  - Gemma 4 31B, Gemma 4 12B taslakla saniyede 11 yerine 7,6-8,2 token üretti (daha yavaş, 13,5 GB fazla bellek).
  - Qwen modelleri Gemma taslağıyla hiç çalışmıyor (sözcük dağarcıkları farklı).

**Açılamayan model için yanlış "dosya bozuk" uyarısı düzeltildi**

- Kurulu llama.cpp'nin tanımadığı yeni bir model (ör. Qwen4-35B-A3B, "unknown pre-tokenizer type: 'qwen4'")
  açılamayınca FerIDE "dosya eksik inmiş, bozuk" diyordu, oysa dosya sağlamdı. Artık "Model dosyası sağlam:
  silmeyin. Ayarlar > Kurulum'dan llama.cpp'yi güncelleyin" diyor. Tanınmayan model mimarisinde de aynısı geçerli.

**Sohbette ses düğmeleri**

- Her yanıtın altında bir hoparlör düğmesi var: yanıtı Türkçe sesli okuyor, okurken basınca susuyor. Mesaj
  kutusundaki mikrofon düğmesi önceden de vardı.

**Canlı sohbeti sesle kapatma**

- "Kapat", "canlı oturum modunu kapat", "sesli sohbeti kapatır mısın", "canlı moddan çık", "sesli sohbeti bitir",
  "bu kadar yeter", "görüşürüz" gibi sözlerle canlı sohbet kapanıyor: Feride "Görüşürüz." deyip yeniden "Hey Feride"
  beklemesine dönüyor. Eskiden "canlı oturum modunu kapat" modele gidiyor, model de kapatamadığı hâlde
  "kapatıyorum" diyordu.
- Konuşma tanıma küçük duyma hataları yapsa da kapatma anlaşılıyor ("İkânlı oturu modunu kapat" gibi). "Tarayıcıyı
  kapat", "dosyayı kapat", "oyunu kapat" gibi istekler eskisi gibi ajana gidiyor.
- Feride düşünürken ya da bir görev sürerken de kapatılabiliyor; kapandıktan sonra gelen yanıt sesli okunmuyor,
  sohbette yazılı olarak duruyor.
- Model artık canlı sohbeti kapattığını söylemiyor; kapatmak isteyene "kapat" ya da "görüşürüz" demesini öneriyor.

**Yanıt gecikince haber verme**

- Yanıt 5 saniyeden uzun sürerse Feride sessiz kalmıyor, "Bir saniye, düşünüyorum." diyor. Uzun bir sohbet geçmişi
  işleniyorsa ne kadar süreceğini söylüyor ("Sohbet geçmişini hazırlıyorum, yaklaşık 2 dakika sürecek."); model
  yükleniyorsa "Model yükleniyor, biraz sürecek." diyor.
- Canlı sohbet ekranında ilerleme görünüyor: "Sohbet geçmişi hazırlanıyor: %40, ~1 dk 10 sn kaldı".
- Model değiştirildikten ya da yeniden yüklendikten sonra, canlı sohbet son 15 dakikada kullanıldıysa sohbet geçmişi
  hemen önceden işleniyor; ilk sesli soruda bekleme kısalıyor.

**Sesli ve yazılı mesajlar arasında geçince uzun bekleme giderildi**

- Sesli bir mesajdan sonra yazınca (ya da tersi) Feride'nin sistem talimatı değişiyordu; yerel model bu yüzden
  sohbetin büyük kısmını baştan işliyordu. Büyük bir modelde (ör. 27B, Q8) bu her geçişte 1-1,5 dakika sürüyordu.
  Artık talimat sesli ve yazılı turlarda aynı; sesli mesajlar modele "[sesli]" işaretiyle gidiyor.
- Görev sürerken söylenen ya da yazılan ek talimatlar sonraki turlarda da modele aynı biçimde gidiyor; sohbet o
  noktadan sonra yeniden işlenmiyor. Yanıtsız kalan bir turdan sonraki mesaj için de aynısı geçerli.
- Sohbet sürerken hafızaya kaydedilen yeni bilgiler o sohbetin talimatını değiştirmiyor (değiştirseydi sohbetin
  tamamı yeniden işlenirdi); yeni sohbetlerde geçerli oluyor. Söylenenler zaten o sohbetin içinde.
- Bu sürüme geçtikten sonra eski bir sohbette ilk yanıt, talimat değiştiği için bir kez uzun sürebilir.

**Sesle model değiştirme**

- Model adındaki sayılar sözle söylenince de anlaşılıyor: "Gemma yirmi altı modeline geç", "Gemma otuz bir modeline
  geç" (eskiden yanlış modeli seçebiliyordu). Aynı modelin birden çok sürümü varsa daha kaliteli olanı (ör. Q8)
  seçiliyor.

**Model başka bir işle meşgulken sesli soru**

- Yerel model aynı anda tek bir istek işliyor. Başka bir sohbette uzun bir iş sürerken sorulan sesli soru eskiden
  sessizce sırada bekliyordu: Feride soruyu anlıyor, ekranda "Düşünüyor…" yazıyor ama dakikalarca yanıt vermiyordu.
  Artık hangi işin sürdüğünü ve yaklaşık ne kadar kaldığını söylüyor: "Şu an "Qwen 4'ü indir" sohbetindeki bir iş
  sürüyor, yaklaşık 2 dakika sürecek. O bitince yanıtlayacağım. Beklemek istemezsen "diğer işi durdur" de." Canlı
  sohbet ekranında da yazıyor.
- Yeni sesli komut: "diğer işi durdur" (ya da "öbür sohbeti durdur", "arkadaki işi iptal et"). Öteki sohbetlerdeki
  görevler, hazırlıklar ve Claude Code'dan gelen sorular durur; sesli soru hemen yanıtlanır.
- Canlı sohbet sürerken model ona ayrılıyor. Öteki sohbetlerdeki görevler, Telegram mesajları, zamanlanmış görevler
  ve Claude Code'dan gelen sorular, son sesli konuşmadan 45 saniye sonrasına kadar modele yeni istek göndermiyor;
  sonra kaldıkları yerden devam ediyor. Bekleyen görevin ekranında "Sesli sohbet sürüyor…" yazıyor.
- Model bir isteği işlerken bağlamı otomatik büyütmek ya da küçültmek için artık yeniden başlatılmıyor. Eskiden bağlam
  küçültülürken model yeniden başlıyor, o sırada hazırlanan iş boşa gidiyordu. Bağlam, sesli sohbet sürerken ve
  büyütülmesini gerektiren sohbet son 10 dakikada kullanıldıysa küçültülmüyor.
- Ekran kartı modelle meşgulken konuşma tanıma 50 saniyeye kadar uzayabiliyordu. Artık ekran kartı birkaç saniyede
  yanıt vermezse işlemcideki konuşma tanıma motoru devreye giriyor, önce biten kullanılıyor ve sonraki bir dakika
  konuşmalar işlemcide çevriliyor. Denemede ekran kartı meşgulken ilk cümle 60 yerine 19 saniyede, sonrakiler
  5 saniyede anlaşıldı.
- Uzun konuşmalarda canlı sohbet, sözün bitip bitmediğini anlamak için sesi daha seyrek yeniden çeviriyor; konuşma
  tanıma kendi isteklerinin arkasında beklemiyor.

**Geliştirme**

- Sesli komut testleri: `node scripts/voicecmd_test.mjs`.
- Yerel modele giden istekler izleniyor (`crates/feride-core/src/flights.rs`): otomatik bağlam değişikliği yalnızca
  süren istek yokken yapılıyor; sesli tur başka bir isteği bekliyorsa `status` olayı `busy` bilgisini taşıyor. Yeni
  RPC: `chat.stop_others`.
- Orkestratör + uzman: `Core::expert` (ikinci `LlamaManager`, olayları `expert.status` / `expert.log`),
  `Core::expert_llm`, `agent::run_expert`. Yeni RPC'ler: `expert.status`, `expert.stop`, `expert.suggest`;
  `models.list` uzman bilgisini de döndürüyor.
- Düşünme: `agent/thinking.rs` her tur için seviyeyi ve bütçeyi belirliyor. llama-server'a giden istekte
  `chat_template_kwargs.enable_thinking` gidiyor; şablon destekliyorsa `reasoning_effort` de ekleniyor.
  `thinking_budget_tokens` düşünme sınırını, `reasoning_budget_message` de bütçe dolunca yazılan cümleyi taşıyor.
  Şablonun düşünme seviyeleri ve etiketleri GGUF'tan okunuyor (`feride.reasoning_efforts`, `feride.thinking_tags`).
- MTP: llama-server `--spec-type draft-mtp`'yi destekliyorsa ve modelde MTP katmanı varsa kullanılıyor.
- Yeni ayarlar: `agent.thinking_level`, `agent.thinking_budget`, `model.speculative`, `[expert]` (`mode`, `model`,
  `level`, `idle_minutes`).

## v5.4.32 beta — "Hey Feride", Telegram'dan görev verme ve zamanlanmış görevler

**"Hey Feride"**

- Canlı sohbet kapalıyken de Feride sizi duyabiliyor: Ayarlar > Ses > "Hey Feride" ile uyandırma açıkken "Hey Feride"
  deyince hemen kısa bir sesle ve "Evet, dinliyorum", "Efendim?", "Hıhı, dinliyorum" gibi bir yanıtla dinlemeye geçiyor.
  FerIDE küçültülmüşken de çalışıyor. Bir süre konuşmazsanız kendiliğinden yeniden beklemeye dönüyor.
- Tek nefeste de söylenebiliyor: "Hey Feride, yarın sabahki toplantılarımı özetle" deyince ayrıca beklemeden işe
  koyuluyor. "Hey … Feride" diye araya duraksama girse de anlıyor.
- Müzik ya da TV açıkken de çalışıyor: uzun ve kesintisiz seste "Hey Feride" birkaç saniyede bir aranıyor.
- Sürekli uğultu (fan, klima) ve gürültü konuşma sanılmıyor: sesin insan sesine benzeyip benzemediği (perdeli
  titreşim) ölçülüyor ve gürültü konuşma tanımaya hiç gönderilmiyor. Böylece ekran kartı boşuna çalışmıyor ve
  Whisper'ın gürültüde uydurduğu sözler ("Altyazı…" gibi) modele gitmiyor.
- Gizlilik: ses bilgisayardan çıkmıyor, kaydedilmiyor; söylenenler günlük dosyalarına da yazılmıyor.

**Sesle yönetme**

- Görev sürerken konuşursanız söyledikleriniz görevi durdurmadan ajana ek talimat olarak gidiyor ("sadece büyük
  dosyalara bak" gibi). "Dur" demek görevi durduruyor.
- Ajana gitmeden hemen uygulanan sesli komutlar: "dur", "sus", "yeni sohbet", "hangi modeli kullanıyorsun", "modeller
  neler", "Gemma modeline geç", "düşünmeyi aç / kapat", "görüşürüz".
- Her yerden çağırma kısayolu: hangi uygulamada olursanız olun Ctrl+Alt+Boşluk Feride'yi dinlemeye geçiriyor;
  konuşurken basarsanız susuyor. Bu kısayol başka bir uygulamada kayıtlıysa Windows+Alt+Boşluk, o da doluysa
  Ctrl+Shift+Alt+F kullanılıyor; hangisinin çalıştığı Ayarlar > Ses'te yazıyor.
- Daha hızlı yanıt: konuşmanız biter bitmez (kısa duraksamada) yazıya çevrilmeye başlıyor.
- Gürültülü ortamda konuşmanın bittiği artık sessizliği beklemeden anlaşılıyor (eskiden müzik açıkken 30 saniye
  bekleniyordu). 30 saniye süren kesintisiz ses (müzik, TV) komut sayılmıyor.
- Feride konuşurken yalnızca insan sesi sözünü kesebiliyor; kapı, klavye gibi gürültüler kesmiyor.

**Telegram'dan görev verme**

- Telefonunuzdaki Telegram'dan Feride'ye yazarak, sesli mesajla ya da fotoğrafla görev verebiliyorsunuz. Görev
  başlayınca "⏳ Başladım…" iletisi geliyor, iş sürdükçe bu ileti güncelleniyor; bitince sonuç ve değişen dosyalar
  Telegram'a geliyor. Sohbet FerIDE'de de "Telegram" etiketiyle görünüyor.
- Onay isteyen işlemler Telegram'da "✅ İzin ver / ❌ Reddet" düğmeleriyle soruluyor.
- Görev sürerken yazdıklarınız görevi durdurmadan ek talimat olarak iletiliyor; "dur" yazmak görevi durduruyor.
  Komutlar: /yeni (yeni sohbet), /dur, /durum (ne yapıyor, kaç adım), /gorevler (zamanlanmış görevler), /yardim.
- Kurulum bir kez yapılıyor: Ayarlar > Telegram'daki adımlarla Telegram'da kendi botunuzu (BotFather) oluşturup
  anahtarını yapıştırıyor, "Eşleştir"e basıp gösterilen 6 haneli kodu botunuza gönderiyorsunuz.
- Güvenlik: bot yalnızca eşleştirdiğiniz hesapları dinliyor; başka hesaplar ve grup sohbetleri yok sayılıyor
  (eşleştirme kodu 10 dakika geçerli, en fazla 5 yanlış deneme). Telegram'dan gelen görevlerde de FerIDE'nin izin modu
  geçerli. FerIDE kapalıyken gönderilmiş (10 dakikadan eski) mesajlar sonradan çalıştırılmıyor. Bilgisayarda dışarıya
  açık bir bağlantı noktası açılmıyor; FerIDE Telegram'a kendisi bağlanıyor. Bot anahtarı şifreli saklanıyor, günlük
  dosyalarına yazılmıyor. Ajan Telegram ve zamanlanmış görev ayarlarını kendi başına değiştiremiyor. Telegram
  mesajları uçtan uca şifreli değildir; şifre gibi bilgileri yazmayın.
- Sesli mesajlar için ses paketi gerekiyor; ffmpeg kurulu olmayan bilgisayarlarda da çözülüyor.

**Zamanlanmış görevler**

- Feride'ye belirli zamanlarda kendiliğinden yapacağı işler verebiliyorsunuz: "her sabah 9'da haberleri özetle",
  "her pazartesi haftalık rapor hazırla", "yarın 14:00'te hatırlat" gibi. Her gün, haftanın seçilen günleri, her ay,
  belirli aralıklarla (en sık 5 dakikada bir) ya da bir kez.
- Ayarlar > Zamanlanmış görevler'den ekleyip düzenleyebiliyor, kapatıp açabiliyor, "Şimdi çalıştır" ile hemen
  deneyebiliyorsunuz; eklerken sonraki üç çalışma zamanı gösteriliyor. Sohbette "bunu her pazartesi yap" demek de
  yetiyor: Feride görevi eklemeden ya da değiştirmeden önce onayınızı soruyor.
- Her çalıştırma yeni bir sohbet açıyor ("Zamanlanmış" etiketiyle); bitince bildirim geliyor, isterseniz sonuç ve onay
  istekleri Telegram'a da gönderiliyor.
- Görevler FerIDE açıkken çalışıyor. O saatte FerIDE kapalıysa görev bir sonraki açılışta çalıştırılıyor; bu
  kapatılırsa görev "kaçırıldı" olarak işaretlenip bir sonraki zamanını bekliyor.

**Düzeltmeler**

- Masaüstü uygulaması her açılışta mikrofon izni soruyordu; FerIDE'nin kendi sayfası için artık sorulmuyor.
- FerIDE açıldıktan sonra pencereye hiç tıklanmamışken de sesli yanıt çalınabiliyor (pencerenin otomatik ses
  kısıtlaması FerIDE'nin kendi sayfası için kaldırıldı); "Hey Feride" yanıtı bu sayede hemen duyuluyor.
- Model sunucusu (llama.cpp) çalıştıkça bilgisayarın belleğini dolduruyordu. Sunucu, sohbetlerden geri dönüşü
  hızlandırmak için iki önbellek tutar ve ikisi de model GPU'da çalışsa bile sistem belleğinden yer:
  - sohbet geçişleri için 8 GB'a kadar istem önbelleği;
  - her adımda modelin kısa süreli belleğinin bir kopyası (kontrol noktası). Gemma 4 31B'de bir kopya ~0,45 GB;
    30 bin tokenlik bir sohbette 9 kopya (~4 GB) birikiyordu.

  FerIDE artık ikisini birlikte, model yüklendikten sonra kalan boş belleğin dörtte biriyle sınırlıyor (en çok
  4 GB, toplam belleğin en çok sekizde biri). Ajan adımları yine yalnızca yeni kısmı işliyor. Bir başka sohbetten
  sonra eski sohbete dönüş, sığdığı sürece yine anında oluyor.

## v5.4.31 beta — Döngüye girme ve takılma düzeltmeleri, Ctrl+J

**Ajan artık döngüye girip saatlerce takılmıyor**

- Model takılıp aynı şeyi tekrar tekrar yazmaya başlarsa (ör. binlerce `/` ya da aynı cümle) FerIDE bunu yazarken
  fark ediyor, yanıtı hemen kesiyor ve tekrarı önleyen ayarlarla yeniden deniyor. Eskiden yanıt uzunluk sınırına kadar
  sürüyor, ardından "devam et" ile aynı şey sonsuza dek tekrarlanıyordu. İki denemede de düzelmezse görev durup nedeni
  söyleniyor.
- Sunucu ya da izleyici başlatan komutlar (llama-server, `npm run dev`, `python -m http.server`, uvicorn, `docker
  compose up`…) 20 saniye içinde bitmezse durdurulmadan arka plana alınıyor. Eskiden ajan bu komutları ön planda
  çalıştırıp süre dolana dek bekliyor ("donuyor"), sonra aynı komutu daha uzun sürelerle (120, 300, 600… 7200 sn)
  yeniden deniyordu. Aynı komut hâlâ çalışırken yeniden çalıştırılmıyor.
- Süresi dolan komut artık durdurulmuyor, arka plana alınıyor ve o ana kadarki çıktısı ajana veriliyor (eskiden çıktı
  boş geliyor, ajan nedenini tahmin etmeye çalışıyordu). Uzun derleme ya da indirme boşa gitmiyor.
- Ajan arka plandaki bir işi `process` aracıyla bitene kadar bekleyebiliyor (sık sık sorup durmak yerine).
- Döngü denetimi güçlendi: yalnızca bekleme süresini değiştirerek aynı komutu çalıştırmak da tekrar sayılıyor; 2–4
  adımlık bir işlem dizisi (ör. sunucuyu başlat → denetle → süreçlere bak) aynı sonuçlarla üç kez tekrarlanırsa ajan
  uyarılıyor, uyarıya rağmen sürerse görev duruyor. Sonucu değişen bekleme ve deneme döngüleri (ör. indirmeyi izlemek)
  durdurulmuyor.
- Döngü nedeniyle duran bir görevden sonra "devam et" yazınca bazı model sağlayıcıları hata verebiliyordu (sohbette
  yanıtsız kalan araç çağrısı). Artık her çağrı yanıtlanıyor; eski sohbetler de kendiliğinden onarılıyor.

**Düzeltmeler**

- Ctrl+J (sohbeti tam ekran yapma) basınca mesajlar ve yazı kutusu hâlâ görünmüyordu. Asıl neden: sohbette çok uzun,
  boşluksuz bir satır (ör. modelin tekrara düşüp yazdığı binlerce `/`) tam ekran düzende sohbet alanını on binlerce
  piksel genişletiyor, mesajlar ekranın dışına kayıyordu. Düzen artık pencereye sığıyor; uzun satırlar kırılıyor.

## v5.4.30 beta — FerIDE bilgisayarı sizin gibi kullanıyor

**Bilgisayarı kullanma (Windows)**

- Yeni `computer` aracı: ajan masaüstü uygulamalarını (Not Defteri, Excel, Word, Paint, Dosya Gezgini, Ayarlar…) sizin
  gibi kullanıyor. Ekrana bakıyor (ekran görüntüsü ve etkin pencerenin düğme, alan, menü gibi öğeleri), gerçek fare
  imleciyle tıklıyor, yazıyor, kısayol tuşlarına basıyor, kaydırıyor, sürüklüyor, uygulama açıyor ve pencere değiştiriyor.
  Öğeleri Windows'un erişilebilirlik altyapısından (UI Automation) okuduğu için yalnızca görüntüye bakmaktan daha isabetli
  tıklıyor; öğesi okunamayan pencerelerde ekran görüntüsündeki konumu kullanıyor.
- Öğretme: ajan bir şeyin nerede olduğunu tıklamadan gösterebiliyor; ekranda turuncu bir daire çizip yanına açıklama yazıyor.
- Ajan çalışırken ekranın üstünde ortada ne yaptığını söyleyen küçük bir panel ve hedefi gösteren işaretler çıkıyor.
  İmleç hedefe izlenebilir bir hızla gidiyor (Ayarlar > Ajan: Dikkatli / Dengeli / Hızlı).
- Durdurmak için Esc'e iki kez basın ya da paneldeki "Durdur"a tıklayın. Fareyi ya da klavyeyi kullanırsanız ajan
  yarıda bırakıp bekliyor; bıraktığınızda ekrana yeniden bakıp devam ediyor.
- Güvenlik: her sohbette ilk kullanımda izniniz isteniyor ("Tam otonom" modunda da). Gönder, sil, satın al gibi düğmeler
  ve Ctrl+Enter / Shift+Delete her seferinde onayınıza geliyor. Ajan parola alanlarına, kart ve kimlik numarası yazmıyor;
  FerIDE'nin kendi penceresine (onay kartlarına) dokunamıyor. Plan modunda yalnızca ekrana bakabiliyor. Ekrandaki yazılar
  ajana "dış veri" olarak veriliyor. Ekran görüntüleri diske kaydedilmiyor.

**Görev sürerken yönlendirme (tüm araçlar için)**

- Ajan çalışırken yazmaya devam edebilirsiniz: yazdığınız mesaj görevi durdurmadan bir sonraki adımda ajana öncelikli
  olarak iletiliyor ("şunu değil bunu yap", "dur, önce kaydet"). Mesajınız sohbette ajanın işinin arasında görünüyor.
  Görev siz yazarken biterse mesajınız kaybolmuyor, yazı kutusuna geri konuyor.

**Güvenlik düzeltmeleri**

- Ajan gizli dosyaları onaysız okuyabiliyordu: `read_file`, `read_document`, `grep` ve tarayıcıda `file:` adresleri
  SSH anahtarlarına, bulut kimlik bilgilerine, `.env` dosyalarına ve FerIDE'nin oturum anahtarına (FerIDE'yi ve onay
  kartlarını yönetmeye yeten WebSocket jetonu) ulaşabiliyordu. Artık FerIDE'nin sır dosyası ve oturum anahtarı hiçbir
  modda okunmuyor; kimlik bilgisi klasörleri, anahtar, parola ve çerez dosyaları her modda (tam otomatikte de) soruluyor.
  Klasör aramalarında bu dosyalar atlanıyor.
- "Yalnızca okuyan komut" denetimi atlatılabiliyordu; bu komutlar onaysız ve plan modunda da çalışıyordu: satır sonu ya
  da tek `&` ile ikinci komut, PowerShell'de parantez ve `{ }` içinde komut (`ls (Remove-Item x)`, `gci | where { … }`),
  `rg --pre`, `find -fprint/-ok`, `sort -o`, `tree -o`, `uniq girdi çıktı`, `git branch -D`, `git tag -d`,
  `git remote add`. Hepsi kapatıldı.
- Kimlik bilgisi dosyalarına değen komutlar (`cat ~/.ssh/id_rsa`, `.env`, tarayıcı parola dosyaları, kayıtlı parola
  çıkarma araçları) her modda soruluyor.
- Depo ayarı ve kancaları (`.git/config`, `.git/hooks`) ve skill klasörü her modda onaya tabi: buralara yazılanlar
  sonradan sıradan bir `git status` ile ya da sonraki sohbetlerde kendiliğinden çalışabiliyordu.

**Düzeltmeler**

- Ctrl+J (sohbeti tam ekran yapma) basınca yazılar gelmiyordu: Windows masaüstü uygulamasında WebView2, Ctrl+J'yi
  kendi "İndirilenler" kısayolu olarak da işleyip klavye odağını alıyordu. Gömülü tarayıcının kendi kısayolları
  (Ctrl+J, Ctrl+P, Ctrl+F, F5, Alt+←…) FerIDE arayüzünde kapatıldı; F5 ile yenileme arayüzden yapılıyor.

## v5.4.29 beta — Claude Code ağır işi FerIDE'ye veriyor (MCP sunucusu)

**Claude Code ile birlikte çalışma**

- Yeni `feride mcp` komutu: FerIDE'yi Claude Code'a (ve başka MCP istemcilerine) araç olarak ekleyen bir MCP
  sunucusu. Claude Code planlıyor ve yönetiyor; dosya okuma, kod yazma, çeviri, özet gibi ağır işleri bilgisayarınızdaki
  yerel model yapıyor. Claude'a yalnızca kısa raporlar dönüyor, böylece Claude kullanım hakkınız daha geç doluyor.
  API anahtarı gerekmiyor. Eklemek için: `claude mcp add --scope user feride -- feride mcp` (ayrıntılar README'de).
- Üç araç:
  - `feride_gorev`: FerIDE ajanına görev verir (yeni sohbet ya da var olan sohbette yeni tur; istenirse çalışma
    klasörü). Görev kısa sürede biterse rapor, bitmezse oturum kimliği döner.
  - `feride_gorev_durum`: görevi bekler, durumunu bildirir ya da durdurur. Oturum verilmezse Claude Code'un son
    görevlerini listeler.
  - `feride_sor`: araçsız, hızlı tek soru (çeviri, özet, kısa yanıt). Verilen dosyaları FerIDE kendisi okur; Claude
    dosya okumak için kullanım hakkı harcamaz.
- Rapor bilerek kısa: ajanın son yanıtı (en çok ~300 kelime; uzun kod blokları kısaltılıyor) ve değişen dosyaların
  yalnızca yolları. Görev sürüyorsa son adımlar, yapılacaklar ve onay bekleyen işlemler. Dosya içerikleri Claude'a
  gitmiyor.
- MCP sunucusu kendi başına model çalıştırmıyor, açık FerIDE'ye bağlanıyor. FerIDE açık değilse bunu açıkça söylüyor.
- Uzun görevlerde Claude Code'a ilerleme bildirimi gidiyor: FerIDE'nin o an yaptığı adım.

**Güvenlik ve onaylar**

- FerIDE'nin izin modu aynen geçerli; MCP sunucusu hiçbir onayı veremiyor. Onay gereken bir işlem çıkınca Claude'a
  dönen raporda "ONAY BEKLENİYOR" yazıyor; onayı siz FerIDE'de veriyorsunuz.
- Claude Code'da çağrıyı durdurursanız FerIDE'deki görev de duruyor. Kimsenin izlemediği bir ajan dosyalarınızı
  değiştirmeyi sürdürmüyor.
- `feride_sor` parola ve anahtar dosyalarını (`.env`, `.ssh`, `*.pem`…) ve FerIDE'nin kendi ayar ve sır dosyalarını
  okumuyor.

**Arayüz**

- Claude Code'un başlattığı sohbetler listede "Claude Code" etiketiyle görünüyor.
- Başka bir sohbette onay gerekince ya da Claude Code bir görev verince tıklanabilir bir bildirim çıkıyor; tıklayınca
  o sohbet açılıyor.
- Ajan çalışırken sonradan açılan bir sohbette bekleyen onay kartları ve süren araç adımı görünüyor. Önceden onay
  kartı yalnızca sohbet o an açıksa çıkıyordu; başka sohbete geçip dönünce kart kayboluyor, onay verilemiyordu.

## v5.4.28 beta — Tarayıcı FerIDE'nin içinde

**Tarayıcı artık FerIDE'nin içinde (Windows)**

- Tarayıcı baştan yazıldı. Windows'ta sekmeler artık FerIDE penceresinin içinde, Tarayıcı panelinde açılan gerçek
  tarayıcı görünümleri (WebView2). Önceden ayrı bir Chrome penceresi açılıyor, panel onun görüntüsünü saniyede ~10
  kareyle yansıtıp tıklamaları iletiyordu. Şimdi sayfayı doğrudan ve akıcı kullanıyorsunuz: yazma, kaydırma,
  kopyala-yapıştır, Türkçe karakterler.
- Ajan aynı sekmeleri WebView2'nin kendi DevTools kanalıyla yönetiyor; uzaktan hata ayıklama portu açılmıyor. Sayfa
  okuma, tıklama, yazma, seçme, sekmeler, ekran görüntüsü ve güvenlik denetimlerinin tamamı aynen geçerli: şifre ve
  kart alanları, ödeme ve gönderme onayı, `chrome://` engeli.
- Hesaplarınıza Tarayıcı panelindeki sayfada doğrudan giriyorsunuz; ayrı giriş penceresi yok. Oturumlar
  `browser/webview` klasöründe kalıyor.
- Sayfanın açtığı pencereler FerIDE'de yeni sekme olarak açılıyor.
- FerIDE'nin menüleri ve pencereleri açılınca tarayıcı görünümü geçici olarak gizleniyor; görünüm onların üstünde
  kalmıyor. Panel kapalıyken de ajan sayfayı okuyup ekran görüntüsü alabiliyor.
- Ajan çalışırken başlayan indirmeler engelleniyor ve ajana bildiriliyor; tarayıcıyı siz kullanırken indirme serbest.
- Google, uygulama içi tarayıcılarda hesap girişine izin vermiyor. Google hesabı gereken işler için: Ayarlar →
  Tarayıcı → "Tarayıcı nerede açılsın" → "Ayrı pencerede (Chrome / Edge / Brave)". macOS ve Linux'ta tarayıcı yine
  ayrı pencerede açılıyor.

**Ayrı pencere (Chrome) düzeltmesi**

- "Hesaplarıma giriş yap" penceresi açık kalınca tarayıcı kalıcı olarak kilitleniyordu ("Hesap giriş penceresi açık…").
  Chrome, penceresi kapansa da arka planda çalışmayı sürdürebiliyordu. Artık:
  - Tarayıcı arka plan kipi kapalı açılıyor.
  - Ajan seni beklerken "Devam et"e ya da paneldeki "Girişi bitirdim"e basınca FerIDE giriş penceresini düzgünce
    kapatıyor (oturum diske yazılıyor) ve tarayıcıyı yeniden açıyor.

## v5.4.27 beta — Uzun görevler bağlam dolunca durmuyor; Otomatik bağlam bellekle büyüyüp küçülüyor

**Bağlam dolunca görev durmuyor**

- Uzun bir görevde modelin bağlamı dolunca ajan artık durmuyor. Önceden sıkıştırma yalnızca kullanıcı mesajlarından
  kesebiliyordu. Bu yüzden saatlerce süren tek bir görevin içi küçültülemiyordu; bağlam dolunca model yanıtın ortasında
  kesiliyor, görev "uzunluk sınırı" ile bitiyordu. Artık görevin ortasında da kesiliyor:
  - Önce eski büyük araç çıktıları ve dosya içerikleri kısaltılıyor.
  - Bu yetmezse eski kısım, modelin kendi yazdığı bir çalışma özetiyle değiştiriliyor. Kullanıcının son isteği,
    yapılacaklar listesi ve son adımlar birebir korunuyor; görev kaldığı yerden sürüyor.
- Özet, sunucunun önbelleğini kullanan bir istekle yazılıyor: geçmiş yeniden işlenmiyor, yalnızca özet talimatı
  ekleniyor. Önceki özetler kesilmiş (yarım) kalabiliyordu.
- Bağlam doluluğu artık modelin bildirdiği gerçek token sayısıyla ölçülüyor. Önceki kaba tahmin kodda ve İngilizce
  metinde %25'ten fazla eksik kalabiliyordu: FerIDE bağlamı "%85" sanırken bağlam doluyordu.
- Yanıt sınıra takılıp yarıda kesilirse görev bitmiyor; ajan kaldığı yerden devam ediyor. Yarıda kalan bir araç çağrısı
  (ör. yarım bir dosya içeriği) çalıştırılmıyor.
- Sunucu "istem bağlama sığmıyor" derse görev hatayla bitmiyor; yer açılıp adım yeniden deneniyor.
- Ayarlar → Ajan ve güvenlik → "En fazla adım"a "1000" ve "Sınırsız" eklendi. Sınırsızda görev yalnızca bitince,
  siz durdurunca ya da ajan aynı işlemi art arda tekrarlayıp döngüye girince duruyor.
- Sohbet geçmişi artık silinmiyor. Önceden sıkıştırma sohbet dosyasını yeniden yazıp eski mesajları kalıcı olarak
  siliyordu. Şimdi geçmişin tamamı duruyor. Sohbette "Bağlam doldu…" ayracı ve "Özeti göster" bağlantısı görünüyor;
  model bundan sonra özeti ve son adımları görüyor.

**Otomatik bağlam büyüyüp küçülüyor**

- Uzun bir görev bağlamı doldurursa ve bellek yetiyorsa model daha büyük bağlamla yeniden yükleniyor; konuşma
  özetlenmeden sürüyor. Bağlam iki katına çıkıyor, en fazla modelin sınırına kadar (ör. 128K → 256K).
- Yerleşim değişmiyor: model GPU'dan RAM'e kaydırılmıyor. Bellek yetmezse bağlam büyütülmüyor; eski konuşma
  özetleniyor.
- Büyütülen bağlam, başka bir (küçük) sohbete geçilince taban boyuna küçültülüyor ve büyük bağlamın belleği serbest
  kalıyor. Aynı sohbette küçültülmüyor; önbelleği boşa gitmiyor.
- Büyütülen bağlam durum çubuğunda "Bağlam 256K (oto)", Model Merkezi'nde "otomatik büyütüldü, taban 128K" olarak
  görünüyor; sohbette de "Bağlam büyütüldü: 128K → 256K" notu çıkıyor.

**Uzun istemler**

- Uzun bir geçmiş yeniden işlenirken (ör. bağlam büyütüldükten sonra) ilerleme gösteriliyor:
  "İstem işleniyor: 52K / 115K token (%45), ~4 dk kaldı".
- Yavaş donanımda ~50K tokenı aşan istemler "Model 5 dakikadır yanıt üretmiyor" hatasıyla kesiliyordu. İlk yanıt için
  artık 60 dakikaya kadar bekleniyor; ilerleme bildirimi bağlantıyı zaten canlı tutuyor.
- Bir adımın en uzun çıktısı 8K'dan bağlamda kalan yere (en fazla 32K) çıktı. Düşünen modeller büyük dosyaları
  yazarken yarıda kesilmiyor.

## v5.4.26 beta — Tarayıcı: ajan artık gerçek bir tarayıcıyı kullanabiliyor

**Tarayıcı**

- Ajanın yeni `browser` aracı, bilgisayardaki Chrome, Edge ya da Brave'i FerIDE'ye ayrılmış bir profille açıp
  kullanıyor: JavaScript'le çalışan sitelerde (uçuş/otel arama, haritalar) geziniyor, form dolduruyor, tıklıyor,
  açılır listelerden seçiyor, sekmeler arasında geçiyor, ekran görüntüsü alıyor. Önceki `fetch_url` yalnızca sayfanın
  HTML'ini indiriyordu; JavaScript çalıştıramıyor, tıklayamıyor, giriş yapamıyordu.
- Sayfa ajana kısa bir metin olarak veriliyor: başlıklar, metin ve tıklanabilir/yazılabilir öğeler `[numara]` ile.
  - Açık iletişim kutuları (çerez bildirimi, açılır pencere) en üstte gösteriliyor.
  - Gölge DOM ve aynı kökenli çerçeveler dahil, gizli öğeler hariç tutuluyor.
  - Yerel modelin bağlamı dolmasın diye eski sayfa çıktıları kısaltılıyor.
- Görsel adaptörü (mmproj) yüklü modellerde ekran görüntüsü modele de gidiyor.
- Yeni **Tarayıcı paneli** (sol çubukta küre simgesi): tarayıcının canlı görüntüsü FerIDE'nin içinde. Oradan tıklayıp
  yazabilir, adres açabilir, sekmeleri yönetebilirsiniz. "Kontrolü al" ajanı bekletir. Ajan tarayıcıyı kullanmaya
  başlayınca panel kendiliğinden açılıyor.
- **Hesaplarıma giriş yap:** Google gibi siteler uzaktan kontrol edilen tarayıcıda hesap girişine izin vermiyor. Bu
  düğme tarayıcıyı aynı profille, kontrol olmadan, sıradan bir pencere olarak açıyor. Hesaplarınıza orada girip
  pencereyi kapatıyorsunuz; oturumlar profilde kalıyor ve ajan onları kullanıyor. FerIDE, tarayıcının uzaktan kontrol
  edildiğini sitelere gizlemiyor.
- Ajan sizin yapmanız gereken bir iş olduğunda (giriş, CAPTCHA, ödeme, dosya yükleme) "Ajan seni bekliyor" kartıyla
  duruyor; işi bitirince "Devam et"e basıyorsunuz.
- Ayarlar → Tarayıcı:
  - tarayıcı kullanımını açma/kapama
  - tarayıcı seçimi (otomatik / Chrome / Edge / Brave / Chromium / başka bir program)
  - giriş penceresi ve profil klasörü

**Güvenlik**

- Ajan şifre, kart numarası, CVV, IBAN ve doğrulama kodu alanlarına hiçbir modda yazamıyor. Kart numarasına ya da
  IBAN'a benzeyen metinleri de yazamıyor; dosya yükleme alanlarını kullanıcıya bırakıyor.
- Şunlar "Tam otonom" modunda bile her seferinde, sayfanın ekran görüntüsüyle birlikte onayınıza geliyor:
  - ödeme, satın alma, rezervasyon, gönderme, başvuru, silme, indirme gibi geri dönüşü olmayabilecek işlemler
  - kimlik ve pasaport numarası girişi
  - sohbet ve e-posta kutularında Enter / Ctrl+Enter

  Denetim, öğenin o anki hâline göre işlemden hemen önce yapılıyor.
- Plan modunda tarayıcıda yalnızca sayfa açılıp okunabiliyor. "Her işlemde sor" ve "Düzenlemelere izin ver" modlarında
  tıklama ve yazma onaya geliyor.
- Sayfa içerikleri ajana dış veri olarak veriliyor. Ajan tarayıcının ayar sayfalarını (`chrome://` …) ve
  `javascript:` / `data:` adreslerini açamıyor. Sayfanın açtığı onay pencereleri iptal ediliyor; az önce onayladığınız
  işlemin açtığı onay penceresi kabul ediliyor.

**Skill'ler**

- **tarayici-ile-calisma:** tarayıcıyla çalışma yöntemi.
- **seyahat-planlama:**
  - uçuş, konaklama ve ulaşım karşılaştırma
  - gün gün plan ve bütçe
  - vize gereklilikleri ve evrak listesi
  - ödemeyi ve son gönderimi kullanıcıya bırakma

**Diğer**

- FerIDE'yi verilerle birlikte kaldırınca tarayıcı profili (oturumlar) de siliniyor.
- Ayarlar'daki açıklamalarda "Tam otonom" modu yanlış adla ("Hiçbir şey sorma") geçiyordu; düzeltildi.

## v5.4.25 beta — Daha sağlam düzenleme, düzenleme sonrası otomatik hata denetimi

**Ajanın dosya düzenlemesi**

- `edit_file` artık metni birebir bulamadığında pes etmiyor. Yerel modellerin en sık yaptığı kopyalama hatalarını
  tolere ediyor:
  - eksik ya da fazla girinti
  - sekme ve boşluk karışıklığı
  - satır başı/sonu boşlukları ve satır içi fazla boşluklar
  - blok içinde atlanan ya da eklenen boş satırlar
  - `\n` gibi harfiyen yazılmış kaçış dizileri

  Gevşek eşleşme yalnızca dosyada tek bir yere uyuyorsa uygulanıyor. Yeni metnin girintisi dosyanınkine uyduruluyor
  (gerekirse boşluklar sekmeye çevriliyor). Model, ne yapıldığını ve değişikliğin farkını aynı çıktıda görüyor.
- Metin hiçbir yerde bulunamazsa hata mesajında dosyadaki en benzer bölüm satır numaralarıyla gösteriliyor. Model dosyayı
  baştan okumadan doğru metni kopyalayabiliyor.
- Aynı dosyada birden çok değişiklik tek çağrıda yapılabiliyor (`edits` listesi). Hepsi birlikte uygulanıyor ya da hiçbiri;
  her model adımı yerel modelde pahalı olduğu için bu, işleri belirgin şekilde hızlandırıyor.
- Düzeltme: girintisi eksik kopyalanmış tek satırlık bir metin girintinin ortasında birebir eşleşince, eklenen sonraki
  satırlar yanlış girintiyle yazılıyordu. Ayrıca CRLF (Windows) satır sonlu dosyalara LF satır sonu karışabiliyordu.
- Var olan bir dosyanın üzerine, ajan onu o oturumda okumadan (ya da okuduktan sonra dosya değişmişken) `write_file` ile
  yazılamıyor. Ajan önce okumaya yönlendiriliyor; yerel modeller kullanıcının dosyasını okumadan baştan yazabiliyordu.

**Düzenleme sonrası otomatik denetim**

- Ajan bir dosyayı yazınca ya da düzenleyince dosyanın diline göre hızlı bir hata denetimi çalışıyor. Bulunan hatalar aynı
  araç çıktısında, satır numarasıyla ajana bildiriliyor; ajan bunları başka işe geçmeden düzeltiyor.
- Her modda yalnızca dosyayı çalıştırmayan denetimler kullanılıyor:
  - JSON ve TOML (FerIDE'nin içinde)
  - Python (derleme, `__pycache__` oluşturmadan)
  - JavaScript (`node --check`)
  - kabuk betikleri (`bash -n`)
  - Go (`gofmt -e`)
  - Rust (`rustfmt`)
- "Hiçbir şey sorma" modunda ayrıca Rust için `cargo check` ve TypeScript için projedeki `tsc` çalışıyor. Yalnızca
  düzenlenen dosyanın hataları gösteriliyor, diğer dosyalardaki hatalar sayı olarak bildiriliyor. Bu iki denetim projenin
  kodunu da çalıştırabildiği (derleme betikleri, `node_modules`) için diğer modlarda kendiliğinden çalışmıyor.
- Yanlış alarm vermemesi için JSX içeren `.js` dosyaları ve yorum içerebilen JSON dosyaları (`tsconfig`, `.vscode`)
  denetlenmiyor. Windows Mağazası'nın sahte `python.exe` kısayolu ve WSL başlatıcısı kullanılmıyor.
- Ayarlar → Ajan ve güvenlik → **Düzenleme sonrası denetim** ile kapatılabiliyor.

**Sürüm numarası**

- Sürüm numarası sadeleşti: `5.4.0-beta.24`'ten sonra **v5.4.25 beta** geliyor. Beta sayısı artık sürümün son hanesi
  (sonraki: v5.4.26 beta). Pencere başlığı, üst çubuk, karşılama sayfası, Ayarlar ve GitHub'daki sürüm adı bu biçimi
  kullanıyor.
- Uygulama içi güncelleme ve kurulum betikleri yeni numarayı eski beta'lardan yeni sayıyor; güncelleme her zamanki gibi
  gelir.

## beta v5.4 (5.4.0-beta.24) — Ajan, FerIDE'nin model sunucusunu artık kapatamıyor

- **"Model sunucusuna ulaşılamadı" hatasının nedeni:** ajan başka bir program için (ör. opencode) ayrı llama-server'lar
  başlatıp yönetirken FerIDE'nin kendi model sunucusunu da kapatıyordu. Bunu ya adla toplu kapatarak
  (`Get-Process -Name llama-server | Stop-Process`) ya da yanlış PID'i hedefleyerek yapıyordu. Sunucu kapanınca
  konuşma kopuyordu.
- Ajanın komutları artık çalıştırılmadan önce denetleniyor. FerIDE'nin model sunucusunu ya da FerIDE'nin kendisini
  kapatacak komutlar çalıştırılmıyor; ajan bunun yerine, kendi başlattığı bir sunucuyu yalnızca o sunucunun PID'iyle
  kapatabileceğini söyleyen bir açıklama alıyor. Engellenenler:
  - llama-server süreçlerini adıyla toplu kapatan komutlar (`Stop-Process -Name`, `taskkill /IM`, `pkill`,
    `Get-Process … | Stop-Process` ve benzerleri)
  - model sunucusunun PID'ini ya da portunu hedefleyen komutlar
  - bunları içeren `.ps1`, `.bat`, `.sh` ve `.py` betikleri
- Model sunucusu görev ortasında yine de kapanırsa (çökme, başka bir programın kapatması), FerIDE onu yeniden
  başlatıyor ve görev kaldığı yerden sürüyor. Bir görevde en fazla 3 kez yeniden başlatılıyor; "Devam et" demeye
  gerek kalmıyor. Yeniden açılan sunucunun bağlam boyu farklıysa ajan yenisine göre çalışıyor.
- Sunucu kapandıktan sonra "Devam et" denince eski hata bazen model yüklenmeden hemen yeniden gösteriliyordu
  (bu yüzden mesajı iki kez göndermek gerekebiliyordu). Artık model yeniden yüklenene kadar bekleniyor.

## beta v5.4 (5.4.0-beta.23) — Ayarlar'da tekrar eden seçimler kaldırıldı

- Ayarlar → Ajan ve güvenlik'ten **İzin modu** bölümü ve **Düşünme modu** satırı kaldırıldı. İkisi de zaten mesaj
  kutusunun altında: izin modu seçicisi ve "Düşünme" anahtarı.
- Her modun açıklaması ve her modda geçerli korumalar artık izin modu seçicisinin üzerine gelince görünüyor.

## beta v5.4 (5.4.0-beta.22) — Görsel adaptör (mmproj) bir kez iniyor

- **Aynı modelin farklı sürümleri artık tek görsel adaptörü paylaşıyor.** Önceden Q4_K, Q8_0 gibi her kuantizasyon
  için aynı adaptör yeniden iniyordu (Qwen3.8-27B'de 931 MB × 2). Adaptör artık model ailesinin adıyla kaydediliyor
  (ör. `Huihui-Qwen3.8-27B-abliterated__mmproj-model-bf16.gguf`). Bu bilgisayarda zaten varsa, eski adlandırmayla bir
  sürüm için inmiş olsa bile, yeniden indirilmiyor.
- Model Merkezi'ndeki kutu adaptörün boyutunu ve ne işe yaradığını yazıyor: model ekran görüntülerini ve resimleri
  anlayabilsin, indirmek isteğe bağlı. Birden çok çeşit varsa en uygunu seçiliyor: F16, sonra BF16, Q8; iki kat büyük
  F32 en son.
- Kutunun işaretini kaldırırsanız bu seçim ayarlara kaydediliyor ve sonraki indirmelerde, FerIDE yeniden açılsa da,
  kapalı geliyor.

## beta v5.4 (5.4.0-beta.21) — Kaldırıcı her sürücüde programı siliyor

- Windows'ta kaldırıcı, kurulum programlarının yaptığı gibi kendini Geçici klasöre kopyalayıp oradan çalışıyor.
  Böylece program klasöründeki `feride.exe` doğrudan siliniyor. beta.20'de çalışan dosya Geçici klasöre *taşınıyordu*;
  FerIDE başka bir sürücüye (ör. `D:\Programlar`) kuruluysa bu yapılamıyor ve dosya yerinde kalıyordu. Geçici
  klasördeki kopya bir sonraki kurulumda temizleniyor.
- Kaldırırken önce veriler (istenirse), en son program dosyası siliniyor.

## beta v5.4 (5.4.0-beta.20) — PowerShell'siz Windows bütünleşmesi, "nul" dosyaları

- **FerIDE artık kendi işleri için PowerShell çalıştırmıyor.** Microsoft Defender, beta.19'u
  "Trojan:Win32/Bearfoos.B!ml" sanıp karantinaya aldı. Bu, makine öğrenmesine dayalı yanlış bir alarmdı; programın
  içinde kötü amaçlı yazılımlarla aynı biçimde yazılmış PowerShell kalıpları vardı. Hepsi doğrudan Windows API'siyle
  yeniden yazıldı:
  - Başlat menüsü ve masaüstü kısayolları Windows'un kısayol arayüzüyle (IShellLink) oluşturuluyor. Önceden gizli
    pencerede `powershell -ExecutionPolicy Bypass -EncodedCommand` ve WScript kullanılıyordu.
  - Kullanıcı PATH'i ve "Yüklü uygulamalar" kaydı Kayıt Defteri API'siyle yazılıyor. PATH'teki diğer girdilere, boş
    olanlar dahil, dokunulmuyor.
  - Kaldırırken çalışan program dosyası Windows'un Geçici klasörüne taşınıyor. Önceden FerIDE kapandıktan sonra onu
    silmek için gizli bir PowerShell başlatılıyordu.
  - Kurulum'daki yönetici adımı (Visual C++ çalışma zamanı, uzun yollar): FerIDE kendisini yönetici olarak açıp işi
    doğrudan yapıyor. Önceden gizli pencerede yönetici PowerShell betiği çalışıyordu; UAC penceresinde artık
    "Windows PowerShell" yerine FerIDE görünüyor.
  - ROCm için ekran kartı adları kayıt defterinden okunuyor (önceden `powershell Get-CimInstance`).
  - Bağlantı ve dosya açma Windows'un `ShellExecuteEx` işleviyle yapılıyor. Kullanılan kütüphane her seferinde gizli
    bir PowerShell başlatıyordu.
  - Ajanın yedek PowerShell kabuğu `-ExecutionPolicy Bypass` yerine `RemoteSigned` kullanıyor.
- **Gezginde "Sil" artık `nul`, `con`, `aux` gibi adlı dosyaları da siliyor.** Windows bu adları aygıt olarak
  yorumladığından dosya açılamıyor, taşınamıyor, silinemiyordu. Dosya işlemleri artık `\\?\` önekli ham yol
  kullanıyor; okuma ve yeniden adlandırma da çalışıyor. Bu adlarla yeni dosya oluşturmak açık bir hatayla engelleniyor.
- **Ajan bu dosyaları artık oluşturmuyor.** Git Bash'te `komut 2>nul` çıktıyı atmaz, `nul` adlı bir dosyaya yazar.
  Kullanıcının bilgisayarındaki dosyada `wmic: command not found` yazıyordu. Ajanın bash komutlarındaki `>nul`,
  `2>nul`, `<nul` yönlendirmeleri artık çalıştırılmadan önce `/dev/null`'a çevriliyor.

## beta v5.4 (5.4.0-beta.19) — Ctrl+T, isteğe bağlı güncelleme, Windows engelleri

- **Terminal kısayolu artık Ctrl+T** (Türkçe klavyede ters tırnak AltGr istiyordu). Terminal odaktayken de paneli
  açıp kapatır; eski Ctrl+` da çalışmaya devam eder.
- **"Yeni sürümleri otomatik indir ve kur" kapalıyken hiçbir şey indirilmez.** Önceden "Şimdi denetle" kutuya bakmadan
  indirip kuruyordu. Artık yalnızca bakar; yeni sürüm varsa durum çubuğunda "Yeni sürüm …", Ayarlar'da
  **İndir ve kur** düğmesi çıkar.
- **Windows Akıllı Uygulama Denetimi yeni sürümü engellerse** ham hata ("os error 4551") yerine anlaşılır bir açıklama,
  **Yeniden dene** ve **Windows Güvenlik'i aç** düğmeleri gösterilir. Çalışan sürüm korunur. Otomatik güncelleme
  aynı sürümü 3 gün boyunca yeniden indirmez; önceden her denemede ~9 MB inip yeni bir Windows bildirimi açılıyordu.
- Windows "Yüklü uygulamalar" listesindeki FerIDE sürümü güncellemeden sonra artık yenileniyor. Kayıt PowerShell
  betiğiyle yazılıyordu ve masaüstü uygulamasından çağrılınca sessizce başarısız oluyordu (listede beta.15 kalmıştı).
  Artık doğrudan Windows API'siyle yazılıyor.

## beta v5.4 (5.4.0-beta.18) — Küçük ekran kartları ve Windows Akıllı Uygulama Denetimi

- **6 GB ekran kartında 4 GB'lık model artık tamamen GPU'da çalışıyor.** Örnek: Gemma 4 12B UD-IQ2_M, 32K bağlam,
  GPU'da ~4,6 GiB. Önceden "7,1 GiB gerekiyor, GPU'da 3,2 GiB kullanılabilir" deniyordu. Nedenleri:
  - NVIDIA'lı dizüstünde Vulkan listesindeki Intel UHD yüzünden bütün sistem "paylaşımlı bellekli" sayılıyor ve
    ayrık karttan %35 (2,1 GiB) masaüstü payı düşülüyordu. Artık karar yalnızca modelin çalışacağı karta göre veriliyor;
    birden çok GPU varsa ayrık kart seçiliyor.
  - Ayrık kartta güvenlik payı 1 GiB yerine 512 MiB – 2 GiB (kartın ~%6'sı).
  - Hesap tamponu sabit 1,5 GiB yerine modelin yapısından hesaplanıyor (kelime dağarcığı, FFN genişliği, toplu
    işlem, bağlam); yinelemeli katmanların durumu da sayılıyor. Tahmin llama.cpp'nin gerçek ölçümlerinin biraz üstünde.
  - Toplu işlem boyutu (`-ub`) belleğe göre seçiliyor: bol bellekte 2048, küçük kartta 1024/512/256.
  - Görsel adaptör (mmproj) GPU'ya sığmıyorsa işlemcide çalışıyor (`--no-mmproj-offload`).
- **GPU modunda seçilen bağlam sığmıyorsa** model engellenmiyor: sığan en büyük bağlamla tamamen GPU'da başlatılıp
  uyarı gösteriliyor. Hiç sığmıyorsa mesaj neyin ne kadar yer tuttuğunu söylüyor (model, bağlam önbelleği, çalışma alanı).
- **Windows "Bu uygulamanın bir kısmı engellendi" bildirimleri kesildi.** llama.cpp her açılışta ~14 işlemci çeşidini
  (`ggml-cpu-*.dll`) ve RPC arka ucunu yüklemeyi deniyordu. Akıllı Uygulama Denetimi bunlardan itibarı olmayanları
  (ör. bu işlemcinin zaten kullanamadığı `ggml-cpu-skylakex.dll`) her seferinde engelleyip bildirim gösteriyordu.
  FerIDE artık kullanılan çeşidi öğrenip gerisini `kullanilmayan` alt klasörüne taşıyor; silmiyor.
- Akıllı Uygulama Denetimi uyarısı yalnızca Windows bir bileşeni gerçekten engellediğinde gösteriliyor. Ayarın açık
  olması tek başına her açılışta uyarı açtırmıyor.

## beta v5.4 (5.4.0-beta.17) — Yazı boyutu ayarı geri geldi

- Ayarlar → Genel'e **Yazı boyutu (düzenleyici)** geri eklendi (12–18 px). Kayıtlı değeriniz seçili gelir.
- Yeni boyut açık dosyalara da hemen uygulanır; önceden yalnızca sonradan açılan dosyalarda geçerli oluyordu.

## beta v5.4 (5.4.0-beta.16) — Ayarlar'dan "Satır kaydırma" kaldırıldı

- Ayarlar → Genel'den **Satır kaydırma** da kaldırıldı; kod düzenleyici uzun satırları kaydırmadan (yatay kaydırma
  çubuğuyla) göstermeye devam eder.

## beta v5.4 (5.4.0-beta.15) — Sadeleşen Ayarlar

- Ayarlar → Genel'den **Tema**, **Yazı boyutu** ve **Sekme genişliği** kaldırıldı. Tema üst çubuktaki güneş/ay
  düğmesiyle değiştirilir; düzenleyici kayıtlı yazı boyutu ve sekme genişliğini kullanmaya devam eder.
- **FerIDE hakkında** bölümüne yapımcı eklendi: Aytuğ AVCI.
- Otomatik güncellemeyle gelen ilk sürüm: beta.14 kullanıcılarına kendiliğinden ulaşır.

## beta v5.4 (5.4.0-beta.14) — Otomatik güncelleme

- **FerIDE artık kendini güncelliyor:** kurulu FerIDE açıkken GitHub'daki yeni sürümleri denetler (açılıştan
  1 dakika sonra, sonra 6 saatte bir). Yeni sürüm varsa arka planda indirir, SHA-256 ile doğrular, yeni programın bu
  bilgisayarda çalıştığını sınar ve kurar; çalışmanız kesilmez. Çalışan FerIDE eski dosyadan devam eder; yeni sürüm
  yeniden başlatınca devreye girer. Durum çubuğunda **Güncelleme hazır** belirir: tıklayınca sürüm notları gösterilir
  ve **Yeniden başlat** ile FerIDE yeni sürümle açılır (yüklü model yeniden yüklenir). Yeniden başlatmazsanız yeni
  sürüm bir sonraki açılışta gelir.
- Ayarlar → Genel → **Güncellemeler**: otomatik güncellemeyi aç/kapat, **Şimdi denetle**, durum ve sürüm notları.
- Komut satırı: `feride update` (indirip kurar), `feride update --check` (yalnızca denetler).
- Yalnızca kurulu kopyalar kendini günceller; geliştirme ve taşınabilir kopyalara dokunulmaz. Yeni sürüm çalışmazsa
  (bozuk paket, Windows Akıllı Uygulama Denetimi…) kurulmaz, mevcut sürüm korunur. Sürümler GitHub'ın listeleme
  sırasına göre değil sürüm numarasına göre karşılaştırılır; eski sürüme dönülmez.
- Kaldırıcı ve kurulum betikleri güncellemeden kalan eski program dosyasını (`feride.old.exe`) da temizler.

## beta v5.4 (5.4.0-beta.13) — Model yüklüyken plan önizlemesi

- Bir model yüklüyken Model Merkezi'ndeki **Plan** düğmesi, yüklü modelin kullandığı RAM'i ve Windows sanal bellek
  taahhüdünü de dolu sayıyordu; aslında sığan bir model için yanlış "taahhüt sınırı aşılacak" ya da "RAM yetmiyor"
  diyebiliyordu. Yeni model başlatılırken önce yüklü olan kapatıldığı için önizleme artık onun belleğini boş sayıyor.
  Başlatma zaten doğru hesaplıyordu.

## beta v5.4 (5.4.0-beta.12) — GPU'ya ayrılmış bellek (VRAM) doğru hesaplanıyor

- **AMD Adrenalin'de "Değişken Grafik Belleği" büyütülünce model GPU'da çalışmıyordu:** FerIDE Radeon 8060S gibi
  tümleşik GPU'ları "belleği RAM ile paylaşan" GPU sayıyor ve modelin boş RAM'e de sığmasını istiyordu. GPU'ya
  96 GB ayrılıp Windows'a 32 GB RAM kalınca 36 GB'lık model "sığmıyor" deniyordu. FerIDE artık GPU'ya ayrılmış belleği
  okuyor (Windows: sürücü kaydı, Linux: amdgpu VRAM): model bu kısma sığdığı sürece RAM'den yer kaplamıyor, yalnızca
  aşan kısım RAM'den sayılıyor. Radeon 8060S (96 GB ayrılmış / 32 GB RAM) üzerinde 27B Q8 modeli tamamen GPU'da,
  128K bağlamla çalışıyor: 4,8 token/sn (Q4: 12,7 token/sn).
- GPU modunda gerçek neden RAM yetersizliğiyse artık bu söyleniyor (önceki mesaj yanıltıcı biçimde GPU rakamlarını
  gösteriyordu).
- CPU offload (MoE) seçiliyken uzmanlara RAM yetmiyor ama model tamamen GPU'ya sığıyorsa model engellenmiyor, GPU'da
  başlatılıyor.
- Windows GPU'ya yüklenen belleği sanal bellek (taahhüt) sınırından da düşüyor; sınır aşılacaksa FerIDE uyarıyor
  (sayfa dosyası kapalı ya da sabitse model yüklenemez).
- Donanım bilgisinde ayrılmış GPU belleği gösteriliyor ("96 GiB ayrılmış, kalanı paylaşımlı").

## beta v5.4 (5.4.0-beta.11) — Çalışan ROCm seçeneği, "Kur / güncelle" düzeltmesi

- **"Kur / güncelle" gerçekten kuruyor:** Model Merkezi'ndeki düğme llama.cpp zaten kuruluysa hiçbir şey yapmıyordu;
  başka bir derleme (ROCm, CUDA…) seçilse de eskisi kalıyordu. Artık seçilen derleme her seferinde kurulur ve sonuç
  (kuruldu / neden kurulamadı) ekranda bildirilir.
- **Windows'ta ROCm:** llama.cpp'nin kendi Windows ROCm paketi hipBLAS/rocBLAS kitaplıklarını içermediği için GPU'yu
  görmüyordu. FerIDE artık AMD Lemonade projesinin GPU ailesine özel (ör. Radeon 8060S → gfx1151), kitaplıkları içeren
  ve donanımda doğrulanmış derlemesini kurar; paket SHA-256 ile doğrulanır.
- **Kurulumdan sonra GPU denetimi:** elle seçilen GPU derlemesi (ROCm, CUDA, Vulkan) ekran kartını görmüyorsa kurulmaz,
  önceki derleme korunur ve nedeni söylenir — model sessizce işlemcide çalışmaz.
- Ölçüm (Radeon 8060S, Qwen 27B Q4): ROCm istem okumada ~%30 hızlı, yanıt üretmede Vulkan %10–25 hızlı. Otomatik
  seçim Vulkan olarak kalıyor.

## beta v5.4 (5.4.0-beta.10) — Model yeniden GPU'da çalışıyor

- **GPU algılama düzeltildi:** model başlatılırken GPU listesi bir kerelik boş gelirse (sürücü o an meşgulken)
  FerIDE "GPU yok" deyip modeli işlemcide başlatıyordu: 27B modelde ~3,5 token/sn. Artık liste birkaç kez, arada
  beklenerek yeniden sorulur; bu bilgisayarda daha önce GPU görüldüyse boş liste "GPU yok" sayılmaz. Aynı model
  Radeon 8060S'te tamamen GPU'da ~11 token/sn. Başarısız denemeler günlüğe yazılır.
- **Yarım kalan llama.cpp kurulumu:** arşiv açıldıktan sonra klasör yerine taşınamazsa (Windows'ta virüs taraması
  yeni dosyaları birkaç saniye kilitleyebilir) kurulum yarım kalıyordu. Taşıma artık yeniden denenir, olmazsa
  kopyalanır; daha önce yarım kalmış kurulum FerIDE açılırken kendiliğinden tamamlanır.
- **Kurulum betikleri en yeni sürümü seçiyor:** GitHub sürüm listesini ada göre sıraladığı için `install.ps1` /
  `install.sh` beta.10 yerine beta.9'u indiriyordu; artık yayın tarihine göre seçiliyor.

## beta v5.4 (5.4.0-beta.9) — Kurulum yerini seçme, kaldırıcı (beta.8'in tamamlanmış hâli)

beta.8'in derlemesi yarım kalmıştı (yalnızca Linux paketi yayınlandı ve onda `feride uninstall` çalışmıyordu). Bu
sürüm beta.8'deki her şeyi içerir, ek olarak:

- **Linux'ta kaldırma düzeltildi:** kaldırıcı kendi iş parçacığını "çalışan başka bir FerIDE" sanıp kapatıyordu.
- Klasör karşılaştırmaları macOS'ta `/var` ↔ `/private/var`, Windows'ta kısa (8.3) klasör adlarıyla da doğru çalışıyor.

## beta v5.4 (5.4.0-beta.8) — Kurulum yerini seçme, kaldırıcı, işletim sistemine uygun komutlar

### Kurulum
- **Kurulum sihirbazı:** FerIDE artık nereye kurulacağını soruyor. **Program klasörü** ve **veri klasörü** (modeller,
  llama.cpp, ses paketi, sohbetler, ayarlar) ayrı ayrı seçilir: C:, D: ya da herhangi bir klasör; Linux'ta herhangi bir
  disk bölümü (`/mnt/...`). Sihirbaz sürücüdeki boş alanı gösterir, seçilen klasördeki mevcut FerIDE verilerini tanır,
  sürücü kökü / ev / sistem klasörlerini reddeder. Kısayollar ve komut satırından çalıştırma isteğe bağlıdır.
  **Kur**'a basılana kadar diske hiçbir şey yazılmaz.
- Kurulum betikleri (`install.ps1`, `install.sh`) paketi doğruladıktan sonra sihirbazı açar; FerIDE zaten kuruluysa
  bulunduğu yerde sessizce güncellenir. `FERIDE_INSTALL_DIR` / `FERIDE_DATA_DIR` ile sihirbazsız kurulum; masaüstü
  oturumu olmayan Linux'ta varsayılan konumlar. Betik sonunda kurulan klasörleri yazar.
- İndirilen `feride.exe` doğrudan çalıştırıldığında da sihirbaz açılır; istenirse **Kurmadan, bu klasörden kullan
  (taşınabilir)**.
- Veri klasörü program klasöründeki `install.json`'dan okunur (`FERIDE_HOME` > `install.json` > `~/.feride`).
- Eski betikle kurulmuş FerIDE'ler bu sürüme güncellenince kendiliğinden kayda geçer ("Uygulamalar" listesine eklenir).

### Kaldırma
- **FerIDE artık kaldırılabiliyor:** Windows Ayarlar → Uygulamalar → **FerIDE** → **Kaldır**; FerIDE içinde Ayarlar →
  Genel → Kurulum → **FerIDE'yi kaldır…**; ya da `feride uninstall`. Linux'ta uygulama menüsünde "FerIDE'yi kaldır".
- Program, kısayollar, PATH girdisi ve kaldırma kaydı silinir. Modeller ve sohbetler isteğe bağlı silinir
  (`--purge`); silinirken yalnızca FerIDE'nin oluşturduğu dosyalar silinir, veri klasörüne sizin koyduğunuz dosyalara
  dokunulmaz ve listelenir. Çalışan FerIDE ve motorları önce kapatılır.
- Kullanıcı PATH'i ham hâliyle düzenlenir: `%DEĞİŞKEN%` girdileri, değer türü ve diğer girdiler korunur.

### Ajan
- **Windows'ta Linux komutu çalıştırma düzeltildi.** Ajan `sudo`, `apt`, `systemctl`, `ps aux`, `ifconfig`,
  `xdg-open` gibi bu bilgisayarda olmayan komutları çalıştırmaya kalkarsa komut hiç çalıştırılmaz; Windows karşılığı
  (winget, Get-Service, tasklist/taskkill, ipconfig, netstat, open_in_system…) söylenip komutu yeniden yazması istenir.
  Linux/macOS'ta Windows'a özgü komutlar için de aynısı geçerli. "command not found" / "tanınmıyor" hatalarına da ipucu
  eklenir; sistem istemi her kabuk için olmayan komutları ve karşılıklarını listeler.

## beta v5.4 (5.4.0-beta.7) — Sadeleştirme

- Sol çubuktaki **Ara** paneli (büyüteç) ve `Ctrl+Shift+F` kısayolu kaldırıldı. Çalışma alanında arama gerektiğinde
  Feride'den istemek yeterli (ajanın kendi arama araçları değişmedi); dosya içinde arama düzenleyicide `Ctrl+F` ile.
- Karşılama sayfasındaki kısayollara canlı sesli sohbet (`Ctrl+Shift+V`) eklendi.

## beta v5.4 (5.4.0-beta.6) — Ses paketi yeni bilgisayarlarda kuruluyor

- **Ses paketi kurulumu düzeltildi:** Piper'ın Türkçe "fahrettin" sesi 30.12.2025'te ses sahiplerinin isteğiyle Piper
  deposundan kaldırıldığı için indirme 404 veriyor ve ses paketi yeni bilgisayarlarda hiç kurulamıyordu.
- **Feride'nin sesi (Ahenk Cep) artık kurulumla iniyor:** model dosyaları daha önce yalnızca eski v5.3.8 kurulumundan
  taşınabiliyordu; yeni bilgisayarlarda kadın sesi hiç yoktu. Resmi depodan (ozgurguler/ahenk-cep-tr, CC BY 4.0)
  sabit bir sürüm indirilir ve SHA-256 ile doğrulanır.
- **Erkek ses Piper DFKI'ye geçti** (veri kümesi CC BY-NC-SA 4.0) ve isteğe bağlı oldu: inemezse ses paketi yine de
  kurulur. Eski kurulumlarda yerelde kalmış fahrettin dosyası yalnızca DFKI yoksa kullanılır.
- Ses paketi sürümü 4: yarım kalmış ya da eski kurulumlarda Ayarlar > Ses'te **Güncelle** çıkar.

## beta v5.4 (5.4.0-beta.5) — Windows Akıllı Uygulama Denetimi uyumu, kurulum düzeltmeleri

### Windows
- **Akıllı Uygulama Denetimi (Smart App Control) tanınıyor.** Yeni Windows 11 kurulumlarında açık gelen bu özellik
  dijital olarak imzalanmamış programları engeller; llama.cpp "Bozuk Görüntü (0xc0e90002)" hatasıyla açılamıyordu ve
  FerIDE her denemede yeni bir hata penceresi açtırıyordu. Artık:
  - Denetim açıksa FerIDE açılışta, kurulum sihirbazında, model başlatma hatasında ve `feride doctor`'da nedenini ve
    çözümünü açıklar; **Windows Güvenlik'i aç** düğmesi doğrudan ilgili sayfaya götürür.
  - llama.cpp bir kez engellenince o oturumda yeniden çalıştırılmaz (pencere yağmuru biter); donanım ölçümü ve
    bayrak tespiti de onu çağırmaz.
  - Alt süreçlerde Windows hata pencereleri kapatılır; hata çıkış koduna dönüşür ve açıklanır.
  - Ses sunucuları engellenip hemen kapanırsa 60 sn beklenmez.
- Kurulum betiği, denetim açıksa kurulumdan sonra uyarır.

### Kurulum
- **Windows tek komutlu kurulumu düzeltildi:** SHA-256 özet dosyası yanlış okunduğu için kurulum herkeste
  "İndirme doğrulanamadı" hatasıyla duruyordu.
- `install.sh` Windows'ta (Git Bash, ya da PowerShell'den `| bash` ile WSL) çalıştırılırsa Windows kurulumuna geçer.
- Sürüm sayfalarında kurulum talimatı ve değişiklik notları.

## beta v5.4 (5.4.0-beta.4) — Ekran kartında konuşma tanıma

### Konuşma tanıma
- **Varsayılan artık en doğru model (Whisper large-v3-turbo).** Gerçek konuşmada small modeli, güveni yüksek
  görünse de Türkçede hata yapıyordu ("beni duyabiliyor musun" → "benim diyebiliyor musun"). Eski "otomatik"
  ayarı kendiliğinden en doğru modele geçer; hızlı model Ayarlar > Ses'ten seçilebilir.
- **GPU'da konuşma tanıma:** whisper.cpp, FerIDE'nin kendi CI'ında Vulkan (Windows, Linux) ve Metal (macOS) desteğiyle
  derlenir; ses paketi bunu ve ggml turbo modelini SHA-256 doğrulamasıyla kurar. Ekran kartı varsa tanıma orada
  yapılır; yoksa ya da hata olursa işlemcideki faster-whisper'a düşülür. Hangi motorun kullanıldığı
  `logs/feride.log`'a, whisper.cpp çıktısı `logs/whisper_server.log`'a yazılır.
- Ses paketi sürümü 3: eski kurulumlarda Ayarlar > Ses'te **Güncelle** çıkar (kurulu parçalar yeniden inmez).

### Arayüz
- Üst çubuktaki model göstergesi kaldırıldı (model seçici mesaj kutusunun altında).
- İzin modu (Plan / Sor / Düzenlemelere izin ver / Tam otonom) mesaj kutusunun altına taşındı.

### Gizlilik
- Konuşma tanıma, ses ve modeller çalışırken internete çıkmaz; her şey bu bilgisayarda çalışır. İnternet yalnızca
  kurulumda, model indirirken ve ajanın web araması / sayfa okuma araçlarında kullanılır.

## beta v5.4 (5.4.0-beta.3) — Daha iyi Türkçe anlama, Feride'nin sesi, hızlı model başlatma

### Konuşma tanıma
- **Mikrofon sinyali düzeltildi:** bazı dahili mikrofonlar (ör. AMD SoundWire) sinyale DC kayması ekliyordu; konuşmanın
  bittiği algılanamıyor (30 sn'lik kayıtlar), Whisper'ın VAD'ı da kaydı bütünüyle atıyordu. Artık 80 Hz yüksek geçiren
  süzgeç, ses düzeyi normalleştirme ve konuşmanın tepe düzeyine göre ayarlanan sessizlik algılama var; canlı sohbette
  kayıt zaten arayüzde ayrıldığı için sunucudaki ikinci VAD kapalı.
- **Whisper large-v3-turbo** eklendi (Türkçede çok daha doğru). "Otomatik" kip: önce hızlı model (small, ~1 sn);
  sonuçtan emin değilse turbo ile yeniden çevirir (~3 sn). Sesle yazma doğrudan turbo kullanır.
  Ayarlar > Ses > Konuşma tanıma'dan Hızlı / En doğru seçilebilir.
- STT sunucusu girişin süresini, düzeyini ve DC kaymasını günlüğe yazar (`logs/stt_server.log`).

### Ses
- **Feride'nin kadın sesi (Ahenk Cep) varsayılan olarak çalışıyor.** Gerekli paketler (`ema-lightning`, `trnorm`)
  ses paketine eklendi; v5.3.8'den beri eksik oldukları için ses sessizce erkek sese düşüyordu. Kadın sesi yüklenemezse
  canlı sohbet bunu açıkça söyler. Eski ses paketlerinde Ayarlar > Ses'te **Güncelle** düğmesi çıkar.

### Hız
- **Model başlatma 40 sn hızlandı:** GGUF başlığı okunurken her tokenizer kelimesi için 1 MB'lık tampon yeniden
  dolduruluyordu (Gemma 4'te 40 sn). Plan artık 0,1–0,5 sn.
- **Sohbet turları önbellekten devam ediyor:** sistem istemi her turda değiştiği için (saat, hafıza araması, araç sırası)
  model ~8K tokenı her mesajda baştan işliyordu. İstem artık oturum boyunca sabit; sesli sohbette ikinci turdan itibaren
  yanıt ~3 sn'de başlıyor (önce ~15 sn).
- **Ön ısıtma:** canlı sohbet açılınca model yüklenir ve sistem istemi önceden işlenir; ilk cümleye yanıt beklemeden gelir.

## beta v5.4 (5.4.0-beta.2) — Canlı sesli sohbet

### Yeni
- **Canlı sesli sohbet** (Gemini Live / ChatGPT sesli mod benzeri): mesaj kutusundaki **Canlı** düğmesi ya da `Ctrl+Shift+V`.
  Konuşmaya başladığını kendisi algılar, susunca yazıya çevirip gönderir, yanıtı model yazarken cümle cümle
  seslendirir ve yeniden dinlemeye geçer. Tamamen yerel: konuşma algılama arayüzde, Whisper ve Türkçe ses FerIDE'nin
  ses sunucularında.
  - **Araya girme:** Feride konuşurken konuşmaya başlarsan susar ve görevi durdurur (kapatılabilir; hoparlör sesi
    mikrofona kaçıyorsa kulaklık önerilir). Küreye dokunmak ya da `Boşluk` da susturur; `M` mikrofonu kapatır.
  - **Sesle onay:** ajan bir işlem için onay isterse "evet" / "hayır" demek yeterli.
  - Sesli turlarda ajan kısa, konuşma diliyle yanıt verir; kod blokları okunmaz, ekranda gösterilir.
  - İlk turdan sonra konuşmanın bitişinden ilk sesli yanıta ~1,5 sn (Qwen3.8-35B-A3B, Strix Halo).
- **Düşünme aç/kapat** mesaj kutusunun altında: düşünebilen modellerde (Qwen3, Gemma 4 …) akıl yürütmeyi tek tıkla açar.
- **Model seçici** mesaj kutusunun altında: yerel modeller boyut, kuantizasyon ve görsel desteğiyle listelenir;
  seçilen model hemen yüklenir. Modeli durdurma ve Model Merkezi'ne geçiş de buradan.
- **Token ve hız bilgisi:** her yanıtın altında girdi (bağlam) ve çıktı tokenları, ortalama üretim hızı (token/sn) ve
  süre; ayrıntıda istem işleme hızı, önbellekten gelen tokenlar ve model adımı sayısı. Mesaj kutusunun altında son
  turun özeti ve bağlam doluluğu. Bilgiler sohbet geçmişinde saklanır.
- **Model Merkezi'nde canlı arama:** yazmaya başlar başlamaz bu bilgisayardaki eşleşen modeller ve Hugging Face'teki GGUF
  depoları listelenir; eşleşen kısımlar vurgulanır.

### İyileştirmeler ve düzeltmeler
- Ses paketine **Whisper small** eklendi: Türkçe konuşma tanıma base modele göre belirgin biçimde daha doğru.
- "Sesle yaz" kaydı 16 kHz WAV olarak gönderiliyor; ffmpeg kurulu olmayan Windows'ta da yazıya çevriliyor (WebM çözülemiyordu).
- Bir görev hatayla bittiğinde hata mesajı, sohbet yeniden yüklenince kayboluyordu; artık kalıcı.
- Masaüstü penceresi kapatılırken oluşan "cannot move state from Destroyed" çökmesi giderildi.
- Model sunucusu beklenmedik şekilde kapanırsa son günlük satırları `logs/feride.log`'a yazılıyor (yeniden başlatmada kaybolmuyor).
- Uzak uç noktalarda (Ollama, LM Studio, vLLM …) üretim hızı akış süresinden hesaplanıyor.
- macOS: izin denetiminde geçici klasörler (`/var/folders`) artık hassas sayılmıyor; CI üç platformda.

## beta v5.4 (5.4.0-beta.1) — Rust'a geçiş

FerIDE baştan yazıldı. Flutter + Dart + Python yerine tek bir Rust programı: çekirdek, yerel sunucu ve WebView arayüz.

### Mimari
- **Rust çekirdek** (`feride-core`): model yönetimi, ajan, araçlar, izinler, MCP, skill, hafıza, kurulum.
- **Tek çalıştırılabilir dosya** (`feride.exe` / `feride`): masaüstü penceresi, başsız sunucu (`feride serve`), tanı (`feride doctor`), kurulum (`feride setup`).
- **Arayüz** WebView'de (Windows: WebView2) çizilir; arayüz çökse de ajan ve model çalışmaya devam eder.
- Veri klasörü değişmedi (`~/.feride`): modeller, skill'ler, MCP ayarları ve llama.cpp kurulumu olduğu gibi kullanılır; v5.3.8 hafıza kayıtları otomatik taşınır.

### Windows'ta düzeltilen sorunlar
- Ajan komutları **Git Bash** ile çalışıyor (modellerin yazdığı bash komutları artık hata vermiyor). Git yoksa taşınabilir sürümü kullanıcı klasörüne kuruluyor.
- FerIDE kapanınca/çökünce **llama-server, MCP ve ses sunucuları da kapanıyor** (İş Nesnesi). GPU belleği ve portlar açık kalmıyor.
- `npx`, `uvx` gibi `.cmd` komutları doğru çalıştırılıyor: MCP sunucuları Windows'ta başlıyor.
- Python alt süreçleri UTF-8'e zorlanıyor; Türkçe karakterler MCP/JSON akışını bozmuyor (v5.3.8'de cp1254 yüzünden kopuyordu).
- Konsol pencereleri yanıp sönmüyor; her ses cümlesi ve ölçüm için PowerShell açılmıyor.
- **llama.cpp kurulumu yeniden çalışıyor**: derlemeler artık "ön sürüm" yayınlanıyor; v5.3.8'in kullandığı `releases/latest` adresi derleme döndürmüyordu.
- `feride.exe` C çalışma zamanını statik içeriyor; VC++ kurulu olmayan bilgisayarda da açılıyor.

### Kurulum
- İlk açılışta **kurulum sihirbazı**: llama.cpp (Vulkan/CUDA/HIP/CPU/Metal), Git + Git Bash, uv, Python belge stüdyosu, ses paketi, Node.js, WebView2, VC++ çalışma zamanı.
- Her şey kullanıcı klasörüne kurulur. Yönetici gerektiren işler (VC++ çalışma zamanı, uzun dosya yolları; Linux'ta sistem paketleri) **tek betikte, tek onayla** yapılır ve bir daha sorulmaz.
- İndirmeler doğrulanır (Node.js SHA-256, Hugging Face LFS SHA-256); arşivden dışarı yazma (zip slip) engellenir.

### Ajan
- Araçlar: `read_file`, `write_file`, `edit_file` (CRLF toleranslı), `list_directory`, `glob`, `grep`, `run_command` (arka plan desteği), `process`, `web_search`, `fetch_url`, `todo_write`, `use_skill`, `save_skill`, `remember`, `recall`, `spawn_agent` (keşif/genel alt ajan), `read_document`, `edit_document`, `open_in_system` ve tüm MCP araçları.
- **Plan modu** (salt okunur) eklendi; izin modu görev sürerken değiştirilebilir.
- **Kontrol noktaları:** ajanın değiştirdiği her dosyanın önceki hali saklanır; sohbetten tek tıkla geri alınır.
- **Bağlam sıkıştırma:** bağlam dolunca eski araç çıktıları kısaltılır, gerekirse eski konuşma modelin yazdığı özetle değiştirilir.
- Proje talimatları: çalışma alanındaki `FERIDE.md` / `AGENTS.md` / `CLAUDE.md` otomatik okunur.
- Onay kartında dosya değişikliğinin farkı (diff) gösterilir; reddederken ajana not yazılabilir.
- Döngü tespiti, görsel girdi (mmproj), düşünme modu, yerel olmayan OpenAI uyumlu uç nokta desteği.

### Güvenlik
- Yerel sunucu yalnızca `127.0.0.1`'i dinler; her açılışta yeni jeton, `Origin` denetimi, sıkı CSP.
- Yıkıcı komut listesi Windows komutlarıyla genişletildi (`format`, `diskpart`, `vssadmin delete`, `bcdedit`, `rd /s C:\` …).
- Ajan FerIDE'nin kendi ayar/sır dosyalarını değiştiremez; `.ssh`, `.aws`, başlangıç klasörleri her modda onaya tabi.
- Yerel ağ / loopback adreslerine istek her modda onaya tabi (SSRF); yönlendirmeyle yerel ağa geçiş engellenir.
- Web, belge ve MCP çıktıları modele `<untrusted_content>` olarak verilir (istem enjeksiyonuna karşı).
- API anahtarları Windows'ta DPAPI ile şifreli saklanır, arayüze geri gönderilmez.
- Markdown DOMPurify ile temizlenir; dış bağlantılar sistem tarayıcısında açılır.

### Arayüz
- Gezgin (git durumu), arama, CodeMirror düzenleyici, gerçek terminal (ConPTY), model günlüğü, arka plan işlemleri.
- Ajan paneli: akışlı yanıt, düşünce, araç kartları, onaylar, yapılacaklar, görsel ekleme, sesle yazma, sesli yanıt.
- Model Merkezi: yerel modeller, bellek planı önizlemesi, Hugging Face arama ve devam ettirilebilir indirme, görsel adaptörü eşleştirme.
- Ayarlar: izin modu, kabuk, MCP sunucuları, skill'ler, hafıza, ses. Koyu/açık tema, sohbet odak modu.

### Kaldırılanlar
- Flutter, Dart ve derleme gereksinimleri (Flutter SDK, Visual Studio) — son kullanıcıya gerekmiyor.
- `relay8` (USB röle denemeleri) ana projeden çıkarıldı.

### Bilinen eksikler (5.5'e)
- Ses hâlâ isteğe bağlı Python sunucularıyla çalışıyor; sherpa-onnx ile süreç içine taşınacak (yankı engelleme, sesle söz kesme).
- Ekran görüntüsü aracı (`take_screenshot`) henüz taşınmadı.
- İşletim sistemi düzeyinde korumalı alan (AppContainer / bubblewrap), imzalı paketler ve otomatik güncelleme.
