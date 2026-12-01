> **English:** [ROADMAP.md](ROADMAP.md)

# Apeiron Yol Haritası

Pahalı kararlar (format, nesne modeli, API ve eklenti sınırı) Aşama 0'da verilir; geri kalan her şey bu temelin üstüne kurulur. Her aşama kendi başına kullanılabilir bir ürün bırakır. Aşamalar ve çıkış kriterleri [VISION.tr.md](VISION.tr.md) belgesinden alınmıştır.

**Şu anki aşama: Aşama 5 — Kurumsal (Devam ediyor).** Aşama 0 ve Aşama 1 2026-10-28'de, Aşama 2 ve Aşama 3 2026-10-29'da, Aşama 4 2026-10-30'da tamamlandı; Aşama 1'in ve Aşama 2'nin bir aylık denemeleri proje sahibinin kararıyla atlandı.

## 1. Genel bakış

```mermaid
flowchart LR
    S0["Aşama 0<br/>Format ve çekirdek<br/>Tamamlandı"]
    S1["Aşama 1<br/>Yerel MVP<br/>Tamamlandı"]
    S2["Aşama 2<br/>Uzak ve senkron<br/>Tamamlandı"]
    S3["Aşama 3<br/>Geliştirici ve ekosistem<br/>Tamamlandı"]
    S4["Aşama 4<br/>Arayüzler ve çok kullanıcı<br/>Tamamlandı"]
    S5["Aşama 5<br/>Kurumsal<br/>Devam ediyor"]
    S0 --> S1 --> S2 --> S3 --> S4 --> S5
```

| Aşama | Kapsam | Çıkış kriteri | Durum |
| --- | --- | --- | --- |
| 0. Format ve çekirdek | Nesne modeli ve format spesifikasyonu, depolama motoru, bütünlük doğrulama, Rust API taslağı | Spesifikasyon yazılı; güç kesintisi testlerinde veri kaybı yok | Tamamlandı |
| 1. Yerel MVP | CLI; snapshot alma, geçmiş, dosya düzeyi diff, geri yükleme, doğrulama; yerel ve harici disk yedek hedefi; tar, zip ve 7z dışa aktarma | Kendi verini bir ay boyunca yalnızca Apeiron ile yedekleyip geri yükleyebilmek | Tamamlandı (bir aylık deneme atlandı) |
| 2. Uzak ve senkron | Arka plan hizmeti, zamanlanmış yedek, şifreleme, SFTP ve S3 hedefleri, tek/çift yönlü senkron, çatışma tespiti, geri yükleme testi | İki cihaz ve bir uzak sunucu arasında bir ay sorunsuz senkron | Tamamlandı (bir aylık deneme atlandı) |
| 3. Geliştirici ve ekosistem | Dal ve birleştirme, Git içe/dışa aktarma (hedef: Git ağ protokolü), C ABI ve Python SDK, WebAssembly eklenti sistemi, metin diff eklentisi, arama | Gerçek bir Git deposu Apeiron'a taşınıp geri alınabiliyor | Tamamlandı |
| 4. Arayüzler ve çok kullanıcı | Masaüstü ve web arayüzü, kullanıcı ve izinler, denetim kaydı, paylaşım | Teknik olmayan bir kullanıcı CLI'sız yedek alıp geri yükleyebiliyor | Tamamlandı (ilk sürüm 0.1.0'dan beri kurulum dosyaları var) |
| 5. Kurumsal | Merkezi kimlik, çok kiracılı kullanım, replikasyon, yüksek erişilebilirlik, değiştirilemez arşiv, uyumluluk raporları | İlk kurumsal pilot kurulum | Devam ediyor |

## 2. Aşama 0 — Format ve çekirdek

**Çıkış kriteri:** Spesifikasyon yazılı; güç kesintisi testlerinde veri kaybı yok.

