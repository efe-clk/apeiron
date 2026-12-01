> **English:** [DESKTOP.md](DESKTOP.md)

# Masaüstü Arayüzü

> **Durum: Tamamlandı.** Aşama 4'ün 1. işinin tasarımıdır ([ROADMAP.tr.md](ROADMAP.tr.md) §6): komut satırı hiç görmemiş bir kullanıcının klasörleri yedeklediği, onlara baktığı ve geri yüklediği bir pencere. Arkasındaki karar ADR-026'dır ([DECISIONS.tr.md](DECISIONS.tr.md)).

Aşama 4, teknik olmayan bir kullanıcı CLI'sız yedek alıp geri yükleyebildiğinde biter. Masaüstü arayüzü bu yoldur; web arayüzü (2. iş) onun sayfalarını yeniden kullanır.

## 1. Nasıl kurulur

```mermaid
flowchart LR
    W["Masaüstü penceresi<br/>apeiron-desktop (wry)"] -- "127.0.0.1 üzerinde HTTP<br/>bir jetonla" --> S["Yerel sunucu<br/>apeiron-server (axum)"]
    B["Bir tarayıcı<br/>apeiron ui"] -- "aynısı" --> S
    S --> A["Herkese açık API<br/>apeiron"]
    A --> R["Depo"]
```

| Parça | Nedir | Durum |
| --- | --- | --- |
| Sayfalar | Derleme adımı olmayan, programın içine gömülen tek bir HTML, CSS ve JavaScript dosyaları takımı | Tamamlandı |
| Yerel sunucu | `apeiron-server`: sayfaları ve HTTP üzerinden bir JSON API'yi yalnızca `127.0.0.1` üzerinde, bir jetona sahip olanlara sunar | Tamamlandı |
| Masaüstü uygulaması | `apeiron-desktop`: sunucuyu kendi içinde başlatır ve sayfaları işletim sisteminin web görünümünün bir penceresinde gösterir | Tamamlandı |
| `apeiron ui` | Sunucuyu başlatır ve sayfaları varsayılan tarayıcıda açar; masaüstü uygulaması olmayan sistemler için | Tamamlandı |

Sayfalar yalnızca JSON API'yi, JSON API de yalnızca herkese açık API'yi çağırır (ARCHITECTURE.tr.md §1); bir depoya başka bir yol yoktur.

Ekranı olmayan bir bilgisayarda `apeiron-desktop` bunu söyler ve aynı ekranları terminalde gösteren `apeiron tui`'yi önerir ([TUI.tr.md](TUI.tr.md)).

## 2. Kullanıcının yapabildikleri

| Ekran | Ne yapar | Durum |
| --- | --- | --- |
| Başlangıç | Bir depoyu (şifreliyse parolasıyla) açar ya da oluşturur; klasörler bir klasör seçiciyle seçilir; sonuncusunu hatırlar | Tamamlandı |
| Genel bakış | Yedekler: her ref, geldiği klasör ve en son ne zaman alındığıyla; sürümleri ve yeniden yedeklemek için düğmeler | Tamamlandı |
| Yedekle | Bir klasör seçer ve onu `backup/<klasör adı>` olarak ya da aynı klasörün önceki bir yedeğinin ref'ine yedekler; klasör, snapshot'ın `meta` alanında `source` olarak tutulur; ilerlemeyi gösterir ve iptal edilebilir | Tamamlandı |
| Geçmiş | Bir yedeğin snapshot'ları, en yeniden başlayarak, zaman ve notla; içine bakmak, karşılaştırmak ve geri yüklemek için düğmeler | Tamamlandı |
| Göz at | Bir snapshot'ın içindeki klasörler ve dosyalar | Tamamlandı |
| Geri yükle | Bir snapshot'ın tamamını ya da içindeki bir dosyayı veya klasörü yeni ya da boş bir klasöre; ilerleme ve sonuç | Tamamlandı |
| Karşılaştır | Bir snapshot ile bir öncekinin arasında ne değiştiği; metin eklentisi kuruluysa metin dosyalarının değişen satır ve sözcükleriyle (TEXT.tr.md §3) | Tamamlandı |
| Denetle | Tüm depoyu denetler ve sağlam olup olmadığını sade sözcüklerle söyler | Tamamlandı |
| Senkron | Uzak depoları listeler, ekler ve kaldırır; bir klasörün onlardan biriyle bir senkron turunu iki yönlü ya da tek yönlü çalıştırır ya da yalnızca neyin değişeceğini gösterir (SYNC.tr.md); yapılan değişiklikleri ve her çatışmayı çatışma kopyasıyla listeler; klasördeki çatışma kopyalarını bulur ve her birinin iki sürümünden birini tek düğmeyle tutar (SYNC.tr.md §4) | Tamamlandı |
| Parolalar | Şifreli bir depo için: parolalarını ve kurtarma anahtarlarını listeler, parola ekler, bir kurtarma anahtarı oluşturup bir kez gösterir ve bir anahtarı siler ama sonuncusunu asla (FORMAT.tr.md §14) | Tamamlandı |
| Eklentiler | Kurulu eklentileri işledikleri dosyalarla listeler, bir `.wasm` dosyasından eklenti kurar ve kaldırır; `apeiron plugin` gibi (PLUGIN.tr.md §1) | Tamamlandı |
| Zamanlama | Arka plan hizmetinin işlerini son sonuçları ve sonraki çalışmalarıyla gösterir ve iş dosyasını düzenler; hatalı bir dosya kaydedilmez, elle bozulmuş bir dosya hatasıyla birlikte gösterilir (DAEMON.tr.md §3) | Tamamlandı |
| İncelemeler | İncelemeleri listeler, iki ref arasında inceleme ister ve birini adımlarıyla ve dalının farkıyla gösterir; yorum, onay, değişiklik isteme, kapatma ve birleştirme düğmeleriyle (REVIEW.tr.md) | Tamamlandı |
| Saklama | Saklama kurallarını listeler ve uyarıdan sonra kural ekler; yasal saklama kilitlerini listeler, kilit koyar ve gerekçeyle kaldırır (ARCHIVE.tr.md §5) | Tamamlandı |
| Rapor | Bir uyumluluk raporunun bulguları, deposu ve yedekleri; doğrulama ve uzak depolarla karşılaştırma seçeneğiyle (REPORTS.tr.md §5) | Tamamlandı |

