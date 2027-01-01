# FerIDE beta v5.4 — Mimari

v5.4, FerIDE'nin Flutter + Python + Dart sürümünden (v5.3.8) **Rust çekirdeğe** geçtiği ilk sürümdür.
Amaç: her işletim sisteminde aynı davranan, kurulumu kendi yapan, çökmeye dayanıklı ve güvenli bir yerel yapay zeka IDE'si.

## Genel görünüm

```
┌──────────────────────────── feride (tek çalıştırılabilir dosya) ────────────────────────────┐
│                                                                                              │
│  Masaüstü kabuğu (tao + wry)          Yerel sunucu (axum, 127.0.0.1, rastgele port + jeton)  │
│  WebView2 / WKWebView / WebKitGTK ───►  /            arayüz dosyaları (gömülü)               │
│                                        /ws           JSON-RPC + olay akışı (WebSocket)       │
│                                              │                                               │
│                                              ▼                                               │
│                                     feride-core (kütüphane)                                  │
│   ┌──────────┬──────────┬───────────┬──────────┬──────────┬──────────┬──────────┬─────────┐  │
│   │ llama    │ hub      │ agent     │ mcp      │ skills   │ memory   │ terminal │ deps    │  │
│   │ sunucu   │ HF arama │ döngü,    │ stdio    │ SKILL.md │ SQLite + │ PTY      │ kurulum │  │
│   │ yönetimi │ indirme  │ araçlar,  │ istemci  │ dizini   │ FTS5     │ (ConPTY) │ ve tanı │  │
│   │ planlayıcı│ (devam) │ izinler   │          │          │          │          │         │  │
│   └────┬─────┴──────────┴───────────┴────┬─────┴──────────┴──────────┴──────────┴─────────┘  │
│        │  İş Nesnesi (Windows) / süreç grubu (Unix): FerIDE kapanınca hepsi kapanır          │
└────────┼────────────────────────────────────┼────────────────────────────────────────────────┘
         ▼                                    ▼
   llama-server (llama.cpp)          MCP sunucuları, ajan komutları, isteğe bağlı Python
                                     (belge stüdyosu, ses) — hepsi kullanıcı klasöründe
```

## Neden bu tasarım?

| Sorun (v5.3.8) | v5.4'teki çözüm |
|---|---|
| Ajan, model ve arayüz tek Flutter sürecindeydi; GPU belleği bitince arayüzle birlikte ajan da çöküyordu. | Arayüz WebView'in ayrı sürecinde çizilir. Çekirdek Rust sürecinde kalır. Arayüz çökse de ajan ve model sürer. |
| Windows'ta ajan komutları PowerShell'de çalışıyordu; modellerin yazdığı bash komutları hata veriyordu. | Windows'ta **Git Bash** (yoksa kurulumda taşınabilir Git indirilir), yoksa PowerShell. Ajan hangi kabukta olduğunu sistem talimatından bilir. |
| FerIDE kapanınca/çökünce llama-server ve Python sunucuları açık kalıyordu (GPU belleği ve port dolu). | Her alt süreç bir **İş Nesnesi**'ne (Job Object, "kapanınca öldür") bağlanır. Unix'te süreç grubu + `PDEATHSIG`. |
| Windows'ta süreç denetimi körtü (`_pidAlive` her zaman `true`). | Süreçler çekirdekte tutuluyor; PID tahmini yok. |
| Her TTS cümlesi ve RAM ölçümü için yeni bir PowerShell açılıyordu (yüzlerce ms). | Ses arayüzde (WebView) çalınıyor; ölçümler `sysinfo` ile süreç içinde. |
| `npx` gibi `.cmd` komutları Windows'ta doğrudan başlatılamıyordu (MCP sunucuları açılmıyordu). | Komut çözümleyici `.exe/.cmd/.bat` uzantılarını PATH'te arar, `.cmd`'yi `cmd /C` ile çalıştırır. |
| Kurulum Flutter + Visual Studio + Python derlemesi istiyordu (20-40 dk). | Tek dosya. İlk açılışta kurulum sihirbazı eksikleri tespit edip kullanıcı klasörüne kurar. |
| Sohbetler her token'da bütün JSON yeniden yazılarak saklanıyordu. | Oturum başına salt-ekleme **JSONL** günlüğü (çökmede kayıp yok). |
| Ajan kendi izin ayarlarını değiştirebilirdi. | FerIDE yapılandırması, sırlar ve `.ssh` gibi hassas yollar korumalı. |