| # | İş | Durum | Not |
| --- | --- | --- | --- |
| 1 | Depolama formatı spesifikasyonu ([FORMAT.tr.md](FORMAT.tr.md)) | Tamamlandı | Sürüm 1, 2026-10-27'de onaylandı |
| 2 | Cargo workspace iskeleti ve CI (fmt, clippy, test) | Tamamlandı | Linux x86_64/aarch64, macOS, Windows |
| 3 | Depolama motoru: chunk yazma/okuma, BLAKE3 doğrulama, atomik ref güncelleme | Tamamlandı | `apeiron-core` içinde paketler, indeksler, ref'ler ve reflog'lar |
| 4 | Blob, tree ve snapshot'ın kanonik CBOR kodlaması ([FORMAT.tr.md](FORMAT.tr.md) §6) | Tamamlandı | `minicbor` ile; kanonik olmayan nesneler reddedilir |
| 5 | Güç kesintisi ve bozulma testleri ([FORMAT.tr.md](FORMAT.tr.md) §10) | Tamamlandı | Diskteki her değişiklikte çökme ve disk dolması taklit edilir; bit bozulması bir paketin her baytında denenir |
| 6 | Rust API taslağı | Tamamlandı | [API.tr.md](API.tr.md) §8, `apeiron-core` içinde uygulandı; ayrı `apeiron` crate'i Aşama 1'de CLI ile geldi |