Sözcükler formatı değil kullanıcıyı izler: bir ref yedek, bir snapshot sürüm olarak gösterilir; kimlikler yalnızca bir ayrıntı satırında görünür.

Sayfalar İngilizce ve Türkçedir; dil sistemin diline göre seçilir; her metin dil başına tek bir sözlüktedir.

## 3. JSON API

JSON API, HTTP üzerindeki C ABI'dir (SDK.tr.md §2): adlarıyla aynı işlemler ve aynı istek ve sonuç değerleri.

| İstek | Ne yapar |
| --- | --- |
| `POST /api/open` `{"path", "password"}` | Bu sunucu için bir depo açar; şifreli bir depo için eksik parola `key` hatasıdır |
| `POST /api/init` `{"path", "password"}` | Bir depo oluşturur, parola verilirse şifreli; sonuç kurtarma anahtarını bir kez içerir |
| `POST /api/call/<operation>` | Açık depoda kısa bir işlem; gövde istektir |
| `POST /api/start/<operation>` | Uzun bir işlem başlatır; sonuç `{"job": <id>}`'dir |
| `GET /api/jobs/<id>` | `{"progress", "done"}`, bittiğinde ayrıca `"result"` ya da `"error"`; biten bir iş sonucu okununca unutulur |
| `POST /api/jobs/<id>/cancel` | İşin durmasını ister |
| `GET /api/folders?path=<path>` | Bir tanesini seçmek için bu bilgisayardaki bir klasörün içindeki klasörler; yol verilmezse ev klasörü |
| `GET /api/state` | Varsa açık depo ve son kullanılan depo |
| `GET /api/schedule` | İş dosyasının yolu ve metni, işleri `apeiron daemon status` gösterdiği gibi ve varsa dosyanın hatası |
| `POST /api/schedule` `{"text"}` | Metin geçerli bir iş dosyasıysa iş dosyasını atomik olarak değiştirir; geçersiz bir metin `invalid_input` hatasıdır |

Bir hata, API.tr.md §8.6'daki hata değeridir; durum kodu `invalid_input`, `ambiguous` ve `unsupported` için 400, `not_found` için 404, `conflict`, `already_exists` ve `locked` için 409, `key` için 401, diğerleri için 500'dür. Eksik ya da yanlış bir jeton, sayfalar onu yanlış parola sanmasın diye `invalid_input` türüyle 401'dir.

## 4. Güvenlik

| Kural | Neden |
| --- | --- |
| Sunucu yalnızca `127.0.0.1` üzerinde, başlarken seçilen boş bir bağlantı noktasında dinler | Ağdaki hiçbir şey ona ulaşamaz |
| Her istek, başlarken üretilen ve sayfalara adresin parça (fragment) kısmında verilen, asla bir dosyaya yazılmayan rastgele 256 bitlik bir jeton ister | Bilgisayardaki diğer kullanıcılar ve programlar onu çağıramaz |
| `Host` başlığı `127.0.0.1:<port>` olmalı ve `Origin` başlığı olan bir istek o kaynaktan gelmeli | Kullanıcının tarayıcısındaki bir web sayfası onu doğrudan ya da DNS yeniden bağlama (DNS rebinding) ile çağıramaz |
| Sayfalar internetten hiçbir şey yüklemez | Çevrimdışı çalışırlar ve hiçbir şey sızdırmazlar |
| Parola depoyu açmak için bir kez gönderilir ve yalnızca API'nin tutamacında tutulur | Arayüz onu asla saklamaz |
| Her yanıtta yalnızca programın kendi dosyalarına izin veren bir `Content-Security-Policy`, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff` ve `Referrer-Policy: no-referrer` bulunur | Sayfalar başka yerden bir şey çalıştırmaz, önbelleklerde tutulmaz ve bir adres bir istekle dışarı çıkmaz |

## 5. Bu işin parçası olmayanlar

| Konu | Nerede |
| --- | --- |
| Sunucuya başka bilgisayarlardan ulaşmak, kullanıcılar ve oturum açma | Web arayüzü ([WEB.tr.md](WEB.tr.md)) ve kullanıcılar ve izinler, 2. ve 3. işler |
| Kurulum dosyalarının yayımlanması | İlk sürüm 0.1.0 ile yapıldı; `Release` iş akışı onları üretir ve dener (ADR-044) |

## 6. Crate'ler

| Crate | Görev | Durum |
| --- | --- | --- |
| `apeiron` | C ABI ve sunucunun paylaştığı, JSON değerlerle adlarıyla işlemler | Tamamlandı |
| `apeiron-server` | Yerel sunucu ve sayfalar | Tamamlandı |
| `apeiron-desktop` | Pencere | Tamamlandı |
| `apeiron-cli` | `apeiron ui` | Tamamlandı |
