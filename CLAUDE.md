# CLAUDE.md — Apeiron

Apeiron; sürüm kontrolü, arşivleme, yedekleme, senkronizasyon ve bütünlük denetimini tek bir çekirdekte birleştiren, genel amaçlı bir veri yönetim motorudur. Ürün vizyonu ve tüm gereksinimler `docs/VISION.md` dosyasındadır. Büyük bir karar vermeden önce o belge okunur.

## Proje sahibiyle çalışma

- Proje sahibi programlama dili bilmez; tüm kodu Claude Code yazar. Kodu açıklarken jargon en aza indirilir.
- Yanıtlar Türkçe, kısa ve numaralı adımlarla verilir. Liste en fazla 5 maddedir. Giriş, özet tekrarı ve kapanış cümlesi yoktur.
- Her yanıt tek bir somut sonraki adımla biter.
- Sürekli emir kipi ve duygusal ton kullanılmaz.
- Geri alınamaz işlemlerden (force push, geçmiş yeniden yazma, dosya silme) önce onay alınır.

## Alınan kararlar

| Konu | Karar |
| --- | --- |
| Dil | Mümkün olan her yerde Rust. C yalnızca dışa açılan ABI katmanında. |
| Git uyumu | İçe/dışa aktarma zorunlu. Git ağ protokolü (SSH, smart HTTP) hedef ama şart değil. gitoxide (`gix`) kullanılır. |
| Özet algoritması | BLAKE3 (`blake3` crate) |
| Chunk bölme | FastCDC, ortalama 1 MiB, ayarlanabilir |
| Eklenti ortamı | WebAssembly bileşen modeli, Wasmtime |
| Asenkron çalışma zamanı | Tokio (yalnızca ağ, senkron ve daemon katmanlarında; çekirdek senkron kalır) |
| İlk hedef kullanıcı | Kişisel yedek ve ev sunucusu |
| Lisans | MIT OR Apache-2.0 |

## Mimari ilkeler

1. Katmanlar: arayüzler → herkese açık API → hizmetler → çekirdek → depolama hedefleri. Her katman yalnızca altındakini kullanır.
2. Sürümleme, yedek, arşiv ve senkron aynı nesne modelini (chunk, blob, tree, snapshot, ref) kullanır. Dördü için ayrı motor yazılmaz.
3. Nesneler içerik adreslidir ve değişmezdir. Her yazma işlemi: yaz → `fsync` → ref'i atomik güncelle. Güç kesilirse yarım işlem görünmez.
4. Çekirdek hiçbir veri türünü (kod, ses, metin) özel olarak tanımaz. Alana özgü davranış eklentilerdedir.
5. CLI ve diğer arayüzler yalnızca herkese açık API'yi kullanır. Gizli iç kapı yoktur.

## Kod kuralları

- Cargo workspace; her katman ayrı crate (`crates/` altında).
- `unsafe` yalnızca FFI crate'inde ve işletim sistemi çağrılarını tutan küçük `apeiron-sys` crate'inde (ADR-014). Diğer crate'lerde `#![forbid(unsafe_code)]`.
- Her değişiklikten sonra `cargo fmt`, `cargo clippy --all-targets -- -D warnings` ve `cargo test` temiz geçmelidir.
- Kod, tanımlayıcılar, kod yorumları ve commit mesajları İngilizce (açık kaynak katkısı için). Belgeler iki dillidir: X.md İngilizce, X.tr.md Türkçe. Bir belge değişince iki sürüm aynı commit'te güncellenir.
- Commit mesajları Conventional Commits biçiminde (`feat:`, `fix:`, `docs:` ...).
- Depolama formatını etkileyen her değişiklik önce `docs/FORMAT.md` içinde belgelenir, sonra kodlanır.
- Hata türleri tiplidir (`thiserror`); kütüphane crate'lerinde `unwrap`/`expect` kullanılmaz.
- Veri bütünlüğü kodu (yazma, ref güncelleme, kurtarma) hata enjeksiyonu testleriyle doğrulanır.

## Mevcut durum

**Aşama 0 — Format ve çekirdek.** Tamamlandı (2026-10-28):

1. ~~`docs/FORMAT.md`: nesne modeli ve disk formatı spesifikasyonu.~~ Tamamlandı.
2. ~~Cargo workspace iskeleti ve CI (fmt, clippy, test).~~ Tamamlandı.
3. ~~Depolama motoru: chunk yazma/okuma, BLAKE3 doğrulama, atomik ref güncelleme.~~ Tamamlandı.
4. ~~Güç kesintisi ve bozulma testleri.~~ Tamamlandı.
5. ~~Kanonik CBOR kodlaması ve Rust API taslağı.~~ Tamamlandı.