Windows'ta yeniden adlandırmalar küçük `apeiron-sys` crate'i üzerinden `MOVEFILE_WRITE_THROUGH` kullanır ([FORMAT.tr.md](FORMAT.tr.md) §9.1, [ADR-014](DECISIONS.tr.md#adr-014-güvensiz-sistem-çağrıları-için-küçük-bir-sistem-cratei)).

## 3. Aşama 1 — Yerel MVP

**Çıkış kriteri:** Kendi verini bir ay boyunca yalnızca Apeiron ile yedekleyip geri yükleyebilmek.

| İş | Durum |
| --- | --- |
| CLI (tüm işlemler, JSON çıktı, ilerleme, iptal) | Tamamlandı |
| Snapshot alma, geçmiş, dosya düzeyi diff | Tamamlandı |
| Geri yükleme ve doğrulama (scrub) | Tamamlandı |
| Yerel ve harici disk yedek hedefleri | Tamamlandı |
| tar, zip ve 7z dışa aktarma | Tamamlandı |
| Çöp toplama, depo kilitleri, paket birleştirme | Tamamlandı |
| İndeksi bozuk bir depoyu, indeksi paketlerden yeniden üreterek açmak | Tamamlandı |

## 4. Aşama 2 — Uzak ve senkron

**Çıkış kriteri:** İki cihaz ve bir uzak sunucu arasında bir ay sorunsuz senkron.

İşler bu sırayla yapılır, çünkü her biri bir öncekinin üzerine kurulur: uzak hedefler yalnızca şifreli veri almalıdır ve arka plan hizmeti önceki işlerin sağladıklarını zamanlar.

| # | İş | Durum |
| --- | --- | --- |
| 1 | İstemci tarafı şifreleme ([FORMAT.tr.md](FORMAT.tr.md) §14) | Tamamlandı |
| 2 | Uzak hedefler (klasör, SFTP, S3), push ve pull ile ([FORMAT.tr.md](FORMAT.tr.md) §15) | Tamamlandı |
| 3 | Arka plan hizmeti (daemon), zamanlanmış yedek, geri yükleme testi ([DAEMON.tr.md](DAEMON.tr.md)) | Tamamlandı |
| 4 | Tek ve çift yönlü senkron, çatışma tespiti ([SYNC.tr.md](SYNC.tr.md)) | Tamamlandı |

## 5. Aşama 3 — Geliştirici ve ekosistem

**Çıkış kriteri:** Gerçek bir Git deposu Apeiron'a taşınıp geri alınabiliyor.

Önce çıkış kriteri geldi; 2026-10-29'da 1. işle karşılandı ve aşama aynı gün diğer işlerle tamamlandı. Eklenti sistemi, ilk kullanıcısı olan metin diff eklentisinden önce gelir.

| # | İş | Durum |
| --- | --- | --- |
| 1 | Git içe/dışa aktarma ([GIT.tr.md](GIT.tr.md); oradaki §7'de `apeiron web`'den HTTP üzerinden clone, fetch ve push; SSH hedef olarak kalıyor) | Tamamlandı |
| 2 | Dal ve birleştirme ([BRANCH.tr.md](BRANCH.tr.md)) | Tamamlandı |
| 3 | Arama ([SEARCH.tr.md](SEARCH.tr.md)) | Tamamlandı |
| 4 | C ABI ve Python SDK ([SDK.tr.md](SDK.tr.md)) | Tamamlandı |
| 5 | WebAssembly eklenti sistemi ([PLUGIN.tr.md](PLUGIN.tr.md)) | Tamamlandı |
| 6 | Metin diff eklentisi ([TEXT.tr.md](TEXT.tr.md)) | Tamamlandı |

## 6. Aşama 4 — Arayüzler ve çok kullanıcı

**Çıkış kriteri:** Teknik olmayan bir kullanıcı CLI'sız yedek alıp geri yükleyebiliyor.

Masaüstü arayüzü önce gelir, çünkü çıkış kriterini tek başına karşılar; web arayüzü onun sayfalarını yeniden kullanır; kullanıcılar ve izinler, onları kaydeden ve kullanan denetim kaydı ile paylaşımdan önce gelir.

| # | İş | Durum |
| --- | --- | --- |
| 1 | Masaüstü arayüzü ([DESKTOP.tr.md](DESKTOP.tr.md)) | Tamamlandı |
| 2 | Web arayüzü ([WEB.tr.md](WEB.tr.md)) | Tamamlandı |
| 3 | Kullanıcılar ve izinler ([USERS.tr.md](USERS.tr.md)) | Tamamlandı |
| 4 | Denetim kaydı ([AUDIT.tr.md](AUDIT.tr.md)) | Tamamlandı |
| 5 | Paylaşım ([SHARE.tr.md](SHARE.tr.md)) | Tamamlandı |
| 6 | Terminal arayüzü ([TUI.tr.md](TUI.tr.md)), ilk sürümden sonra eklendi | Tamamlandı |

## 7. Aşama 5 — Kurumsal

**Çıkış kriteri:** İlk kurumsal pilot kurulum.

Merkezi kimlik önce gelir, çünkü pilot bir kurum her şeyden önce çalışanlarını kendi kimlik sağlayıcısı üzerinden oturum açtırır.

| # | İş | Durum |
| --- | --- | --- |
| 1 | Merkezi kimlik ([IDENTITY.tr.md](IDENTITY.tr.md)) | Tamamlandı |
| 2 | Çok kiracılı kullanım ([TENANTS.tr.md](TENANTS.tr.md)) | Tamamlandı |
| 3 | Replikasyon ve yüksek erişilebilirlik ([REPLICATION.tr.md](REPLICATION.tr.md)) | Tamamlandı |
| 4 | Değiştirilemez arşiv ([ARCHIVE.tr.md](ARCHIVE.tr.md)) | Tamamlandı |
| 5 | Uyumluluk raporları ([REPORTS.tr.md](REPORTS.tr.md)) | Tamamlandı |

Her iş tamamlandı (2026-10-30); aşama, çıkış kriteri olan ilk kurumsal pilot kurulumla biter.

## 8. Henüz yazılmayanlar

[VISION.tr.md](VISION.tr.md) ve diğer belgeler bunları ister, yukarıdaki aşamaların hiçbiri getirmedi. Sıraları proje sahibinin kararıdır; hiçbiri zamanlanmadı.

| İhtiyaç | İsteyen belge | Bugün ne oluyor |
| --- | --- | --- |
| Performans hedeflerini Raspberry Pi 4'te ölçmek | [VISION.tr.md](VISION.tr.md), [API.tr.md](API.tr.md) §4 | Daha güçlü bir bilgisayarda ölçüldü ([PERFORMANCE.tr.md](PERFORMANCE.tr.md)); cihaz gerekir |
| Raporlarda başka standartlar | [REPORTS.tr.md](REPORTS.tr.md) §6 | ISO/IEC 27001, SOC 2, GDPR ve NIS2 |
| Format yükseltme aracı | [FORMAT.tr.md](FORMAT.tr.md) §18 | Format 1. sürümde |

## 9. İlk sürümden sonra

Proje sahibi 2026-11-20'de hem kişisel geliştiriciler hem kurumlar için bu özellikleri ve her birinden sonra bir sürüm istedi. Bu sırayla, her biri bir sonraki küçük sürüm olarak yazılır.

| Sürüm | İş | Durum |
| --- | --- | --- |
| `0.2.0` | Gözlemlenebilirlik: Prometheus `/metrics` ve bir iş bitince ya da başarısız olunca webhook'lar (Slack, Teams, PagerDuty) ([DAEMON.tr.md](DAEMON.tr.md) §7, §8) | Tamamlandı |
| `0.3.0` | Geliştirici ön ayarları: hazır dışlama kuralları (`target/`, `node_modules/`, `.venv` …), istenirse `.gitignore` dosyaları (`--gitignore`, varsayılan ADR-039 olarak kalır), dotfiles'ın cihazlar arasında tek komutla senkronu (ADR-054) | Tamamlandı |
| `0.4.0` | Fidye yazılımı erken uyarısı: değişen dosya oranı ya da entropi fırlayınca alarm, istenirse hedefin değiştirilemez kilitlenmesi ([CLI.tr.md](CLI.tr.md) §4.3) | Tamamlandı |
| `0.5.0` | Kiracı ve kullanıcı başına kota, bant genişliği sınırı ([VISION.tr.md](VISION.tr.md)), SCIM ile kullanıcı oluşturma ve kapatma ([USERS.tr.md](USERS.tr.md) §2.1, §4.1, [TENANTS.tr.md](TENANTS.tr.md) §2.1) | Tamamlandı |
| `0.6.0` | Sürümlere güven: formatın fuzzing'i, yeniden üretilebilir derleme, Sigstore ile imzalı sürümler ([SECURITY.tr.md](../SECURITY.tr.md) §4) | Tamamlandı; yalnızca `apeiron` derlemeler arasında henüz bayt bayt aynı değil: Wasmtime'ın ürettiği kod değişiyor |
| `0.7.0` | Paketler: `.deb` ve `cargo install --git` yanında Homebrew, AUR, winget, Chocolatey, Flathub, RPM ve Nix ([GUIDE.tr.md](GUIDE.tr.md) §2.4) | RPM, Homebrew ve Nix için tamamlandı; AUR, Chocolatey ve winget dosyaları her sürüm için yazılır ve proje sahibinin hesaplarını bekler; Flathub hazırlanmadı |
| `0.8.0` | `apeiron mount`: her snapshot'ı FUSE (Linux, macOS) ve ProjFS (Windows) ile salt okunur bir klasör olarak açma ([MOUNT.tr.md](MOUNT.tr.md)) | Linux için tamamlandı; macOS ve Windows derlenmiyor |
| `0.9.0` | restic ve Borg depolarını ve Git LFS'in büyük dosyalarını içe aktarma ([CLI.tr.md](CLI.tr.md) §4.4, [GIT.tr.md](GIT.tr.md) §2.3) | Tamamlandı |
| `0.10.0` | Yapay zekâ ajanları için kontrol noktaları, bir ajanın işini geri alma, geçmiş, fark ve arama için bir MCP sunucusu ([AGENTS.tr.md](AGENTS.tr.md)) | Tamamlandı |
| `0.11.0` | Uygulama tutarlı yedek: PostgreSQL ve MySQL dökümleri, Windows VSS, btrfs, ZFS ve LVM snapshot'ları, Docker birimleri, Kubernetes birimleri ([CONSISTENT.tr.md](CONSISTENT.tr.md)) | Tamamlandı; PostgreSQL, btrfs ve Docker denendi, diğerleri henüz değil |
| `0.12.0` | Anahtar yönetimi: AWS ve GCP KMS, HashiCorp Vault, PKCS#11 HSM'ler, anahtar rotasyonu, Shamir ile N'den K'ya bölünmüş kurtarma anahtarı ([KEYS.tr.md](KEYS.tr.md)) | Tamamlandı; Vault, AWS KMS ve PKCS#11 denendi, Google Cloud KMS henüz değil |
| `0.13.0` | rclone'un ulaştığı depolama hizmetleri için bir rclone arka ucu ([CLI.tr.md](CLI.tr.md) §2.2) | Tamamlandı |
| `0.14.0` | OpenTelemetry izleri ([DAEMON.tr.md](DAEMON.tr.md) §9) | Tamamlandı; Jaeger 2.11 ile denendi |

Bu listede olmayanlar: proje sahibinin seçeceği bir üçüncü taraf gerektiren dış güvenlik denetimi ve format 2. sürüme geçene kadar bekleyen format yükseltme aracı (§8). Sürümler yalnızca Sigstore ile imzalanır, bu yüzden macOS ve Windows yine uyarır; crates.io'ya yayımlama ertelenmiş kalır.

## 10. Ertelenmiş işler

Proje sahibi 2026-12-01'de belgelerin sonraya bıraktığı işlerin bu sırayla, küçükten büyüğe yapılmasını istedi. Paket oluşturma ve yayımlama bekler; bir cihaz, hesap ya da üçüncü taraf gerektiren işler de bekler: Raspberry Pi 4'te ölçüm, AUR, Chocolatey, winget ve Flathub paketleri, Google Cloud KMS denemesi, kurumsal pilot ve dış güvenlik denetimi. Format yükseltme aracı format 2. sürüme geçene kadar bekler. Bu işler için sürüm etiketlenmez.

| # | İş | Durum |
| --- | --- | --- |
| 1 | `restore --overwrite` ([CLI.tr.md](CLI.tr.md) §8) | Tamamlandı |
| 2 | Saklama sayfasında yasal saklama kilitleri ([ARCHIVE.tr.md](ARCHIVE.tr.md) §6) | Tamamlandı |
| 3 | RAR arşivlerini içe aktarma ([CLI.tr.md](CLI.tr.md) §4.2) | Tamamlandı |
| 4 | Daha çok olayın kancaları ([PLUGIN.tr.md](PLUGIN.tr.md) §7) | Tamamlandı: `import` ve `merge` |
| 5 | AWS profilleri, tek oturum açma ve sunucu rolleri; Google Cloud servis hesabı dosyaları ([KEYS.tr.md](KEYS.tr.md) §4) | Tamamlandı |
| 6 | SAML ile tek oturum kapatma ([IDENTITY.tr.md](IDENTITY.tr.md) §7) | Tamamlandı; Keycloak ile henüz denenmedi |
| 7 | Zorunlu onaylar ve tek satıra yorum ([REVIEW.tr.md](REVIEW.tr.md) §5) | Tamamlandı |
| 8 | İş içindeki adımlar ve çağırandan gelen iz bağlamı ([DAEMON.tr.md](DAEMON.tr.md) §10) | Tamamlandı; Jaeger 2.11 ile denendi |
| 9 | Depoyu değiştiren MCP araçları ([AGENTS.tr.md](AGENTS.tr.md) §5) | Tamamlandı |
| 10 | Yerel ağdaki cihazları bulma ([SYNC.tr.md](SYNC.tr.md) §9) | Tamamlandı |
| 11 | Yerel depo olmadan bir uzak hedefi bağlama ([MOUNT.tr.md](MOUNT.tr.md) §5) | Tamamlandı |
| 12 | MongoDB dökümleri ([CONSISTENT.tr.md](CONSISTENT.tr.md) §3) | Tamamlandı; MongoDB 8.0 ile denendi |
| 13 | Raporlarda NIS2 ([REPORTS.tr.md](REPORTS.tr.md) §6) | Tamamlandı |
| 14 | XML birleştiren bir eklenti ([TEXT.tr.md](TEXT.tr.md) §5) | Tamamlandı, metin eklentisinde |
| 15 | Ağaçların ve arama sonuçlarının sayfa sayfa dönmesi ([API.tr.md](API.tr.md) §4) | Tamamlandı |
| 16 | Senkron ve doğrulama kurallarının politika olması ([ARCHITECTURE.tr.md](ARCHITECTURE.tr.md)) | Bekliyor |
| 17 | Dışa aktarıcı eklentiler ve tür sürücülerinde önizleme ([ARCHITECTURE.tr.md](ARCHITECTURE.tr.md)) | Bekliyor |
| 18 | Yazılı bir sürümleme politikası ([API.tr.md](API.tr.md) §6) | Bekliyor |
| 19 | Bayt bayt aynı `apeiron` ikilisi (§9, `0.6.0`) | Bekliyor |
| 20 | macOS ve Windows'ta `apeiron mount` ([MOUNT.tr.md](MOUNT.tr.md) §5) | Bekliyor |
| 21 | Go, C#, Java/Kotlin, Swift, JavaScript/TypeScript ve Zig SDK'ları ([SDK.tr.md](SDK.tr.md)) | Bekliyor |
| 22 | MySQL, ZFS, LVM ve Kubernetes'i bu bilgisayarın izin verdiği yerde denemek ([CONSISTENT.tr.md](CONSISTENT.tr.md)) | Bekliyor |
