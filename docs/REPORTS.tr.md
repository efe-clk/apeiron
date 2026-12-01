> **English:** [REPORTS.md](REPORTS.md)

# Uyumluluk Raporları

> **Durum: Tamamlandı.** Aşama 5'in 5. işinin tasarımıdır ([ROADMAP.tr.md](ROADMAP.tr.md) §7): bir denetçinin yedekler hakkında sorduklarını yanıtlayan, birinin hatırladıklarından değil, depo ve web sunucusunun şu anki hâlinden oluşturulan tek bir belge. Arkasındaki karar ADR-035'tir ([DECISIONS.tr.md](DECISIONS.tr.md)).

ISO 27001, SOC 2 ve KVKK/GDPR gibi standartlar ve yasalar bir kurumdan verisinin yedeklendiğini, yedeklerin eksiksiz ve ayrı tutulduğunu, korunduğunu ve gerektiği kadar saklandığını ve kimin erişimi olduğunu göstermesini ister. Bunu her denetimde elle toplamak yavaştır ve kolayca yanlış yapılır.

## 1. Neyi yanıtlar

| Soru | Raporun neresinde |
| --- | --- |
| Ne yedekleniyor ve en son ne zaman? | Yedekler: her ref, en yeni snapshot'ı ve zamanı; `--stale-days`'ten uzun süredir yeni snapshot'ı olmayan ref'ler eskimiş olarak işaretlenir |
| Saklanan veri eksiksiz mi? | Depo: `--verify` ile saklanan her bayt okunur ve denetlenir |
| İkinci bir kopya var mı ve güncel mi? | Yedekler ve Uzak depolar: `--remotes` ile her ref her uzak depoyla karşılaştırılır |
| Korunuyor mu? | Depo: şifreleme, parolalar ve kurtarma anahtarları |
| Gerektiği kadar saklanıyor mu? | Yedekler ve Saklama kuralları ([ARCHIVE.tr.md](ARCHIVE.tr.md)) |
| Ona kim ulaşabiliyor ve ne yaptılar? | Web sunucusu, `--web` ile: kullanıcılar ve hakları, kimlik sağlayıcısı, denetim kaydının durumu ve sayıları ([AUDIT.tr.md](AUDIT.tr.md)) |

## 2. Rapor oluşturmak

```text
apeiron report --verify --remotes --web > rapor-2026-10.md
apeiron --json report --verify --remotes --web > rapor-2026-10.json
```

| Seçenek | Anlamı | Varsayılan |
| --- | --- | --- |
| `--verify` | `apeiron verify` gibi saklanan her baytı okur ve denetler; o kadar sürer | Kapalı |
| `--remotes` | Her ref'i her uzak depoyla karşılaştırır; uzak depolar yanıt vermelidir | Kapalı |
| `--stale-days <n>` | Bir ref'in eskimiş sayılması için yeni snapshot'sız geçen gün sayısı; 0 hiçbir şey denetlemez | 7 |
| `--web` | Web sunucusunun bölümünü ekler | Kapalı |
| `--tenant <ad>` | `--web` ile: dosyaları raporlanacak kiracı ([TENANTS.tr.md](TENANTS.tr.md)) | Yok |
| `--all-tenants` | Her kiracı için bir rapor; her biri kiracının kendi deposunda (parola dosyasıyla açılır) ve `--web` ile kendi dosyalarında. Raporlar `---` ile ayrılarak art arda gelir ya da her birinde `tenant` alanı olan bir JSON dizisi oluşturur. Çıkış kodu, içlerindeki en kötüsüdür | Kapalı |
| `--since <YYYY-AA-GG>` | `--web` ile: denetim olaylarını o günden itibaren sayar | 30 gün önce |
| `--standard iso27001`, `--standard soc2`, `--standard gdpr`, `--standard nis2` | Bir standardın maddelerine eşlenmiş gerçekleri ekler (§3.1) | Yok |