**Aşama 1 — Yerel MVP.** Tamamlandı (2026-10-28). Bir aylık kullanım denemesi proje sahibinin kararıyla atlandı.

**Aşama 2 — Uzak ve senkron.** Tamamlandı (2026-10-29): şifreleme, uzak hedefler, arka plan hizmeti, senkron. Bir aylık senkron denemesi, proje sahibi kararı Claude'a bıraktığı için atlandı.

**Aşama 3 — Geliştirici ve ekosistem.** Tamamlandı (2026-10-29). İşler `docs/ROADMAP.md` §5'te:

1. ~~Git içe/dışa aktarma (`docs/GIT.md`).~~ Tamamlandı (2026-10-29); aşamanın çıkış kriteri karşılandı.
2. ~~Dal ve birleştirme (`docs/BRANCH.md`).~~ Tamamlandı (2026-10-29).
3. ~~Arama (`docs/SEARCH.md`).~~ Tamamlandı (2026-10-29).
4. ~~C ABI ve Python SDK (`docs/SDK.md`).~~ Tamamlandı (2026-10-29).
5. ~~WebAssembly eklenti sistemi (`docs/PLUGIN.md`).~~ Tamamlandı (2026-10-29).
6. ~~Metin diff eklentisi (`docs/TEXT.md`).~~ Tamamlandı (2026-10-29).

**Aşama 4 — Arayüzler ve çok kullanıcı.** Tamamlandı (2026-10-30). İşler `docs/ROADMAP.md` §6'da:

1. ~~Masaüstü arayüzü (`docs/DESKTOP.md`).~~ Tamamlandı (2026-10-30).
2. ~~Web arayüzü (`docs/WEB.md`).~~ Tamamlandı (2026-10-30).
3. ~~Kullanıcılar ve izinler (`docs/USERS.md`).~~ Tamamlandı (2026-10-30).
4. ~~Denetim kaydı (`docs/AUDIT.md`).~~ Tamamlandı (2026-10-30).
5. ~~Paylaşım (`docs/SHARE.md`).~~ Tamamlandı (2026-10-30).

**Aşama 5 — Kurumsal.** Devam ediyor. İşler `docs/ROADMAP.md` §7'de, sırasıyla:

1. ~~Merkezi kimlik (`docs/IDENTITY.md`).~~ Tamamlandı (2026-10-30).
2. ~~Çok kiracılı kullanım (`docs/TENANTS.md`).~~ Tamamlandı (2026-10-30).
3. ~~Replikasyon ve yüksek erişilebilirlik (`docs/REPLICATION.md`).~~ Tamamlandı (2026-10-30).
4. ~~Değiştirilemez arşiv (`docs/ARCHIVE.md`).~~ Tamamlandı (2026-10-30).
5. ~~Uyumluluk raporları (`docs/REPORTS.md`).~~ Tamamlandı (2026-10-30).

Aşama 5'in bütün işleri tamamlandı; aşama, çıkış kriteri olan ilk kurumsal pilot kurulumla biter.

**Belgelerdeki "sonra" işleri.** Proje sahibi 2026-11-02'de belgelerdeki (`docs/*.md`, "Not part of this work item" tabloları) bekleyen bütün işlerin sırayla yapılmasını istedi. Sıra ve durum:

