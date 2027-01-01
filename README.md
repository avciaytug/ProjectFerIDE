<img src="ui/img/logo.svg" width="96" alt="FerIDE logosu">

# FerIDE beta v5.4

**FerIDE**, kendi bilgisayarınızda çalışan, Türkçe konuşan, ajan tabanlı bir yapay zeka geliştirme ortamıdır.
Yerel GGUF modellerini `llama.cpp` ile çalıştırır; kod yazar, dosya düzenler, komut çalıştırır, araştırma yapar,
belgelerle çalışır. Verileriniz bilgisayarınızdan çıkmaz.

v5.4, FerIDE'nin **Rust**'a geçtiği sürümdür: tek bir çalıştırılabilir dosya, kendi kendini kuran bağımlılıklar,
Windows, Linux ve macOS'ta aynı davranış.

## Özellikler

- **Ajan:** dosya okuma/yazma/düzenleme, arama, kabuk komutları (Windows'ta Git Bash), web araması, belge ve CAD
  stüdyosu, alt ajanlar, yapılacaklar listesi, kalıcı hafıza, skill'ler, MCP araçları.
- **Claude Code ile:** `feride mcp` MCP sunucusuyla Claude Code ağır işleri (dosya okuma, kod yazma, çeviri, özet)
  FerIDE'nin yerel modeline verir; kendisine yalnızca kısa bir rapor döner, Claude kullanım hakkınız korunur.
  Bkz. [Claude Code ile kullanım](#claude-code-ile-kullanım-mcp-sunucusu).
- **Tarayıcı:** ajan gerçek bir tarayıcı kullanır: JavaScript'li siteler, form doldurma, fiyat ve rezervasyon
  karşılaştırma, giriş yaptığınız hesaplar. Windows'ta tarayıcı FerIDE'nin içinde, Tarayıcı panelinde açılır (WebView2):
  sayfayı orada doğrudan kullanır, hesaplarınıza orada girersiniz; kontrolü istediğiniz an alabilirsiniz. Google gibi
  uygulama içi tarayıcıya girişi kapatan hesaplar için (ve macOS/Linux'ta) bilgisayardaki Chrome / Edge / Brave
  FerIDE'ye ayrılmış bir profille ayrı pencerede açılır; panel onun canlı görüntüsünü gösterir.
- **Bilgisayarı kullanma (Windows):** ajan masaüstü uygulamalarını sizin gibi kullanır: ekrana bakar, gerçek fare
  imleciyle tıklar, yazar, kısayol tuşlarına basar, uygulama açar ve pencereler arasında geçer. Öğeleri Windows'un
  erişilebilirlik altyapısından (UI Automation) okur, ekran görüntüsüne de bakar. Bir şeyin nerede olduğunu tıklamadan
  ekranda daire içine alıp açıklayabilir (öğretme). Ekranın üstündeki panelde ne yaptığı yazar; Esc'e iki kez basarak
  ya da paneldeki "Durdur" ile durdurursunuz; fareyi kullanırsanız ajan bekler. Ajan çalışırken yazmaya devam
  edebilirsiniz: mesajınız görevi durdurmadan bir sonraki adımda ajana öncelikli olarak iletilir. Her sohbette ilk kullanımda izin
  istenir; gönder, sil, satın al gibi işlemler onayınıza gelir ("Tam otonom" modunda yalnızca para harcatanlar sorulur);
  parola alanlarına yazmaz. Web sitelerindeki işleri kendi tarayıcısında yapar, sizin tarayıcınıza siz istemedikçe
  dokunmaz.
- **Telegram'dan görev verme:** telefondaki Telegram'dan yazarak, sesli mesajla ya da fotoğrafla görev verirsiniz;
  ilerleme ve sonuç Telegram'a gelir, onay isteyen işlemleri oradaki düğmelerle onaylarsınız. Kendi botunuzu
  BotFather'da oluşturup Ayarlar → Telegram'da eşleştirirsiniz; yalnızca eşleştirilen hesaplar dinlenir, bilgisayarda
  dışarıya açık bağlantı noktası açılmaz.
- **Zamanlanmış görevler:** "her sabah 9'da haberleri özetle", "her pazartesi rapor hazırla" gibi işleri Feride
  zamanı gelince kendiliğinden yapar (her gün, haftanın günleri, her ay, aralıklarla ya da bir kez). Ayarlar →
  Zamanlanmış görevler'den ya da sohbetten ("Tam otonom" dışında onayınızla) eklenir; sonuç bildirim ve istenirse Telegram ile gelir.
  FerIDE açıkken çalışır; kapalıyken kaçırılan görev bir sonraki açılışta çalıştırılabilir.
- **Güvenlik:** dört izin modu (Plan · Sor · Düzenlemelere izin ver · Tam otonom), yıkıcı komut engeli,
  korumalı yollar, istem enjeksiyonuna karşı güvenilmeyen içerik ayrımı, her değişiklik için geri alma noktası.
  SSH anahtarları, bulut kimlik bilgileri, `.env` ve parola dosyaları ajana her modda sorulmadan okutulmaz.
  Ajan FerIDE'nin kendi program ve ayar dosyalarını hiçbir modda değiştiremez.
  Tarayıcıda ajan şifre, kart ve doğrulama kodu yazamaz. Ödeme ve satın alma gibi para harcatan işlemler, banka
  sitelerindeki onay düğmeleri ve hesap silme her modda onayınıza gelir; gönderme, silme ve indirme gibi öbür işlemler
  "Tam otonom" dışındaki modlarda sorulur.
- **Model Merkezi:** bellek-farkında başlatma planı (GPU / GPU+RAM / MoE uzmanları RAM'de / CPU), Hugging Face'ten
  devam ettirilebilir ve doğrulanmış indirme, görsel adaptörü (mmproj) eşleştirme. Kendi tahmin katmanı (MTP) olan
  modeller bu katmanla daha hızlı çalışır (ör. Qwen3.8 27B saniyede 11 yerine 16-25 token).
- **Orkestratör ve uzman model:** hızlı ana model (ör. Qwen4-35B-A3B, Gemma 4 26B-A4B) sohbeti, notları,
  yapılacaklar listesini ve yönlendirmeyi yapar; derin kod, matematik, bilim ve siber güvenlik işlerini gerektiğinde
  yüklenen güçlü bir uzman modele (ör. Huihui-Qwen3.8-27B) verir. Ayarlar → Model.
- **Uzun görevler:** bağlam dolunca görev durmaz. "Otomatik" bağlam bellek yettikçe 256K'ya kadar büyür, uzun süre
  kullanılmayınca küçülür; büyüyemezse eski konuşma kısaltılır ya da modelin yazdığı bir çalışma özetiyle değiştirilir.
  Bu iş çoğu kez siz ara vermişken yapılır. Sohbet geçmişi silinmez.
- **Beklemeden devam:** modelin okuduğu sohbetler diskte saklanır. Başka bir sohbetten dönünce ya da FerIDE'yi yeniden
  açınca uzun geçmiş baştan okunmaz; yanıt birkaç saniyede başlar.
- **Hep elinizin altında:** FerIDE çalışırken saatin yanında (sistem tepsisinde) simgesi durur; tıklayınca pencere öne
  gelir. Pencereyi **X** ile kapatınca FerIDE tepside çalışmayı sürdürür (Ayarlar → Genel → **Pencere kapatılınca**);
  tamamen kapatmak için simgeye sağ tıklayıp **Çıkış**'ı seçin. Ayarlar → Genel → **Bilgisayar açılınca başlat**
  işaretliyse oturum açtığınızda arka planda, pencere açmadan başlar. Windows'ta pencere açık değilken ekranın üst
  ortasında beliren renkli bir bulutsu Feride'nin durumunu gösterir (yeşil dinliyor, mor çalışıyor, beyaz konuşuyor).
- **IDE:** gezgin, git durumu, CodeMirror düzenleyici, gerçek terminal, model günlüğü.
- **Sohbet:** mesaj kutusunun altında düşünce seviyesi (En az → En yüksek; ayrıca düşünme bütçesi) ve model seçici;
  "hızlı cevap ver", "derin düşün", "maksimum doğruluk" o yanıtın düşünme süresini değiştirir. Her yanıtta girdi/çıktı
  tokenları, token/sn ve sesli okuma düğmesi.
- **Canlı sesli sohbet (isteğe bağlı):** Gemini Live benzeri, araya girilebilen, tamamen yerel sesli konuşma
  (`Ctrl+Shift+V` ya da "Hey Feride" diye seslenerek). "Dur" ya da "sus" deyince hemen susar, onay sorularını sesle
  yanıtlarsınız, uzun işlerde ne yaptığını kısaca söyler. İsterseniz sesinizi tanıtırsınız; o zaman televizyonu ve odadaki
  başkalarını değil yalnızca sizi dinler. Whisper ile sesle yazma, Türkçe sesli yanıt (Feride — Ahenk Cep; erkek ses —
  Piper DFKI).

## Kurulum

**Gereksinimler:** Windows 10/11 (x64), Linux (x64, WebKitGTK 4.1) ya da Apple Silicon Mac.
En az 16 GB RAM önerilir; ekran kartı (Vulkan / Metal) isteğe bağlıdır ama modelleri ve konuşma tanımayı çok hızlandırır.
Yönetici izni gerekmez.

**Nereye kurulacağını siz seçersiniz.** Kurulum sihirbazı iki klasör sorar; ikisi de herhangi bir sürücüde
(C:, D:…) ya da disk bölümünde (`/home`, `/mnt/disk2`…) olabilir, **Değiştir…** ile seçilir ya da elle yazılır:

| Klasör | İçerik | Varsayılan |
|---|---|---|
| **Program klasörü** | `feride.exe` (~25 MB) | Windows `%LOCALAPPDATA%\Programs\FerIDE`, Linux `~/.local/share/feride`, macOS `~/Applications/FerIDE` |
| **Veri klasörü** | modeller, llama.cpp, ses paketi, sohbetler, ayarlar (onlarca GB olabilir) | `~/.feride` (Windows `%USERPROFILE%\.feride`) |

Sihirbaz seçilen sürücüdeki boş alanı gösterir; seçilen klasörde FerIDE verileri varsa (ör. başka bir diske
taşıdığınız modeller) onları tanır ve kullanmaya devam eder. Masaüstü/Başlat menüsü kısayolu ve komut satırından
`feride` olarak çalıştırma isteğe bağlıdır. Sürücü kökü, ev klasörü ve sistem klasörleri seçilemez; bunlar
seçilirse içine bir `FerIDE` klasörü açılır.

### Windows

**Yol 1 — tek komut (önerilen).** Başlat menüsünde "PowerShell" yazıp açın, şu satırı yapıştırıp Enter'a basın:

```powershell
irm https://raw.githubusercontent.com/avciaytug/ProjectFerIDE/main/scripts/install.ps1 | iex
```

En son sürümü indirir, SHA-256 ile doğrular ve **kurulum sihirbazını** açar: klasörleri seçip **Kur**'a basın.
FerIDE "Ayarlar → Uygulamalar" listesine eklenir ve açılır. Zaten kuruluysa sihirbaz açılmaz; bulunduğu yerde
güncellenir.

**Yol 2 — elle.** [Sürümler](https://github.com/avciaytug/ProjectFerIDE/releases) sayfasında en üstteki sürümden
`feride-windows-x64.zip` dosyasını indirin, bir klasöre çıkarın ve `feride.exe`'yi çalıştırın: aynı kurulum
sihirbazı açılır. Kurmadan kullanmak isterseniz sihirbazdaki **Kurmadan, bu klasörden kullan (taşınabilir)**'ı seçin.
FerIDE henüz dijital olarak imzalı olmadığı için Windows "Bilgisayarınız korundu" uyarısı gösterebilir:
**Ek bilgi → Yine de çalıştır**'a tıklayın.

### Linux / macOS

```bash
curl -fsSL https://raw.githubusercontent.com/avciaytug/ProjectFerIDE/main/scripts/install.sh | bash
```

Masaüstü oturumunda kurulum sihirbazı açılır (klasör seçimi Windows'takiyle aynı). SSH/sunucu gibi masaüstü
olmayan oturumlarda sihirbaz açılmaz, varsayılan konumlara kurulur. Ya da
[Sürümler](https://github.com/avciaytug/ProjectFerIDE/releases) sayfasından `feride-linux-x64.tar.gz` /
`feride-macos-arm64.tar.gz` dosyasını indirip açın ve `feride`'yi çalıştırın. Linux'ta pencere için WebKitGTK gerekir
(betik eksikse tek bir `sudo` onayıyla kurar); tepsi simgesi için `libayatana-appindicator3` gerekir. macOS'ta elle indirdiyseniz: `xattr -dr com.apple.quarantine feride`.

### Sihirbazsız (otomatik) kurulum

Klasörler ortam değişkenleriyle verilirse sihirbaz açılmaz:

```powershell
$env:FERIDE_INSTALL_DIR = 'D:\FerIDE'; $env:FERIDE_DATA_DIR = 'D:\FerIDE-Veri'
irm https://raw.githubusercontent.com/avciaytug/ProjectFerIDE/main/scripts/install.ps1 | iex
```

```bash
curl -fsSL https://raw.githubusercontent.com/avciaytug/ProjectFerIDE/main/scripts/install.sh \
  | FERIDE_INSTALL_DIR=/mnt/disk2/feride FERIDE_DATA_DIR=/mnt/disk2/feride-veri bash
```

`FERIDE_NO_SHORTCUTS=1` kısayol ve PATH eklemez, `FERIDE_NO_LAUNCH=1` kurulumdan sonra açmaz. Aynısı programın
kendisiyle de yapılabilir: `feride install --yes --dir D:\FerIDE --data D:\FerIDE-Veri`.

### İlk açılış

1. **Kurulum sihirbazı** açılır ve bilgisayarınızı tarar. **Seçilenleri kur**'a basın: llama.cpp (model motoru),
   uv, Node.js ve gerekiyorsa taşınabilir Git kurulur (birkaç dakika).
2. **Model indirin:** soldaki çubukta **Model Merkezi** → arama kutusuna yazmaya başlayın (ör. `qwen3`, `gemma`) →
   bir depo seçin → genellikle **Q4_K_M** dosyasını indirin → **Başlat**. FerIDE belleği ölçer ve modeli GPU'ya,
   GPU + RAM'e ya da işlemciye kendisi yerleştirir. Kabaca: 16 GB RAM → 4–8B modeller, 32 GB → 14B ya da 30B-A3B
   (MoE), 64 GB ve üstü → daha büyük modeller.
3. Sağdaki panelden **Feride ile yazışın**. Mesaj kutusunun altından düşünce seviyesini, modeli ve izin modunu
   seçebilirsiniz.
4. **Sesli sohbet (isteğe bağlı):** Ayarlar → Ses → **Kur** (~4,4 GB; konuşma tanıma, Feride'nin sesi). Ardından
   mesaj kutusundaki **Canlı** düğmesi ya da `Ctrl+Shift+V`.

### Güncelleme ve kaldırma

- **Otomatik güncelleme:** kurulu FerIDE açıkken GitHub'daki yeni sürümleri denetler (açılıştan 1 dakika sonra,
  sonra 6 saatte bir). Yeni sürümü arka planda indirir, SHA-256 ile doğrular, bu bilgisayarda çalıştığını sınar ve
  kurar; çalışmanız kesilmez. Durum çubuğunda **Güncelleme hazır** belirince tıklayıp yeniden başlatın (yüklü model
  yeni sürümde yeniden yüklenir) ya da FerIDE'yi tamamen kapatıp açınca (tepsi simgesi → **Çıkış**) yeni sürüm gelir.
  Ayarlar → Genel → **Güncellemeler**'den kapatılabilir. Kapalıyken FerIDE yalnızca yeni sürüm olup olmadığına bakar (durum çubuğunda
  "Yeni sürüm …"); siz **İndir ve kur**'a basmadan hiçbir şey indirilmez. Komut satırından `feride update`.
- **Windows Akıllı Uygulama Denetimi yeni sürümü engellerse:** FerIDE henüz dijital olarak imzalı olmadığından Windows
  yeni bir sürümü tanımayıp engelleyebilir. Çalışan sürüm korunur, Ayarlar'da nedeni ve **Yeniden dene** düğmesi
  görünür; otomatik güncelleme aynı sürümü 3 gün boyunca yeniden indirmez.
- **Elle güncelleme:** kurulum komutunu yeniden çalıştırın; FerIDE bulunduğu yerde güncellenir, ayarlar, modeller ve
  sohbetler korunur.
- **Kaldırma** (üç yoldan biri):
  - **Windows:** Ayarlar → Uygulamalar → Yüklü uygulamalar → **FerIDE** → **Kaldır**.
  - **FerIDE içinden:** Ayarlar → Genel → Kurulum → **FerIDE'yi kaldır…**
  - **Komut satırı:** `feride uninstall` (Linux'ta uygulama menüsünde FerIDE'ye sağ tıklayıp **FerIDE'yi kaldır**).

  Program, kısayollar, otomatik başlatma, PATH girdisi ve "Uygulamalar" kaydı silinir. Modeller ve sohbetler varsayılan olarak
  **yerinde kalır** (yeniden kurunca kaldığınız yerden devam edilir); kaldırırken "verileri de sil" seçilirse
  (`feride uninstall --purge`) yalnızca FerIDE'nin oluşturduğu dosyalar silinir, veri klasörüne sizin koyduğunuz
  başka dosyalara dokunulmaz.

### Sorun giderme

- **"llama-server.exe — Bozuk Görüntü … 0xc0e90002" hatası (Windows 11):** Windows'un *Akıllı Uygulama Denetimi*
  (Smart App Control) açık ve dijital olarak imzalanmamış programları engelliyor; FerIDE'nin model motoru llama.cpp
  henüz imzalı değil. **Windows Güvenlik → Uygulama ve tarayıcı denetimi → Akıllı Uygulama Denetimi ayarları →
  Kapalı** yapın ve FerIDE'yi yeniden başlatın. FerIDE bu durumu kendisi de algılayıp açıklar. Windows'un Nisan 2026
  ve sonraki güncellemelerinde bu ayar sonradan yeniden açılabilir.
- **Linux'ta "llama-server … çıkış kodu 127 … libssl.so.3" hatası (Ubuntu/Kubuntu 26.10):** v5.4.44'ten itibaren FerIDE
  eksik kitaplığı kendisi tamamlar. Eski sürümde terminalde `sudo apt install libssl3t64` çalıştırıp kurulumu yeniden
  deneyin.
- **Kurulum "Uygulama Denetimi ilkesi bu dosyayı engelledi" diyorsa:** Akıllı Uygulama Denetimi, imzasız ve henüz
  tanımadığı yeni FerIDE sürümünü çalıştırmıyor. Kurulum betiği bunu algılayıp açıklar ve Windows Güvenlik'in ilgili
  sayfasını açar: **Akıllı Uygulama Denetimi ayarları → Kapalı** yapıp kurulum komutunu yeniden çalıştırın.
- **Microsoft Defender FerIDE'yi "Trojan:Win32/…!ml" diye karantinaya aldıysa:** sonu `!ml` ile biten adlar,
  imzasız yeni programlarda görülebilen makine öğrenmesi tahminleridir. Bilinen bir virüs imzası değildir. Windows
  Güvenlik → Virüs ve tehdit koruması → Koruma geçmişi → ilgili kayıt → Eylemler → Geri yükle. Dosyayı Microsoft'a
  yanlış alarm olarak da bildirebilirsiniz: https://www.microsoft.com/en-us/wdsi/filesubmission. Modelleriniz ve
  sohbetleriniz veri klasöründe durur, silinmez.
- **"Bu uygulamanın bir kısmı engellendi … ggml-cpu-….dll" bildirimleri:** llama.cpp her açılışta bütün işlemci
  çeşitlerini (`ggml-cpu-*.dll`) deneyip en uygununu seçer; Akıllı Uygulama Denetimi bunlardan bazılarını engelleyip
  bildirim gösterir. FerIDE (beta.18'den itibaren) ilk donanım ölçümünde bu bilgisayarda kullanılan çeşidi bulur,
  gerisini llama.cpp klasöründeki `kullanilmayan` alt klasörüne taşır; bildirimler kesilir. Motor çalıştığı sürece
  FerIDE ayrıca uyarı göstermez.
- **Windows'ta Linux komutunu (`curl … | bash`) çalıştırdıysanız:** betik Windows'u algılayıp Windows kurulumuna
  geçer; yine de Windows'ta PowerShell komutunu kullanın.
- **Tanı:** `feride doctor` bağımlılıkları, donanımı, modelleri ve Akıllı Uygulama Denetimi durumunu gösterir.
  Günlükler: `~/.feride/logs/`.

### Gizlilik

Modeller, konuşma tanıma ve ses tamamen bu bilgisayarda çalışır; sohbetleriniz hiçbir sunucuya gönderilmez.
İnternet yalnızca kurulumda, model indirirken, ajandan web araması / sayfa okuma / tarayıcı kullanımı istediğinizde
ve güncelleme denetiminde (GitHub'ın sürüm listesi; hiçbir kullanıcı verisi gönderilmez, Ayarlar'dan kapatılabilir)
kullanılır. Tarayıcı profili (çerezler, oturumlar) yalnızca bu bilgisayarda, veri klasöründe durur.

### Kaynaktan derleme

Gereksinimler: Rust 1.89+ (`rustup`), Windows'ta Visual Studio Build Tools (C++), Linux'ta
`libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev`.

```bash
cargo build --release
./target/release/feride            # masaüstü
./target/release/feride doctor     # tanı
./target/release/feride serve --open   # başsız: tarayıcıdan
```

## Claude Code ile kullanım (MCP sunucusu)

Claude Code (ya da başka bir MCP istemcisi) ağır işleri FerIDE'ye devredebilir. Dosya okuyup özetleme, çeviri, kod
yazma ve düzenleme, komut çalıştırma bilgisayarınızdaki yerel modelde yapılır; Claude'a yalnızca kısa bir rapor döner.
Böylece Claude Pro/Max kullanım hakkınız daha geç dolar. API anahtarı gerekmez: Claude Code planlar ve yönetir, işi
FerIDE yapar.

**1. FerIDE'yi açın** (masaüstü uygulaması ya da `feride serve`) ve bir model seçin. MCP sunucusu kendi başına model
çalıştırmaz, açık FerIDE'ye bağlanır. FerIDE açık değilse araçlar bunu açıkça söyler.

**2. Claude Code'a ekleyin** (bir kez; bütün projelerde geçerli):

```powershell
claude mcp add --scope user feride -- feride mcp
```

Linux ve macOS'ta da komut aynıdır. `feride` komut satırında bulunamıyorsa (kurulumda PATH kaydı seçilmediyse) tam
yolunu yazın, ör. Windows'ta `claude mcp add --scope user feride -- "$env:LOCALAPPDATA\Programs\FerIDE\feride.exe" mcp`.
Yalnızca bir proje için `--scope project` kullanın (proje klasöründeki `.mcp.json`'a yazılır). Yapılandırması JSON
olan istemciler (Claude Desktop, `.mcp.json`) için:

```json
{
  "mcpServers": {
    "feride": { "command": "feride", "args": ["mcp"] }
  }
}
```

Kurulu FerIDE'nin veri klasörü kendiliğinden bulunur. FerIDE'yi `FERIDE_HOME` ile başka bir klasörde
çalıştırıyorsanız aynı değeri sunucuya da verin: `"env": {"FERIDE_HOME": "D:\\FerIDE-Veri"}`.

**3. Kullanın.** Claude Code'da `/mcp` bağlantıyı gösterir. Claude araçları kendisi seçer; isterseniz açıkça
söyleyin: "Bu dosyaları feride_sor ile özetlet", "Testleri düzeltme işini FerIDE'ye ver".

| Araç | Ne yapar |
|---|---|
| `feride_gorev` | FerIDE ajanına görev verir: yeni sohbet açar (`oturum` ile var olan sohbette sürdürür, `klasor` ile çalışma klasörünü seçer). `bekle_sn` kadar bekler (varsayılan 50): görev biterse kısa rapor, bitmezse oturum kimliği döner. |
| `feride_gorev_durum` | Görevi bekler (`bekle_sn`, en çok 1800), durumunu bildirir ya da durdurur (`durdur: true`). `oturum` verilmezse Claude Code'un son görevlerini listeler. |
| `feride_sor` | Araçsız, hızlı tek soru: çeviri, özet, kısa yanıt. `dosyalar` ile verilen metin dosyalarını FerIDE kendisi okur; Claude dosya okumak için kullanım hakkı harcamaz. |

- **Rapor kısadır:** ajanın son yanıtı (en çok ~300 kelime, uzun kod blokları kısaltılır), değişen dosyaların
  yalnızca yolları; görev sürüyorsa son adımlar, yapılacaklar ve onay bekleyen işlemler. Dosya içerikleri Claude'a
  gönderilmez; tamamı FerIDE'deki sohbette durur.
- **Güvenlik:** FerIDE'nin izin modu aynen geçerlidir (Plan · Sor · Düzenlemelere izin ver · Tam otonom). MCP sunucusu
  hiçbir onayı veremez. Onay gereken bir işlem çıkınca FerIDE tıklanabilir bir bildirim gösterir, Claude'a dönen
  raporda da "ONAY BEKLENİYOR" yazar; onayı siz FerIDE'de verirsiniz. Claude Code'un başlattığı sohbetler listede
  **Claude Code** etiketiyle görünür. Claude Code'da çağrıyı durdurursanız FerIDE'deki görev de durur. `feride_sor`
  parola ve anahtar dosyalarını (`.env`, `.ssh`, `*.pem`…) ve FerIDE'nin kendi ayar dosyalarını okumaz. Sunucu
  yalnızca bu bilgisayardaki FerIDE'ye bağlanır (127.0.0.1, her açılışta değişen jeton).
- **Uzun görevler:** Bazı istemciler (ör. Claude Desktop) 60 saniyeden uzun araç çağrılarını keser; varsayılan
  bekleme bu yüzden 50 sn'dir. Claude Code'da uzun işlerde `feride_gorev_durum`'a `bekle_sn` olarak 300–900 vermek
  sık sık sormaktan daha az kullanım harcar. Gerekirse istemcinin araç zaman aşımını `MCP_TOOL_TIMEOUT`
  (milisaniye) ortam değişkeniyle artırın. FerIDE'de bir görev çalışırken `feride_sor` sıraya girer: yerel model aynı
  anda tek istek işler.

## Komut satırı

| Komut | Görev |
|---|---|
| `feride` | Masaüstü uygulaması |
| `feride --background` | Masaüstü uygulaması, pencere açmadan: yalnızca sistem tepsisindeki simge görünür (bilgisayar açılınca böyle başlar) |
| `feride serve [--port N] [--open]` | Başsız sunucu; arayüze tarayıcıdan bağlanılır |
| `feride doctor` | Bağımlılık, donanım, model, MCP ve skill durumu |
| `feride setup [llama git uv node pydocs voice]` | Eksikleri kurar |
| `feride install [--dir D] [--data D] [--yes]` | Kurulum sihirbazı; `--yes` ile sormadan kurar (`--no-shortcuts`, `--no-path`, `--no-launch`) |
| `feride uninstall [--purge] [--yes]` | Kaldırır; `--purge` modelleri ve sohbetleri de siler |
| `feride update [--check]` | GitHub'daki yeni sürümü indirip kurar; `--check` yalnızca denetler |
| `feride mcp` | MCP sunucusu (stdio): Claude Code gibi istemciler açık FerIDE'ye görev verir. Elle çalıştırılmaz; istemciye eklenir (bkz. [Claude Code ile kullanım](#claude-code-ile-kullanım-mcp-sunucusu)) |

## Veri klasörü

Varsayılan `~/.feride` (Windows: `%USERPROFILE%\.feride`, v5.3.8 ile aynı); kurulumda başka bir sürücü ya da
klasör seçilebilir. Seçim program klasöründeki `install.json`'da saklanır; `FERIDE_HOME` ortam değişkeni her
ikisinin de önüne geçer. Kullanılan klasör Ayarlar → Genel'de ve `feride doctor`'da görünür.

| Yol | İçerik |
|---|---|
| `config.toml` | Ayarlar |
| `models/` | GGUF modeller (`models/mmproj/` görsel adaptörleri) |
| `skills/` | Skill'ler (`SKILL.md`) |
| `sessions/` | Sohbetler (JSONL) ve geri alma noktaları |
| `memory.db` | Kalıcı hafıza |
| `mcp_config.json` | MCP sunucuları |
| `voice_print.bin` | Sesinizin izi (tanıttıysanız; ses kaydı içermez, başka kullanıcı hesapları açamaz) |
| `schedules.json` | Zamanlanmış görevler |
| `telegram.json` | Telegram bağlantı durumu (bot anahtarı burada değil, şifreli saklanır) |
| `browser/webview/` | FerIDE'nin içindeki tarayıcının oturumları ve çerezleri (Windows) |
| `browser/profile/` | Ayrı pencerede açılan tarayıcının (Chrome/Edge/Brave) FerIDE profili |
| `bin/llama-cpp/`, `tools/` | llama.cpp, Git, Node.js, uv |
| `logs/` | Günlükler |

## Proje yapısı

```
crates/feride-core   Rust çekirdek (model, ajan, araçlar, güvenlik, MCP, kurulum)
crates/feride-app    Masaüstü penceresi, yerel sunucu, komut satırı
crates/feride-voiceprint  Ses izi: sözü kimin söylediğini bulan küçük ağ
ui/                  Arayüz (HTML/CSS/JS, derleme adımı yok; ikiliye gömülür)
resources/           Gömülü kaynaklar: Python belge/ses betikleri, varsayılan skill'ler
docs/                Mimari ve güvenlik belgeleri
scripts/             Kurulum betikleri
```

Ayrıntılar: [docs/MIMARI.md](docs/MIMARI.md) · Değişiklikler: [CHANGELOG.md](CHANGELOG.md)