Rapor yalnızca okur; hiçbir şeyi değiştirmez. Metin biçimi, saklanmaya ya da PDF'e dönüştürülmeye hazır Markdown'dır; `--json` aynı içeriği başka programlar için verir. Zamanlanmış bir iş her ay bir tane oluşturabilir ([DAEMON.tr.md](DAEMON.tr.md) komutları yalnızca kendi işleriyle çalıştırır; bunun için sistemin zamanlayıcısını kullanın).

| Çıkış kodu | Anlamı |
| --- | --- |
| 0 | Sorun yok; uyarılar olabilir |
| 3 | En az bir sorun |
| 4 | `--verify` bozuk veri buldu |

## 3. İçerik

1. **Bulgular**, en ciddisi önce (§4).
2. **Depo**: format sürümü, şifreleme, kaç parola ve kurtarma anahtarı olduğu, `--verify` sonucu.
3. **Yedekler**: ref başına snapshot kimliği, en yeni snapshot'ın zamanı, geçmişindeki snapshot sayısı, bir saklama kuralının onu kaç gün tuttuğu ve her uzak depodaki durumu: `current` (güncel), `behind` (geride), `missing` (yok) ya da uzak depoda bu kopyada olmayan snapshot'lar varsa `other` (farklı).
4. **Saklama kuralları**, her birinin ne zaman eklendiğiyle, ve **yasal saklama kilitleri**, nedenleriyle ve kaldırıldıysa kaldırılışıyla (ARCHIVE.tr.md §2.1).
5. **Uzak depolar** ve yanıt vermeyenler.
6. **Web sunucusu**, `--web` ile: rolü, nasıl oturum açtığı (ve doğrulama koduyla olup olmadığı), yedekleri ve klasörleriyle her kullanıcı; kimlik sağlayıcısı; denetim kaydının özet zincirinin eksiksiz olup olmadığı, olay sayısı ve son olayın özeti; `--since`'ten itibaren oturum açma, başarısız oturum açma, başlatılan yedek ve geri yükleme, oluşturulan paylaşım bağlantısı ve başarısız replikasyon sayıları.

Kanıt snapshot kimlikleridir: bir kimlik, altındaki her baytı ve ondan önceki tüm geçmişi sabitler; bu yüzden sonraki bir rapor ya da bir replikada `apeiron verify`, aynı verinin hâlâ orada olduğunu gösterir. Son denetim olayının özeti de denetim kaydı için aynısını yapar: raporda tutulduğunda, sonra önceki hiçbir olayın değiştirilmediğini gösterir (AUDIT.tr.md §3).

### 3.1 Bir standarda eşlenmiş

`--standard iso27001` ile rapor, ISO/IEC 27001:2022 Ek A'nın bir yedekleme sisteminin ilgilendiği maddeleriyle biter; her madde, raporun gösterdiğiyle birlikte: gerçekleri maddeyi destekliyorsa `evidence`, maddenin istediği bir şeyin eksik olduğunu gösteriyorsa `gap`, raporda onunla ilgili gerçek yoksa onları ekleyen seçenekle birlikte `not covered`. JSON'da bölüm `standard`'dır; her madde için `id`, `title`, `status` ve `facts` bulunur. Eşleme bir denetçiyi kanıta yönlendirir; bir sertifika değildir ve bir madde, bir yedekleme sisteminin gösterebileceğinden fazlasını isteyebilir.

| Madde | Kanıt | Eksik |
| --- | --- | --- |
| A.5.15 Access control | `--web` ile: kullanıcılar ve rolleri | — |
| A.5.17 Authentication information | `--web` ile: parola özetleme, kimlik sağlayıcısı ve doğrulama kodları | Yalnızca parolayla oturum açan bir admin |
| A.5.30 ICT readiness for business continuity | `--remotes` ile: her yedeğin her uzak depoda güncel olması | Uzak depo olmaması, geride kalan ya da eksik bir kopya, yanıt vermeyen bir uzak depo |
| A.5.33 Protection of records | Saklama kuralları ya da yasal saklama kilitleri | İkisi de yok |
| A.8.13 Information backup | Hiçbiri eskimemiş yedekler ve `--verify` ile denetlenmiş veri | Yedek olmaması, eskimiş bir yedek, bozuk veri |
| A.8.15 Logging | `--web` ile: özet zinciri eksiksiz bir denetim kaydı | Kırık bir zincir |
| A.8.24 Use of cryptography | Şifreli bir depo | Şifresiz |