1. ~~Syslog'a kopya (`--audit-syslog`), CLI yedeklerinin denetim kaydı, HTTP üzerinden Git'te dal silme ve force push.~~ Tamamlandı.
2. ~~Kiracı sınırları, yönetici kiracının sayfalardan kiracı yönetmesi, kiracı başına zamanlanmış işler.~~ Tamamlandı.
3. ~~OIDC gruplarından kullanıcı oluşturma.~~ Tamamlandı.
4. ~~Yedek sunucuya bağlantılar ve denetim kaydı kopyası (`apeiron/web` ref'i).~~ Tamamlandı.
5. ~~Yasal saklama kilitleri (FORMAT.md §17).~~ Tamamlandı.
6. ~~Raporun ISO/IEC 27001 maddelerine eşlenmesi ve Ed25519 ile imzalanması.~~ Tamamlandı.
7. ~~Dosyalarda etiketler (`user.xdg.tags`, yalnızca Linux).~~ Tamamlandı.
8. Eklentiler: ~~YAML birleştirme~~, ~~depoda taşınan eklentiler (`apeiron/plugins` ref'i)~~; kalan: eklenti mağazası, diğer eklenti türleri (depolama, içe aktarıcı, hook, entegrasyon).
9. SSH üzerinden Git.
10. SAML.
11. Sunucusuz, cihazdan cihaza senkron.
12. ~~Let's Encrypt (ACME).~~ Tamamlandı; CI Pebble ile sınar, gerçek Let's Encrypt denenmedi.
13. İlk sürüm: ~~kurulum dosyaları, simgeler, indirilebilir eklentiler~~ (`Release` iş akışı üretir ve dener); ~~yayımlama~~: 0.1.0 2026-11-18'de proje sahibinin onayıyla yayımlandı (`v0.1.0`). Sonraki etiket ve yayımlar da onay ister; paketler imzasızdır.

Bu listede olmayan, belgelerin istediği ama yazılmamış işler `docs/ROADMAP.md` §8'dedir. Proje sahibi 2026-11-06'da sırayı Claude'a bıraktı: ~~bozuk nesneyi kopyadan onarma~~, ~~dışlama kuralları~~, ~~eski yedekleri budama~~, ~~performans ölçümü (bu makinede, `docs/PERFORMANCE.md`; Raspberry Pi 4 için cihaz gerekir)~~ (tamamlandı), ~~tar, zip ve 7z içe aktarma, dışa aktarımı bölme~~, ~~JSON şemaları~~, ~~Cargo ile kurulum (`cargo install --git`; proje sahibi Python wheel ve tipli sınıf istemedi)~~, ~~macOS etiketleri~~, ~~PDF ve ofis dosyalarında metin arama (`plugins/documents`)~~, ardından §8'in kalanı küçükten büyüğe. Paket adları `-rs` ile biter (`apeiron-rs`, `apeiron-cli-rs` ...; proje sahibinin kararı, 2026-11-06); klasör ve kod adları, `apeiron` komutu ve `libapeiron` değişmez; `ape`, `apeiron`'u çalıştıran kısa ek addır (2026-11-20). `cargo -p` paket adını ister. crates.io'ya yayımlamak geri alınamaz, ayrıca onay ister; proje sahibi 2026-11-06'da sonraya bıraktı.

**Bitirme.** Proje sahibi 2026-11-17'de 0.1.0 yayımlanmadan önce §8'in kalan bütün işlerinin yazılmasını istedi. Sıra küçükten büyüğe: ~~raporlarda GDPR~~, ~~işlem günlüğü (`apeiron oplog`)~~, ~~inceleme/onay/yorum (`apeiron review`, `docs/REVIEW.md`, masaüstü ve web sayfası)~~, ~~API'nin uzak kipi (`apeiron call`, `web token`, `web --schedule`)~~, ~~SSH üzerinden Git (`apeiron git ssh`)~~, ~~eklenti mağazası, içe aktarıcı ve kanca eklentileri~~ (Git eklenti olmadı, ADR-049), ~~SAML (`apeiron web saml`, saml-rs, ADR-050; Keycloak 26 ile denendi)~~, ~~sunucusuz senkron (`apeiron peer serve`, `peer://`, ADR-051)~~, ~~ağa ulaşan depolama ve entegrasyon eklentileri (`--allow net:`, `plugin://`, `backup-done`, ADR-052)~~; ~~0.1.0 yayımı~~ (2026-11-18). Format yükseltme aracı, format 2. sürüme geçene kadar taşıyacağı bir şey olmadığı için bekler.

**0.1.0 sonrası.** Proje sahibi 2026-11-18'de masaüstüyle aynı ekranlara sahip bir terminal arayüzü istedi: ~~`apeiron tui` (`crates/apeiron-tui`, `docs/TUI.md`, ADR-053)~~. Ekranları sayfaların işlemlerini (`apeiron::json`) ve sözlüğünü (`web/i18n.js`, yalnızca terminalin metinleri `tui_` önekli) kullanır; ekranı olmayan bilgisayarda `apeiron-desktop` çökmek yerine `apeiron tui`'yi önerir.

**Benimseme özellikleri (`docs/ROADMAP.md` §9).** Proje sahibi 2026-11-20'de kişisel geliştiriciler ve kurumlar için 13 özellik istedi; sırası §9'dadır, her biri bitince bir sonraki küçük sürüm (0.2.0, 0.3.0 ...) etiketlenir ve yayımlanır. Bu sürümler için onay verildi; taslak, `Release` iş akışı geçince yayımlanır. Kararlar: `.gitignore` yalnızca `--gitignore` ile okunur (ADR-039 varsayılan kalır); sürümler yalnızca Sigstore ile imzalanır (ücretli Apple/Windows sertifikası yok); paketler Homebrew (`efe-clk/homebrew-apeiron`), AUR, winget, Chocolatey, Flathub, RPM, Nix; AUR ve Chocolatey için hesap anahtarını proje sahibi ekler; crates.io ertelenmiş kalır. Dış güvenlik denetimi proje sahibinin seçeceği üçüncü tarafa kalır. İlerleme (2026-11-20): ~~0.2.0 metrikler/webhook~~, ~~0.3.0 ön ayarlar/`--gitignore`/dotfiles~~ (sync'te kural kaldırılınca silme yayan eski hata da düzeltildi, `left-out/`), ~~0.4.0 fidye yazılımı alarmı~~, ~~0.5.0 kota/hız sınırı/SCIM~~, ~~0.6.0 fuzz/Sigstore~~ (`apeiron` ikilisi Wasmtime yüzünden henüz bayt bayt aynı değil), ~~0.7.0 RPM/Nix/Homebrew~~ (AUR, Chocolatey, winget hesap bekler; Flathub hazırlanmadı), ~~0.8.0 `apeiron mount`~~ (Windows yok), ~~0.9.0 restic/Borg/Git LFS~~, ~~0.10.0 yapay zekâ ajanı kayıt noktaları/MCP~~, ~~0.11.0 tutarlı yedekler~~, ~~0.12.0 anahtar yönetimi~~ (Google Cloud KMS denenmedi), ~~0.13.0 rclone~~, ~~0.14.0 OpenTelemetry~~; §9 tamamlandı. 0.8.0 ayrı yayımlanmadı, `mount` 0.9.0 ile çıktı ve yalnızca Linux'ta. Her sürümden sonra Homebrew tap'i `packaging/manifests.py` ile güncellenir.

**Ertelenmiş işler (`docs/ROADMAP.md` §10).** Proje sahibi 2026-12-01'de belgelerin "sonra" dediği işlerin sırayla yapılmasını istedi; paket oluşturma ve yayımlama ertelendi, bu işler için sürüm etiketlenmez. Cihaz, hesap ya da üçüncü taraf gerektirenler (Pi 4, AUR/Chocolatey/winget/Flathub, Google Cloud KMS, pilot, dış denetim) bekler. Sıra ve durum §10'daki tablodadır; her iş bitince tablo güncellenir.

## Çalışma düzeni

- Proje `efe-clk/apeiron` reposuyla eşzamanlı ilerler: yapılan iş commit edilir, `master`'a push edilir, CI arka planda beklenir; CI kırılırsa önce o düzeltilir. Push'tan sonra `cargo install --locked --path crates/apeiron-cli`.
- Küçük işler 2-3'lü gruplar halinde yapılır: her biri ayrı commit, sonra tek push, tek CI beklemesi, tek kısa Türkçe rapor.
- Her commit öncesi: `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings`, `cargo test`; belgelerde X.md ile X.tr.md aynı başlıklara ve tablo satır sayılarına sahip olmalıdır.
- Derleme çıktısı `/tmp`'ye veya oturumun geçici çalışma klasörüne yönlendirilmez (`CARGO_TARGET_DIR`, `--target-dir`); Cargo'nun varsayılan `target/` klasörü kullanılır. `/tmp` RAM'de tutulur ve kullanıcı başına yaklaşık 6 GiB kotası vardır; kota dolunca derleme `Disk quota exceeded` hatası verir, `rust-lld` de SIGBUS ile çöker.
- Metin ve belgeler eklentileri ayrı workspace'lerdir: `plugins/text`, `plugins/documents` (`--manifest-path` ile; wasm `--target wasm32-wasip2`). `cargo test`'in eklenti testleri `rustup target add wasm32-wasip2` ister.
- Belgelerin uyumunu `crates/apeiron-cli/tests/docs.rs` denetler; yeni komut, seçenek, işlem veya crate belgelenmeden `cargo test` geçmez.
- Python SDK testi: `cargo build -p apeiron-ffi-rs && APEIRON_LIB=target/debug/libapeiron.so PYTHONPATH=sdk/python/src python3 -m unittest discover -s sdk/python/tests`.
- FFI belge yorumları ya da istek ve sonuç türleri değişince C başlığı ve `sdk/schema/apeiron.schema.json` `APEIRON_BLESS=1 cargo test -p apeiron-ffi-rs` ile yeniden üretilir.
- Proje sahibinin kararını gerektiren işler atlanır ve not edilir; parolalar ve kişisel bilgiler hiçbir dosyaya yazılmaz.