## Modüller (`crates/feride-core/src`)

| Modül | Görev |
|---|---|
| `paths` | Veri dizini: `~/.feride` (v5.3.8 ile aynı; modeller, skill'ler, MCP ayarı yerinde kalır). |
| `config` | `config.toml` ayarları; atomik kayıt. Bozuk bir değer yalnızca kendisi varsayılana döner (`Settings::salvage`; dosyanın yedeği `config.toml.bozuk`). |
| `secrets` | API anahtarları: Windows'ta DPAPI ile şifreli, Unix'te 0600 izinli dosya. |
| `proc` | Alt süreç başlatma: gizli pencere, İş Nesnesi/süreç grubu, ağaç halinde sonlandırma, `.cmd` çözümleme, araç PATH'i. |
| `shell` | Kabuk tespiti (Git Bash / PowerShell / bash / zsh). |
| `hardware` | RAM, çekirdek, GPU belleği (`llama-server --list-devices`), paylaşımlı bellek tespiti. |
| `gguf` | GGUF başlık okuyucu: mimari, katman, KV ihtiyacı, MoE uzman boyutu. |
| `planner` | Bellek-farkında başlatma planı (v5.3.8'den birebir taşındı, testleriyle). |
| `llama` | llama-server yaşam döngüsü: sağlık denetimi, günlük, çökme nedeni; MTP (`--spec-type draft-mtp`) destekleniyorsa açılır, açılamazsa MTP'siz yeniden denenir. `Core` iki yönetici tutar: ana model (`llama`, olaylar `model.*`) ve uzman model (`expert`, olaylar `expert.*`; `Core::expert_llm`, `pick_expert`, `suggest_orchestrator`). Sunucu her başlatmada rastgele bir anahtar ister (`LLAMA_API_KEY`) ve yabancı `Origin`'i geri çevirir; istemci `LlamaManager::client`'tan alınır. |
| `kv` | Modelin okuduğu sohbetin (KV durumu) diskte saklanması (`<veri>/cache/kv`). llama-server tek yuvalıdır; başka bir sohbete geçince ya da kapanınca okunan silinirdi. Saklananlar: **temel** (istemin her sohbette aynı olan başı) ve **sohbetler**. Sunucuya giden her istek `Keeper::enter`'dan geçer: yuvadaki, diskteki sohbet ya da temelden en çok işe yarayan kullanılır. Hangi durumun hangi isteğe yaradığını mesaj özetleri (`Trail`) ve sunucunun kontrol noktalarının tahmini (`Rewind`, `Point`) söyler: yinelemeli (Qwen 3.5+) ve kayan pencereli (Gemma) modeller yalnızca bu noktalara dönebilir, sohbetin modele gitmiş kısmı değişirse tamamı baştan okunur. Sınırlar: dosya başına 6 GiB, toplam 12 GiB ya da boş diskin beşte biri, 30 gün; yüklenen durumla sunucu iki kez çökerse diskten yükleme bir gün bırakılır (FerIDE'nin kapanması çökme sayılmaz). Disk kullanılamasa da yuva izlenir. |
| `hub` | Hugging Face arama, devam ettirilebilir indirme, SHA-256 doğrulama. |
| `deps` | Bağımlılık tespiti ve kurulumu; yönetici isteyen işler **tek seferde** toplanır. |
| `llm` | OpenAI uyumlu akışlı istemci; yerel araç çağrısı ayrıştırma (`<tool_call>`). |
| `agent` | Ajan döngüsü, araçlar, izin katmanı, düşünce seviyesi (`thinking.rs`: ayardaki seviye/bütçe + mesajdaki "hızlı cevap ver / derin düşün / maksimum doğruluk" + sesli tur sınırı), orkestratör + uzman (`run_expert`, `uzmana_danis` aracı), bağlam yönetimi (`context.rs`: sunucunun gerçek token sayısıyla ölçüm, görev içinde kısaltma/özet, geçmişi silmeyen `compaction` kaydı; **sohbetin modele gitmiş kısmı hiçbir zaman değiştirilmez, istem yalnızca sonuna uzar** (tek istisna: bir kez gösterilen görsel sonraki istekte düşer, `drop_seen_images`); sıkıştırma en çok ~60 sn'de yeniden okunacak kadar bırakır; okunmuş hali yitmiş uzun sohbette ve sesli turda modele danışmadan kısaltma `shorten`; bağlamın %70'i dolan sohbeti kullanıcı ara verince toparlama `tidy`; Otomatik bağlamı büyütme `Core::grow_context` (en çok 262.144), boştayken küçültme `shrink_context`), sistem istemi (`prompt.rs`: önce her sohbette aynı bölümler, sonra sohbete özel olanlar; sohbet sürerken değişmez, değişiklikler sıradaki mesaja `[FerIDE bilgisi]` olarak eklenir), ön hazırlık (`prewarm`), alt ajan, kontrol noktaları; `report.rs`: dışarıdan verilen görevlerin kısa raporu ve bekleme (`feride mcp`). |
| `sessions` | JSONL oturum günlüğü, başlık, sohbetin sistem istemi (`prompt.json`), yapılacaklar, geri alma noktaları. Arayüz geçmişi parça parça alır (`page`; büyük görseller `chat.image` ile ayrıca). |
| `skills` | `SKILL.md` dosyaları tek doğru kaynak; veritabanı kopyası yok. |
| `memory` | Aegis hafıza: SQLite + FTS5 (v5.3.8 deneyimleri taşınır). |
| `mcp` | MCP stdio istemcisi: başlatma, araç listesi, çağrı, `roots`, `ping`. Kapanan sunucu sıradaki çağrıda yeniden başlar. Tanımlar uzunsa modele tek bir `mcp` aracı verilir (`specs`, `resolve`). Bilinen araçlar `cache/mcp_tools.json`'da durur: sunucular açılırken istem değişmez. |
| `mcp_server` | MCP stdio **sunucusu** (`feride mcp`): Claude Code gibi istemciler için açık FerIDE'ye bağlanan ince köprü (aşağıda). |
| `ask` | Araçsız tek soru (`llm.ask`, MCP aracı `feride_sor`): dosyaları FerIDE okur (gizli dosyalar hariç), modele doğrudan gider. |
| `voice` | Konuşma tanıma ve seslendirme sunucularının denetimi: whisper.cpp (ekran kartı; Windows'ta yalnızca özeti bilinen özgün dosya), Python faster-whisper (işlemci; ekran kartı meşgulken) ve Türkçe TTS. Sunucular rastgele anahtar ister, kapanınca kendiliğinden yeniden açılır. Konuşma algılama (`vad.js`: Silero VAD, düz JavaScript), yazıya çevirme sırası (aynı anda tek iş, bekleyenler tek kayıtta; `live.js` `nextBatch`), sözün bitip bitmediği (`sentenceState`), Feride'ye mi söylendiği (`addressee`), net olmayan seste, konuşma akışı dışında, gürültülü ortamda ve izin sorulurken dilin de sorulması (`transcribe`; Türkçe olmayan ortam sesi mesaj olmaz, `voice::not_the_user`), yankı denetimi ve ses çalma arayüzdedir (`ui/js/views/live.js`, `audio.js`, `voicecmd.js`; denemeleri `scripts/live_test.mjs`, `voicecmd_test.mjs` ve `ses_test.mjs`). |
| `speaker` | Kullanıcının sesini ötekilerden ayırma (isteğe bağlı). Ses izi `<veri>/voice_print.bin`'dedir (`secrets` gibi: Windows'ta DPAPI ile şifreli, Unix'te 0600 izinli); hesap `crates/feride-voiceprint`'tedir (ReDimNet2, saf Rust; sonunda Türkçeye ve ev gürültüsüne uyarlayan bir dönüşüm, bkz. `scripts/ses_izi_uyarlama.py`; ağırlıklar programın içinde, `model/ses-izi.bin` olmadan derlenirse özellik arayüzde görünmez). Karar yazıya çevirmenin yanında verilir, önünde değil: `voice.transcribe` metnin yanında `who` (`me`, `unsure`, `other`) döndürür, ne yapılacağına arayüz karar verir ve atladığını ekranda gösterir. |
| `flights` | Modele giden süren istekler ve sesli sohbete ayırma: canlı sohbet sürerken öbür görevler bekler, kullanıcının yazdığı mesaj beklemez. |
| `terminal` | Gerçek terminal (ConPTY / PTY) + xterm.js. |
| `fsops` | Gezgin, düzenleyici, arama ve git durumu için dosya işlemleri. |
| `browser` | FerIDE'nin tarayıcısı, iki motor tek CDP diliyle: **gömülü** (Windows masaüstü; `embedded`: sekmeler pencerenin içinde WebView2 görünümleri, `feride-app/src/webhost.rs` arayüz iş parçacığında oluşturur ve Tarayıcı panelinin alanına yerleştirir, komutlar WebView2'nin DevTools kanalına gider, `Target.*` burada taklit edilir; veri `<veri>/browser/webview`) ve **Chrome** (ayrı pencere, `<veri>/browser/profile`: WebSocket CDP, canlı görüntü akışı ve panel girdisi, kontrolsüz hesap giriş penceresi). Ortak: sekmeler, sayfa betiği (`page.js`, yalıtılmış dünyada: numaralı öğeli metin görüntüsü, tıklama noktası, yazma hazırlığı), güvenlik kuralları (`safety`). Ajan aracı: `agent/browse.rs`. |
| `agent/computer` | Bilgisayarı kullanma (`computer` aracı, Windows): `win.rs` pencereler, GDI ekran görüntüsü, UI Automation öğeleri (önbellekli `FindAllBuildCache`), `SendInput` fare/klavye (ekran başına DPI farkında); `overlay.rs` kendi iş parçacığında ekran üstü panel, işaretler ve düşük düzey kancalar; `imp.rs` akış (izin, bakış → numaralı öğeler + görüntü → ekran koordinatı dönüşümü, imleci yumuşak götürme, devralınca bekleme, hassas işlem onayı). Görüntü PNG olarak kodlanır (`flate2`), en çok 1280×800. |
| `autostart` | Bilgisayar açılınca başlatma: Windows'ta Görev Zamanlayıcısı'nda kullanıcıya özel "oturum açılınca" görevi (`winint::logon_task_*`, COM; eklenemezse `HKCU\…\Run`), çünkü Gezgin Run kayıtlarını geciktiriyor ve `Zone.Identifier` taşıyan ya da `RUNASADMIN` işaretli programı sessizce atlıyor. Eski Run kaydı ilk açılışta göreve taşınır (`upgrade`). `RUNASADMIN` işaretini görev de aşamaz (0x800702E4): Ayarlar uyarır ve kaldırır; en yüksek yetkili görev bilerek eklenmez (kullanıcının yazabildiği bir programı onaysız yönetici yapardı). Linux'ta `~/.config/autostart`, macOS'ta LaunchAgent. Durum ayar dosyasında tutulmaz, sistemden okunur. Kayıt FerIDE'yi `--background` ile başlatır. |

## Pencere, tepsi ve logo (`crates/feride-app`)

- **Tepsi simgesi** (`desktop.rs`, `build_tray`): yalnızca asıl süreçte (kurulum sihirbazında ve açık FerIDE'ye bağlanan
  ikinci pencerede yok). Süreç `exit` ile bittiğinden simge çıkmadan önce elle kaldırılır, yoksa Windows'ta ölü simge kalır.
- **Gizli başlangıç** (`--background`): WebView gizli pencerede oluşturulur, odak verilmez (WebView2 hata döner). Tepsi
  simgesi eklenemezse pencere gösterilir. Bu sırada açılan ikinci FerIDE `app.show` isteği gönderir: pencere gizliyse
  gösterilir ve ikinci süreç kapanır, değilse ikinci süreç eskisi gibi yeni bir pencere açar.
- **Durum bulutsusu** (`nebula.rs`, Windows): pencere tepside ya da simge durumundayken ekranın üst ortasında çizilen
  katmanlı, tıklama geçiren pencere (`UpdateLayeredWindow`). Durumu arayüz bildirir (`orb:<durum>`, `lvl:<ses düzeyi>`;
  `ui/js/views/live.js`), ne zaman görüneceğine `Show` karar verir. Görünmezken pencere yoktur ve hiçbir şey çizilmez. Ajanın
  bilgisayar kullanma paneli ekrandayken gizlenir.
- **Tepside dinleme:** WebView2 `awake_args` ile açılır; yoksa Chromium görünmeyen sayfanın zamanlayıcılarını yavaşlatır.
  Linux'ta pencere gizlenirken yalnızca ekrandaki yüzeyi kaldırılır (`show_window`) ve gizlenme/küçültme olayı WebKitGTK'ya
  iletilmez (`keep_page_awake`): WebKit görünmeyen sayfada mikrofonu açmaz.
- **Mikrofon izni:** iki sistemde de yalnızca FerIDE'nin kendi sayfasına, sorulmadan verilir (`allow_microphone`). WebKitGTK
  yanıtlanmayan izin isteğini reddeder.
- **Açılış sırası:** Windows'ta tepsi simgesi ve bulutsu WebView2'den önce konur (`add_tray`). `--background` ile
  başlayınca MCP sunucuları 20 sn sonra açılır. Oturumun açılış zamanı `winint::since_logon`.
- **X:** `window.close_to_tray` açıkken (varsayılan) pencere gizlenir, süreç sürer; tepsi simgesi eklenemediyse ya da
  ayar kapalıysa FerIDE kapanır. Arayüzün "Kapat", güncelleme ve kaldırma istekleri (`app.quit`) her zaman kapatır.
- **Bildirim** (`tray_notice`): arka planda başlayınca ve pencere ilk kez gizlenince Windows bildirimi gösterilir.
  Son otomatik başlangıcın zamanı `run/son-otomatik-baslangic`'ta durur.
- **Logo:** kaynağı `ui/img/logo.svg`, 24 pikselden küçük boylar için `logo-small.svg`. `assets/feride.ico`
  (16–256 piksel) `build.rs` ile `feride.exe`'ye gömülür; Windows'ta pencere ve tepsi simgesi oradan yüklenir. Linux ve
  macOS `feride-core/assets/feride.png`'yi kullanır.

## MCP sunucusu (`feride mcp`)

Amaç, Claude Code'un (bulut modeli) kullanım hakkını korumak: Claude Code planlar ve yönetir, ağır işi FerIDE'nin
yerel modeli yapar, Claude'a yalnızca kısa raporlar döner. Claude Pro'da API kredisi olmadığı için yön Claude Code →
FerIDE'dir.

```
Claude Code ──stdio (satır başına JSON-RPC, MCP)──► feride mcp  (köprü süreç; model çalıştırmaz)
                                                       │  ws://127.0.0.1:<port>/ws?token=…&events=agent
                                                       │  port + jeton: <veri>/run/instance.json
                                                       ▼
                                                açık FerIDE (masaüstü ya da serve)
                                                chat.send · chat.report · chat.stop · chat.sessions · llm.ask
```

- **Durumsuz köprü:** her araç çağrısı kendi WebSocket bağlantısını açar. Bağlantı kapanınca sunucu o bağlantının
  süren isteklerini iptal eder (`server.rs`'teki bağlantı başına `CancellationToken`): bekleme ve `llm.ask` biter.
  `events=agent` ile bağlantı yalnızca ajan olaylarını alır (tarayıcı görüntüleri gelmez).
- **Araçlar:** `feride_gorev` → `chat.send` (`workspace`, `origin: "claude-code"`) + `chat.report`;
  `feride_gorev_durum` → `chat.report` / `chat.stop` / `chat.sessions`; `feride_sor` → `llm.ask` (`ask.rs`).
- **Bekleme sunucuda:** `chat.report {session, wait_secs}` (`agent::report::wait`) tur bitene, istemciye henüz
  bildirilmemiş bir onay isteği çıkana ya da süre dolana kadar bekler. Bildirilen onaylar `Run.reported`'a yazılır;
  istemci aynı onay için art arda sorup kullanım hakkı harcamaz. Uzun beklemede köprü MCP ilerleme bildirimi gönderir
  (ajanın adımları ve 20 sn'de bir "çalışıyor").
- **Kısa rapor** (`agent/report.rs`): son yanıt en çok ~300 kelime (uzun kod blokları kısaltılır), değişen dosyalar
  turun geri alma noktası listesinden (`Sessions::changed_files`, yalnızca yollar), sürüyorsa son adımlar,
  yapılacaklar ve bekleyen onaylar. Turun neden bittiği (`Outcome`) bellekte tutulur.
- **Onaylar:** bekleyen onay kartları `Run.pending`'de tutulur; `chat.load` bunları da verir, böylece sonradan açılan
  sohbette onay kartı görünür. Arayüz başka bir sohbetteki onay isteğini ve Claude Code'un verdiği görevi tıklanabilir
  bildirimle gösterir; oturumun kaynağı `SessionMeta.origin`'de durur.
- **İptal:** istemci `feride_gorev` çağrısını iptal ederse FerIDE'deki görev de durdurulur (izlenmeyen bir ajan
  dosya değiştirmeyi sürdürmesin). `feride_gorev_durum` iptali yalnızca beklemeyi bırakır. İstemci kapanırsa
  (girdinin sonu) süren görevler FerIDE'de sürer.
- **Windows:** sürüm derlemesi GUI alt sistemlidir; `mcp` alt komutu konsola bağlanmaz (standart girdi/çıktı
  istemcinin borularıdır), günlük yalnızca `<veri>/logs/feride-mcp.log`'a yazılır. Standart çıktıya MCP iletisinden
  başka bir şey yazılmaz.

## Güvenlik katmanları

1. **Yerel sunucu:** yalnızca `127.0.0.1`, her açılışta yeni rastgele jeton, `Origin` denetimi, sıkı CSP. Jeton URL'nin `#` kısmında taşınır (sunucu günlüklerine düşmez). Model ve ses sunucuları da her başlatmada yeni bir anahtar ister.
2. **İzin modları:** Plan (salt okunur) · Sor · Düzenlemelere izin ver (varsayılan) · Tam otonom.
3. **Hiçbir modda çalışmayan komutlar:** disk biçimlendirme, `rm -rf /`, kullanıcı klasörünün tamamını silme, `format C:`, `diskpart`, gölge kopya silme, `bcdedit`, fork bomb vb.
4. **Korumalı yollar:** `~/.ssh`, `~/.aws`, `~/.gnupg`, başlangıç klasörleri; FerIDE'nin kendi ayarları, sırları ve programları (`tools`, `resources`, `bin/llama-cpp`, `cache/kv`) hiçbir modda değiştirilemez (`is_protected`, komutlarda `changes_own_files`); depo ayarı ve kancaları (`.git/config`, `.git/hooks`) ve skill klasörü (yazma her modda sorulur). **Okuma:** FerIDE'nin sır dosyası, kullanıcının ses izi ve oturum anahtarı (`run/`) hiçbir modda okunmaz; kimlik bilgisi klasörleri, anahtar (`*.pem`, `id_*`), parola (`.netrc`, `.git-credentials`), `.env` ve çerez dosyaları her modda sorulur (`permissions::read_decision`; `read_file`, `read_document`, `grep`, tarayıcıda `file:`); klasör aramasında atlanır. Bunlara değen komutlar da her modda sorulur (`secret_mention`). "Yalnızca okuyan komut" denetimi satır sonu, tek `&`, PowerShell parantez/küme ifadeleri ve dosya yazan/komut çalıştıran seçenekleri (`rg --pre`, `find -fprint`, `sort -o`, `git branch -D`…) okuma saymaz.
5. **Güvenilmeyen içerik:** web sayfası, belge ve MCP çıktıları modele `<untrusted_content>` içinde verilir; sistem talimatı bunların komut olmadığını belirtir.
6. **Ağ:** ajanın yerel ağ/loopback adreslerine erişimi her zaman onaya tabi (SSRF koruması).
7. **Kontrol noktaları:** ajanın değiştirdiği her dosyanın önceki hali saklanır; tek tıkla geri alınır.
8. **Tarayıcı:** ayrı profil; şifre, kart, IBAN ve doğrulama kodu alanlarına ajan hiçbir modda yazamaz; ödeme, satın alma, gönderme, başvuru, silme, indirme ve kimlik numarası girişi işlemden hemen önce, öğenin o anki hâline göre kullanıcıya sorulur. "Tam otonom" modunda bunlardan yalnızca para harcatanlar, ödeme sayfasındaki düğmeler, banka/ödeme/kripto/bahis sitelerindeki onay düğmeleri, hesap silme (`safety::costly_click`, `costly_key`) ve kimlik numarası girişi sorulur; odaktaki düğmede Enter/Boşluk da tıklama sayılır; tarayıcının iç sayfaları açılamaz; uzaktan kontrol sitelere gizlenmez (hesap girişi kontrolsüz pencerede yapılır).
9. **Markdown:** DOMPurify ile temizlenir; harici bağlantılar sistem tarayıcısında açılır.
9b. **Bilgisayarı kullanma (`agent/computer`, Windows):** sohbet başına ilk kullanımda izin ("Tam otonom"da sorulmaz); plan modunda yalnızca `look`; `open_app` komut riskinde; gönder/sil/satın al adlı öğelere tıklama ve Ctrl/Alt+Enter, Shift+Delete onaya gelir (FerIDE öne gelir, sonra hedef pencere geri alınır), "Tam otonom"da yalnızca para harcatanlar, hesap silme ve banka pencerelerindeki onay düğmeleri (`must_ask`); kullanıcının kendi web tarayıcısında sohbetteki ilk işlem yapılmaz, ajan `browser` aracına yönlendirilir (`own_browser`); parola alanına (UI Automation `IsPassword`), kart ve kimlik numarası yazılmaz; FerIDE'nin kendi pencerelerine (WebView2 alt pencereleri dahil, kök pencerenin süreci) tıklanmaz ve yazılmaz; ekran içeriği güvenilmeyen veri; ekran görüntüleri oturuma yazılmaz. Ekran üstü katman (`overlay.rs`) tıklamaları geçirir, ekran görüntüsüne girmez (`WDA_EXCLUDEFROMCAPTURE`); düşük düzey kancalarla Esc-Esc ve "Durdur" görevi iptal eder, kullanıcının fiziksel (enjekte edilmemiş) fare/klavye girdisi ajanı bekletir.
10. **MCP sunucusu (`feride mcp`):** dışarıdan gelen görevlerde de FerIDE'nin izin modu ve onay kartları aynen
    geçerlidir; köprü hiçbir onayı veremez, onayı kullanıcı FerIDE'de verir. Köprü yalnızca `127.0.0.1`'deki FerIDE'ye
    `instance.json`'daki jetonla bağlanır. `feride_sor` FerIDE'nin ayar, sır ve oturum dosyalarını, kimlik bilgisi
    klasörlerini (`.ssh`, `.aws`…) ve parola/anahtar dosyalarını (`.env`, `*.pem`, `id_*`…) okumaz. İptal edilen
    görev FerIDE'de de durur.

## Kurulum akışı (ilk açılış)

1. `deps` modülü eksikleri listeler: llama.cpp (gerekli), Git/bash, uv + Python ortamı (belge/ses), Node.js (MCP), WebView2, VC++ çalışma zamanı.
2. Yönetici gerektirmeyenler doğrudan `~/.feride/tools` ve `~/.feride/bin` altına kurulur.
3. Yönetici gerektirenler (VC++ çalışma zamanı, uzun dosya yolları; Linux'ta sistem paketleri) **tek bir betikte** toplanır ve tek UAC/pkexec onayıyla çalıştırılır. Sonuç `state.json`'a yazılır; bir daha sorulmaz. VC++ çalışma zamanı bunun dışındadır: sürümü her seferinde dosyasından denetlenir (llama.cpp en az 14.40 ister) ve gerekiyorsa yönetici adımı llama.cpp'den önce yapılır. Açılışta `Deps::self_heal`, eksik ya da açılmayan llama.cpp'yi kullanıcı bir şey yapmadan onarır.
   Linux'ta llama-server'ın istediği ama dağıtımda bulunmayan kitaplık (ör. Ubuntu 26.10'da `libssl.so.3`) `apt-get download` ile
   yöneticisiz alınıp programın yanına konur (`provide_library`); olmazsa ve kurulumu kullanıcı başlattıysa pkexec ile kurulur.

## Yol haritası

| Sürüm | İçerik |
|---|---|
| **5.4** | Rust çekirdek, yeni arayüz, kurulum sihirbazı, ajan + MCP + skill + hafıza, model merkezi, terminal, ses (Python denetimli). |
| 5.5 | Ses: sherpa-onnx ile süreç içinde STT/TTS/VAD, yankı engelleme, sesle söz kesme. |
| 5.6 | İşletim sistemi düzeyinde korumalı alan (AppContainer / bubblewrap / sandbox-exec), imzalı paketler, otomatik güncelleme. |

## Sürüm yayınlama

`main`'e gönderilen `Cargo.toml` sürümünün etiketi yoksa CI, Windows, Linux ve macOS testleri geçince etiketi
oluşturur ve `release.yml`'yi çağırır: paketler derlenir, `CHANGELOG.md`'deki bölümle yayınlanır ve otomatik
güncellemesi açık FerIDE'lere gider. Yayınlanması istenmeyen değişiklikte sürüm numarası artırılmaz.