`--standard soc2` ile aynı gerçekler SOC 2'nin 2017 Trust Services Criteria ölçütleri altında görünür; böylece iki rapor birbiriyle çelişemez. Başlıklar bize ait kısa adlardır. Tablo, ölçütlerin ikincil kaynaklardaki açıklamalarından yapıldı, AICPA'nın metniyle karşılaştırılmadı; en dolaylı olanlar CC6.7 ve C1.1'dir, bir denetçi bunları doğrulamalıdır.

| Ölçüt | Aynı gerçekler |
| --- | --- |
| CC6.1 Logical access security | A.5.17 |
| CC6.3 Access based on roles | A.5.15 |
| CC6.7 Protecting data that moves | A.8.24 |
| CC7.2 Monitoring | A.8.15 |
| CC9.1 Mitigating business disruption | A.5.30 |
| A1.2 Data backup and recovery | A.8.13 |
| C1.1 Keeping confidential information | A.5.33 |

`--standard gdpr` ile aynı gerçekler GDPR'ın (Tüzük (AB) 2016/679) işleme güvenliğiyle ilgili maddeleri altında görünür. GDPR madde listesi vermez; tablo, gerçeklerin ilgili olduğu 5. ve 32. madde bölümlerini gösterir. Tablo tüzüğün yaygın kaynaklardaki özetlerinden yapıldı, bir veri koruma görevlisi doğrulamalıdır. Saklama kuralları ve yasal saklama kilitleri veriyi tutar; bu, silme hakkına (17. madde) ve saklamanın sınırlandırılmasına (5(1)(e)) ters düşebilir; rapor bu dengeyi yargılamaz.

| Madde | Aynı gerçekler |
| --- | --- |
| Art. 32(1)(a) Encryption of personal data | A.8.24 |
| Art. 32(1)(b) Availability and resilience | A.5.30 |
| Art. 32(1)(c) Restoring availability after an incident | A.8.13 |
| Art. 32(4) Access only on instructions | A.5.15 |
| Art. 5(1)(f) Protection against accidental loss | A.5.33 |
| Art. 5(2) Accountability | A.8.15 |

`--standard nis2` ile aynı gerçekler, AB'deki temel ve önemli kuruluşların alması gereken NIS2'nin (Direktif (AB) 2022/2555) 21(2). maddesindeki siber güvenlik risk yönetimi önlemleri altında görünür. (c) bendi, iş sürekliliği önlemleri arasında yedek yönetimini ve felaket kurtarmayı sayar ve bir yedekleme sisteminin en çok ilgilendiği bent odur; diğerleri kısmen karşılanır. Tablo direktifin yaygın kaynaklardaki özetlerinden yapıldı, kuruluşun güvenlik sorumlusu doğrulamalıdır; direktifi iç hukuka aktaran ulusal yasalar daha fazlasını isteyebilir.

| Önlem | Aynı gerçekler |
| --- | --- |
| Md. 21(2)(c) Yedek yönetimi | A.8.13 |
| Md. 21(2)(c) Felaket kurtarma | A.5.30 |
| Md. 21(2)(b) Olay yönetimi | A.8.15 |
| Md. 21(2)(h) Kriptografi ve şifreleme | A.8.24 |
| Md. 21(2)(i) Erişim denetimi politikaları | A.5.15 |
| Md. 21(2)(j) Çok faktörlü kimlik doğrulama | A.5.17 |

## 4. Bulgular

| Düzey | Ne zaman |
| --- | --- |
| Sorun | `--verify` bozuk veri buldu; depo açılırken bozuk dosyalar bulundu; bir uzak depo yanıt vermedi; bir ref bir uzak depoda geride, yok ya da farklı; denetim kaydı eksiksiz değil |
| Uyarı | Bir ref eskimiş; depo şifreli değil; kurtarma anahtarı olmadan şifreli; hiç uzak deposu yok, yani her yedek tek bir yerde duruyor; denetim kaydının en eski parçaları kaldırılmış (AUDIT.tr.md §3) |

JSON'da her bulgunun bir `level` alanı, İngilizce bir `text` alanı ve bilgileriyle birlikte bir `code` alanı vardır; böylece bir program ya da sayfa bulguyu başka bir dilde söyleyebilir: `damaged` (`files`, `objects`), `damaged_on_open` (`files`), `remote_down` (`remote`, `message`), `copy` (`name`, `remote`, `state`), `stale` (`name`, `days`), `not_encrypted`, `no_recovery_key`, `no_remote`, `audit_trimmed` (`first`), `audit_broken` (`message`).

## 5. Sayfalarda, JSON API'de ve CLI'da

| Nerede | Ne |
| --- | --- |
| `apeiron report` | §2 |
| `report` (API.tr.md §8) | `verify`, `remotes` ve `stale_days` ile uzun işlem; web sunucusu bölümü dışında §3'teki her şeyle bir `ComplianceReport` döndürür |
| Rapor sayfası | Web arayüzünde bir `admin` için ve masaüstü arayüzünde: doğrulama ve uzak depolarla karşılaştırma seçeneğiyle §3'teki bulgular, depo ve yedekler; web sunucusu bölümü `apeiron report --web` ile alınır |

### 5.1 Bir raporu imzalamak

İmzalı bir rapor denetçiye, onun admin'in hazırladığı rapor olduğunu ve o zamandan beri değişmediğini gösterir:

```text
apeiron report key ~/.config/apeiron/report.key
apeiron report --verify --remotes --web --out report-2026-10.md --sign ~/.config/apeiron/report.key
apeiron report check report-2026-10.md --public-key 3b6a…
```

| Komut | Ne yapar |
| --- | --- |
| `apeiron report key <dosya>` | Yalnızca sahibinin okuyabildiği yeni bir dosyada bir Ed25519 anahtarı oluşturur ve denetçiye verilecek açık anahtarını yazar |
| `apeiron report … --out <dosya> [--sign <anahtar>]` | Raporu, Markdown ya da `--json` ile JSON olarak, yazdırmak yerine dosyaya yazar; `--sign` ile `<dosya>.sig` dosyasını da yazar: `{"algorithm": "ed25519", "public_key", "signature"}`, dosyanın baytlarının imzası, ikisi de hex |
| `apeiron report check <dosya> [--public-key <hex>]` | `<dosya>.sig` içindeki imzayı ve verilen anahtarla atıldığını denetler; rapor değiştirildiyse ya da başka bir anahtarla imzalandıysa çıkış kodu 4 |

İmza raporun baytlarını tam olarak kapsar; bu yüzden değişen bir boşluk bile onu bozar; bir rapor PDF'e çevrildikten sonra değil, yazıldığı gibi denetlenir. Anahtar dosyası olan herkes imzalayabilir; bu yüzden bir parola gibi saklanır. `.sig` dosyasındaki açık anahtar yalnızca hangi anahtarın imzaladığını söyler; denetçi onu admin'in kendisine verdiği anahtarla karşılaştırır.

## 6. Bu işin parçası olmayanlar

| Konu | Nerede |
| --- | --- |
| KVKK ya da DORA gibi başka standartlara eşlemeler | Sonra, standardını adlandıran bir pilotla; §3.1 biçimi gösterir |

## 7. Crate'ler

| Crate | Görevi | Durum |
| --- | --- | --- |
| `apeiron` | `report`, `ComplianceReport` | Tamamlandı |
| `apeiron-cli` | `apeiron report`, web sunucusu bölümü, Markdown biçimi | Tamamlandı |
