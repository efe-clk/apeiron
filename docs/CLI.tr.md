> **English:** [CLI.md](CLI.md)

# Apeiron Komut Satırı Arayüzü

> **Durum: Devam ediyor.** `apeiron` komutunun başvuru belgesidir. Tamamlandı olarak işaretlenen kısımlar bugün çalışır.

CLI, Apeiron'un ilk arayüzüdür. Diğer tüm arayüzler gibi yalnızca herkese açık API'yi kullanır ([API.tr.md](API.tr.md)); çekirdeğe üçüncü taraf bir programın sahip olmadığı hiçbir erişimi yoktur.

## 1. İlkeler

| İlke | Kural | Durum |
| --- | --- | --- |
| Yalnızca API | CLI yalnızca herkese açık `apeiron` crate'ini çağırır; `apeiron daemon`, `web` ve `ui`, aynı crate'i kullanan `apeiron-daemon` ve `apeiron-server` crate'lerini başlatır | Tamamlandı |
| Veri asla sessizce yok edilmez | Açık bir seçenek istemedikçe hiçbir komut var olan dosyaların üzerine yazmaz ya da onları silmez | Tamamlandı |
| Makinece okunabilir çıktı | Her komut `--json` kabul eder ve o zaman standart çıktıya tek bir JSON belgesi yazar | Tamamlandı |
| İlerleme | Uzun komutlar, standart hata bir terminalse ilerlemeyi orada gösterir | Tamamlandı |
| Güvenli iptal | Ctrl+C komutu durdurur; depo önceki durumunda kalır (eski ya da yeni, asla yarım) | Tamamlandı |
| Okunamayan dosyada devam | Okunamayan bir dosya raporlanır ve atlanır; yedek devam eder | Tamamlandı |
| Açık çıkış kodları | Her sonucun kendi çıkış kodu vardır (bölüm 5) | Tamamlandı |
| Kısa ad | `ape` aynı komuttur: yanındaki `apeiron`'u aynı argümanlarla çalıştırır; her paket ve `cargo install` ikisini de kurar | Tamamlandı |

## 2. Deponun seçilmesi

| Kaynak | Örnek | Öncelik |
| --- | --- | --- |
| `--repo` seçeneği | `apeiron --repo /mnt/backup/apeiron log` | 1 |
| `APEIRON_REPO` ortam değişkeni | `export APEIRON_REPO=/mnt/backup/apeiron` | 2 |

İkisi de verilmezse komut bir kullanım hatasıyla durur. Harici diskteki bir depo, o diskteki bir yolda duran sıradan bir depodur.

### 2.1 Şifreli depolar

`apeiron init --encrypt <path>` yeni bir parolayı iki kez sorar ve kurtarma anahtarını bir kez yazdırır ([FORMAT.tr.md](FORMAT.tr.md) §14). Şifreli bir depodaki diğer her komut parolayı ya da kurtarma anahtarını ister:

| Kaynak | Örnek | Öncelik |
| --- | --- | --- |
| `--password-file` seçeneği | `apeiron --password-file ~/.config/apeiron/password log` | 1 |
| `APEIRON_PASSWORD_FILE` ortam değişkeni | `export APEIRON_PASSWORD_FILE=~/.config/apeiron/password` | 2 |
| Terminalde, gösterilmeden sorulur | `Password or recovery key:` | 3 |

Dosyanın ilk satırı paroladır; `init --encrypt` yeni parolayı da oradan okur. Yanlış bir parola ya da kurtarma anahtarı komutu 1 çıkış koduyla ve `key` hata türüyle bitirir. `--json` ile `init`, `recovery_key` alanını ekler.

Bir parolayı değiştirmek için yenisi `apeiron key add` ile eklenir, eskisi `apeiron key list` içinde bulunur (depoyu o açtıysa `(in use)` ile işaretlidir) ve `apeiron key remove <id>` ile silinir. Kimliğin ilk 8 karakteri yeterlidir. Son anahtar silinemez; `key remove`, `gc` gibi depoyu yalnız kullanmak ister.

### 2.2 Uzak depolar

Uzak depo, deponun başka bir yerdeki eksiksiz bir kopyasıdır ([FORMAT.tr.md](FORMAT.tr.md) §15). `apeiron remote add disk /run/media/user/disk/apeiron` bir klasöre ad verir; `apeiron push disk` yalnızca klasörde henüz olmayanı kopyalar ve klasör daha sonra her depo gibi, aynı parolayla açılabilir. `apeiron pull disk` snapshot'ları geri getirir. Bir ref yalnızca ileri gider: iki kopyada da ötekinde olmayan snapshot'lar varsa komut bir çatışmayla durur ve hiçbir şeyi değiştirmez.

Bir ev sunucusuna SFTP ile ulaşılır: `apeiron remote add nas sftp://user@nas.local/srv/apeiron`. Apeiron, `ssh` gibi, SSH ajanındaki anahtarlarla ya da parolasız `~/.ssh/id_ed25519`, `id_ecdsa` veya `id_rsa` ile oturum açar ve sunucuyu `~/.ssh/known_hosts` ile denetler; orada olmayan bir sunucu reddedilir, bu yüzden önce bir kez `ssh` ile bağlanılır. SFTP uzak deposunu yalnızca şifreli bir depo kullanabilir.

Bulut depolamaya S3 ile ulaşılır: `apeiron remote add cloud 's3://bucket/apeiron?endpoint=https://s3.example.com&region=eu-1'`. `endpoint`, Amazon dışındaki S3 uyumlu hizmetler için gerekir. Anahtarlar `AWS_ACCESS_KEY_ID` ve `AWS_SECRET_ACCESS_KEY` değişkenlerinden okunur; asla kaydedilmez. Hizmet koşullu yazmayı desteklemelidir ve S3 uzak deposunu yalnızca şifreli bir depo kullanabilir.

Google Drive, OneDrive, Backblaze B2, Dropbox ve rclone'un ulaştığı diğer hizmetler rclone üzerinden kullanılır: `apeiron remote add drive rclone:gdrive:backups/apeiron`; burada `gdrive`, `rclone config`'in bir uzak deposudur. rclone kurulu olmalıdır; Apeiron onu her push, pull ya da clone için yalnızca bu bilgisayarda başlatır ve ardından durdurur ([FORMAT.tr.md](FORMAT.tr.md) §15.1). rclone uzak deposunu yalnızca şifreli bir depo kullanabilir.

## 3. Komutlar

| Komut | Ne yapar | Durum |
| --- | --- | --- |
| `apeiron init <path> [--encrypt]` | Boş bir depo oluşturur; `--encrypt` onu bir parolayla şifreler (bölüm 2.1) | Tamamlandı |
| `apeiron backup <folder>\|--source <kind>:<target> [--pause] [--ref <name>] [--message <text>] [--author <text>] [--host <text>] [--exclude <pattern>]... [--gitignore] [--reread] [--alarm-percent <n>] [--hold-on-alarm]` | Klasörü yeni bir snapshot olarak saklar ve ref'i ona taşır (varsayılan ref: `main`); fidye yazılımına karşı uyarır (§4.3); `--source` bunun yerine bir veritabanı dökümünü, bir dosya sistemi anlık görüntüsünü ya da bir birimi yedekler ([CONSISTENT.tr.md](CONSISTENT.tr.md)) | Tamamlandı |
| `apeiron log [<ref>] [--grep <metin>]` | Bir ref'in snapshot'larını en yeniden başlayarak listeler; `--grep`, mesajı, yazarı, makinesi ya da üst verisi metni büyük-küçük harf ayırmadan içerenleri bırakır | Tamamlandı |
| `apeiron ls <snapshot> [<path>]` | Bir snapshot'taki dosya ve klasörleri listeler | Tamamlandı |
| `apeiron diff <snapshot> <snapshot> [--text]` | İki snapshot arasında eklenen, silinen ve değişen dosyaları listeler; `--text` bir eklentinin işlediği dosyaların değişen satırlarını da gösterir ([TEXT.tr.md](TEXT.tr.md)) | Tamamlandı |
| `apeiron restore <snapshot> <target> [--path <path>] [--overwrite]` | Bir snapshot'ı (ya da içindeki bir yolu) yeni ya da boş bir klasöre yazar; `--overwrite` ile herhangi bir klasöre yazar: snapshot'taki dosyalar aynı yoldakilerin yerini alır (her biri eskisinin yanına yazılıp üzerine taşınır), diğer dosyalar kalır, türü farklı bir yol (snapshot'ta dosya olan yerde bir klasör gibi) uyarıyla olduğu gibi bırakılır | Tamamlandı |
| `apeiron export <snapshot> <file> [--format <format>] [--path <path>] [--split <size>]` | Bir snapshot'ı (ya da içindeki bir yolu) yeni bir `.tar`, `.zip` ya da `.7z` dosyasına yazar; `--format` verilmezse biçimi dosya uzantısı belirler `--split` onu ardından bu boyutta `<file>.001`, `<file>.002` … parçalarına böler; sınırı olan bir disk ya da hizmet içindir, kısa süre ikisinin yerini ister, parçaları sırayla birleştirmek dosyayı geri verir (Linux ve macOS'ta `cat file.0* > file`, Windows'ta `copy /b`) | Tamamlandı |
| `apeiron import <file> [--ref <name>] [--format tar\|tar.gz\|zip\|7z\|rar] [--message <metin>]` | Bir `.tar`, `.tar.gz`, `.tgz`, `.zip`, `.7z` ya da `.rar` arşivini ya da bir içe aktarıcı eklentinin okuduğu başka bir biçimi bir ref'in (varsayılan `main`) yeni snapshot'ı olarak saklar, bölüm 4.2 | Tamamlandı |
| `apeiron plugin search [<text>] [--store <url>]`, `apeiron plugin install <name> [--store <url>]`, `apeiron plugin index <file.wasm>...` | Bir mağazanın eklentilerini listeler, birini SHA-256'sını mağazanın indeksine göre denetledikten sonra kurar ya da bir indeks yazdırır ([PLUGIN.tr.md](PLUGIN.tr.md) §6) | Tamamlandı |
| `apeiron plugin add <file.wasm> --allow net:<host>`, `apeiron plugin settings <name> [<text>]` | Ağa ulaşan bir eklentiyi istediği ana makinelere izin vererek kurar ve bir kancanın aldığı ayarları gösterir ya da belirler ([PLUGIN.tr.md](PLUGIN.tr.md) §2.2, §3.1) | Tamamlandı |
| `apeiron restore-test [<snapshot>] [--sample-mb <n>]` | Bir snapshot'tan rastgele bir örneği (varsayılan 100 MiB) geçici bir klasöre geri yükler, her dosyayı denetler ve klasörü siler; bir dosya bozuksa çıkış kodu 4'tür | Tamamlandı |
| `apeiron daemon run\|once\|status\|metrics\|test-webhooks [--priority low\|normal] [--tenant <name>]` | Zamanlanmış işleri, `--priority normal` verilmedikçe düşük işlemci ve disk önceliğiyle çalıştırır; `run`, `--no-notify` verilmedikçe bir iş başarısız olmaya başlayınca masaüstü bildirimi gösterir ([DAEMON.tr.md](DAEMON.tr.md) §2) ve `--metrics <address>` ile Prometheus'a yanıt verir (§7); `metrics` metrikleri yazdırır, `test-webhooks` webhook'ları dener (§8); `--tenant` bir web sunucusu kiracısının işlerini çalıştırır (§3.1) | Tamamlandı |
| `apeiron refs` | Tüm ref'leri ve gösterdikleri snapshot'ları listeler | Tamamlandı |
| `apeiron oplog [-n <count>]` | Depoyu değiştiren işlemleri en yenisi önce listeler: zaman, sonuç, kullanıcı, işlem ve üzerinde çalıştığı şey ([FORMAT.tr.md](FORMAT.tr.md) §9.5) | Tamamlandı |
| `apeiron verify` | Her paketi, indeksi ve nesneyi okuyup denetler | Tamamlandı |
| `apeiron repair [--from <remote> [--rate <hız>]]` | Bayat ref kilitlerini kaldırır, kaybolan reflog satırlarını ekler ve bozuk indeks dosyalarını yeniler; `--from` ayrıca bozuk ya da eksik veriyi tam bir kopyadan yerine koyar ([FORMAT.tr.md](FORMAT.tr.md) §8.3), bir kısmı hiçbir kopyada sağlam değilse çıkış kodu 4'tür | Tamamlandı |
| `apeiron prune <ref> [--keep-last <n>] [--keep-daily <n>] [--keep-weekly <n>] [--keep-monthly <n>] [--keep-yearly <n>] [--dry-run]` | Kuralların adlandırdığı snapshot'ları tutar ve ref'i bu kısa geçmişin bir kopyasına taşır ([FORMAT.tr.md](FORMAT.tr.md) §13.4); yeri sonra `gc` boşaltır. Senkron ref'i ya da saklama kuralı veya yasal saklama kilidi altındaki ref reddedilir | Tamamlandı |
| `apeiron gc [--keep-days <days>] [--dry-run]` | Hiçbir ref'in ve son 90 günün (ya da `--keep-days`) hiçbir reflog satırının ulaşamadığı veriyi siler; `--dry-run` yalnızca raporlar | Tamamlandı |
| `apeiron gc --remote <remote> [--dry-run]` | Bir uzak depodan, örneğin bir replikadan, ref'lerinin ulaşamadığı veriyi siler; yalnızca bu deponun tek başına yazdığı bir uzak depo için ([FORMAT.tr.md](FORMAT.tr.md) §15.8) | Tamamlandı |
| `apeiron key list` | Şifreli bir deponun parolalarını ve kurtarma anahtarlarını listeler | Tamamlandı |
| `apeiron key add [--recovery] [--new-password-file <file>] [--external <provider>:<key>]` | Bir parola ekler (iki kez sorulur ya da dosyadan okunur); `--recovery` ile bir kez yazdırılan yeni bir kurtarma anahtarı, `--external` ile bir anahtar yönetim hizmetinin tuttuğu bir anahtar ekler ([KEYS.tr.md](KEYS.tr.md)) | Tamamlandı |
| `apeiron key rotate <id> [--to <provider>:<key>]`, `key split [--shares <n>] [--threshold <k>]`, `key join <share>...` | Bir dış anahtarı yenisiyle değiştirir; yeni bir kurtarma anahtarını eşiği onu geri veren parçalar olarak gösterir ve onları birleştirir ([KEYS.tr.md](KEYS.tr.md)) | Tamamlandı |
| `apeiron remote add <name> <url>` | Bir uzak depo ekler: harici diskteki gibi bir klasör `sftp://[user@]host[:port]/path` ya da `s3://bucket/path?endpoint=…&region=…` (bölüm 2.2) | Tamamlandı |
| `apeiron remote list` | Uzak depoları listeler | Tamamlandı |
| `apeiron remote remove <name>` | Bir uzak depoyu unutur; kopyanın kendisine dokunulmaz | Tamamlandı |
| `apeiron clone <url> <path> [--rate <hız>]` | Bir uzak kopyadan aynı parolayla yeni bir depo oluşturur, her ref'i pull eder ve uzak depoya `origin` adını verir; ikinci bir cihazı kurmanın yolu | Tamamlandı |
| `apeiron peer serve [--listen <address>] [--pair] [--no-announce]`, `apeiron peer find [--wait <seconds>]` | Şifreli bir depoyu kullanıcının diğer cihazlarına sunar; onlar onu `peer://<host>:<port>#<parmak izi>` uzak deposu olarak kullanır; `--pair` yeni bir cihazın onu on dakika boyunca kopyalamasına izin verir. `--no-announce` verilmezse yerel ağda duyurulur; `peer find` orada aynı depoyu sunan cihazları listeler ([SYNC.tr.md](SYNC.tr.md) §7) | Tamamlandı |
| `apeiron sync <folder> <remote> [--ref <name>] [--mode two-way\|send\|receive] [--dry-run] [--rate <hız>] [--exclude <pattern>]... [--gitignore]` | Bir klasörü bir uzak depo üzerinden birkaç cihazda eşit tutar: yedekler, pull eder, birleştirir, klasörü değiştirir ve push eder ([SYNC.tr.md](SYNC.tr.md)); eklenen, silinen ve değişen dosyalar için `+`, `-` ve `~`, her çatışma için bir satır yazar | Tamamlandı |
| `apeiron dotfiles add\|remove <path>...`, `dotfiles list`, `dotfiles sync <remote> [--mode two-way\|send\|receive] [--dry-run]` | Ev klasörünün `.bashrc` ve `.config/nvim` gibi seçilmiş dosyalarını birkaç cihazda eşit tutar ([SYNC.tr.md](SYNC.tr.md) §8) | Tamamlandı |
| `apeiron ref create <name> [<snapshot>]` | Bir snapshot'ta (varsayılan `main`) dal gibi bir ref oluşturur ([BRANCH.tr.md](BRANCH.tr.md)) | Tamamlandı |
| `apeiron ref delete <name>` | Bir ref'i siler; `apeiron reflog <name>` onun nereye işaret ettiğini yine gösterir | Tamamlandı |
| `apeiron merge <from> [--into <ref>] [--message <text>] [--dry-run]` | Bir snapshot'ı, genellikle bir dalı, bir ref'e (varsayılan `main`) birleştirir; çatışma varsa çıkış kodu 3'tür | Tamamlandı |
| `apeiron review open <from> [--into <ref>] --title <text> [--text <text>] [--author <name>]`, `review list [--all]`, `review show <id>`, `review comment <id> <text> [--path <file> [--line <n>]]`, `review approve <id>`, `review request-changes <id> --text <text>`, `review close <id>`, `review merge <id> [--message <text>]`, `review require <refs> [--approvals <n>]`, `review rules` | Bir dalın birleştirilmesini ister, yorum yapar, onaylar ve onaylanan sürümü birleştirir; `require`, ref'lerin yalnızca yeterli onaylı bir inceleme birleştirilerek değişmesini sağlar ([REVIEW.tr.md](REVIEW.tr.md)) | Tamamlandı |
| `apeiron cherry-pick <snapshot> [--into <ref>] [--message <text>] [--dry-run]` | Bir snapshot'ın yaptığı değişiklikleri bir ref'e (varsayılan `main`) yeni bir snapshot olarak kopyalar; çatışma varsa çıkış kodu 3'tür ([BRANCH.tr.md](BRANCH.tr.md) §4) | Tamamlandı |
| `apeiron rebase <branch> [--onto <snapshot>] [--dry-run]` | Bir dalın, `--onto`'da (varsayılan `main`) olmayan snapshot'larını onun üstüne kopyalar ve dalı oraya taşır; çatışma varsa çıkış kodu 3'tür ([BRANCH.tr.md](BRANCH.tr.md) §5) | Tamamlandı |
| `apeiron switch <snapshot> <folder> [--dry-run]` | Bir çalışma klasörünün bir snapshot'ı, çoğunlukla bir dalı tutmasını sağlar; önce klasörün tuttuğunu kaydeder ([BRANCH.tr.md](BRANCH.tr.md) §6); eklenen, silinen ve değişen dosyalar için `+`, `-` ve `~` yazar | Tamamlandı |
| `apeiron search [<pattern>] [--text <text>] [--larger <size>] [--smaller <size>] [--after <date>] [--before <date>] [--tag <tag>]... [--in <snapshot>] [--history] [--limit <n>]` | Bir snapshot'ta (varsayılan `main`) ya da `--history` ile önceki her snapshot'ta da dosyaları, klasörleri ve bağlantıları ada, boyuta, değiştirilme gününe ve metne göre bulur; metin eşleşmeleri için `path:line: text` yazar, `--history` ile her sonucun önüne snapshot'ı ve zamanını koyar ([SEARCH.tr.md](SEARCH.tr.md)); `--save <ad>`, `--saved <ad>`, `--list-saved` ve `--forget <ad>` aramaları bir adla saklar ([SEARCH.tr.md](SEARCH.tr.md) §6) | Tamamlandı |
| `apeiron duplicates [<snapshot>] [--smallest <boyut>]` | Bir snapshot'ta içeriği birden fazla yolda bulunan dosyaları, en çok yer kaplayan gruplar önce olmak üzere listeler ([SEARCH.tr.md](SEARCH.tr.md) §5) | Tamamlandı |
| `apeiron web [--listen <address>] [--cert <file> --key <file> \| --plain \| --acme <email> --acme-domain <name>...] [--folder <path>]...` | `--repo` deposunun arayüzünü başka bilgisayarlara sunar; `--cert` ve `--key` verilmezse kendinden imzalı bir sertifikayla TLS üzerinden, ad ve parolayla oturum açmış kullanıcılara; kullanıcılara yalnızca `--folder` içindeki klasörler (varsayılan ev klasörü) verilebilir ([WEB.tr.md](WEB.tr.md)) | Tamamlandı |
| `apeiron web user add <name> --role <admin\|member\|reader> [--backup <ref>]... [--folder <path>]... [--oidc <kimlik>] [--max-bytes <boyut>]` | Web arayüzüne, kullanabileceği yedekler, klasörler ve kotasıyla bir kullanıcı ekler; kimlik sağlayıcısı üzerinden oturum açmıyorsa parolayı sorar; `user change`, `user password`, `user second-factor`, `user remove` ve `user list` kullanıcıları yönetir ([USERS.tr.md](USERS.tr.md)) | Tamamlandı |
| `apeiron web audit show [--user <name>] [--limit <n>]`, `apeiron web audit verify` | Web arayüzünün denetim kaydındaki en yeni olayları gösterir ya da özet zincirini denetleyip son olayın özetini yazar; bir satır değiştirilmiş, silinmiş ya da yeri değiştirilmişse çıkış kodu 4'tür ([AUDIT.tr.md](AUDIT.tr.md)) | Tamamlandı |
| `apeiron web oidc set --issuer <url> --client-id <id> --address <url>`, `oidc group <group> --role <role>`, `oidc ungroup <group>`, `oidc show`, `oidc check`, `oidc remove` | OpenID Connect kimlik sağlayıcısı üzerinden oturum açmayı ayarlar, gösterir, dener ya da kapatır ve gruplarından kullanıcılar oluşturur ([IDENTITY.tr.md](IDENTITY.tr.md)) | Tamamlandı |
| `apeiron web saml set --metadata <file> --address <url>`, `saml group <group> --role <role>`, `saml ungroup <group>`, `saml show`, `saml remove` | Aynısını bir SAML 2.0 kimlik sağlayıcısı üzerinden yapar; `show` sağlayıcı için bu sunucunun meta verisini yazdırır ([IDENTITY.tr.md](IDENTITY.tr.md) §6) | Tamamlandı |
| `apeiron web token add <user> --name <name>`, `web token list [<user>]`, `web token remove <user> <name>` | Bir programın web sunucusunun API'sini bir kullanıcı olarak kullanmasını sağlayan erişim belirteçleri; yenisi bir kez gösterilir ([API.tr.md](API.tr.md) §2.1) | Tamamlandı |
| `apeiron call <operation> [<request>] [--server <url> --token-file <file> [--ca <pem>]]` | API'nin herhangi bir işlemini bir JSON isteğiyle (`-` onu standart girdiden okur) çalıştırır ve sonucu JSON olarak yazdırır; `--repo` üzerinde ya da bir web sunucusunda ([API.tr.md](API.tr.md) §2.1) | Tamamlandı |
| `apeiron web share list`, `apeiron web share remove <id>` | Web arayüzünün hâlâ çalışan paylaşım bağlantılarını listeler ya da birini hemen durması için kaldırır ([SHARE.tr.md](SHARE.tr.md)) | Tamamlandı |
| `apeiron web tenant add <name> --host <host> --repo <path> [--folder <path>]... [--password-file <path>]`, `tenant limit <name> [--max-bytes <size>] [--max-jobs <n>]`, `tenant list`, `tenant remove <name>` | Tek bir sunucunun hizmet ettiği, her biri kendi ana makinesinde kendi deposu, kullanıcıları, denetim kaydı, bağlantıları ve sınırlarıyla duran kurumları yönetir; `apeiron web --tenants` hepsini sunar, `--tenant <name>` ise `user`, `audit`, `share` ve `oidc` komutlarını onlardan birinde çalıştırır ([TENANTS.tr.md](TENANTS.tr.md)) | Tamamlandı |
| `apeiron checkpoint save\|list\|undo`, `apeiron mcp [--write]` | Bir yapay zekâ ajanının çalıştığı klasörün kontrol noktaları, turunu ya da oturumunu geri alma ve Model Context Protocol üzerinden deponun geçmişi ([AGENTS.tr.md](AGENTS.tr.md)) | Tamamlandı |
| `apeiron mount <folder> [--remote <url>]` | Ctrl+C'ye ya da çözülene kadar her snapshot'ı boş bir klasörde salt okunur bir klasör olarak gösterir; `--remote` ile burada kopyası olmayan bir uzak deponunkini; Linux ([MOUNT.tr.md](MOUNT.tr.md)) | Tamamlandı |
| `apeiron tui` | Masaüstü arayüzünün ekranlarını terminalin içinde, verilmişse `--repo` deposu açık olarak gösterir ([TUI.tr.md](TUI.tr.md)) | Tamamlandı |
| `apeiron ui [--no-browser]` | Masaüstü arayüzünü varsayılan tarayıcıda, verilmişse `--repo` deposu açık olarak açar; `--no-browser` bunun yerine adresi yazar ([DESKTOP.tr.md](DESKTOP.tr.md)) | Tamamlandı |
| `apeiron plugin add <file.wasm>` | Bir eklentiyi denetler ve kullanıcı için kurar; bundan sonra bir birleştirme ya da senkron, işlediği dosyaları çatışma kopyası yerine onun birleştirmesine bırakır ([PLUGIN.tr.md](PLUGIN.tr.md)) | Tamamlandı |
| `apeiron plugin list` | Kurulu eklentileri listeler | Tamamlandı |
| `apeiron plugin remove <name>` | Bir eklentiyi kaldırır | Tamamlandı |
| `apeiron restic import <repository> [--ref <name>]`, `apeiron borg import <repository> [--ref <name>]` | restic'in ya da Borg'un henüz içe alınmamış her snapshot'ını ya da arşivini kendi zamanıyla içe aktarır (§4.4) | Tamamlandı |
| `apeiron git import <git-repo> [--prefix <name>]` | Bir Git deposunun her dalını, etiketini ve uzak takip dalını geçmişiyle `git/` altında saklar ([GIT.tr.md](GIT.tr.md)) | Tamamlandı |
| `apeiron git export <git-repo> [--prefix <name>]` | Onları aynı commit kimlikleriyle bir Git deposuna geri yazar; biri yeniden üretilemezse çıkış kodu 3'tür | Tamamlandı |
| `apeiron git ssh --user <name> [--tenant <name>]`, `apeiron git ssh-key <user> <key.pub> [--tenant <name>]` | Web sunucusunun bir kullanıcısı olarak SSH üzerinden `git clone`, `fetch` ve `push`'u sunar; bir anahtar için SSH sunucusu çalıştırır; `ssh-key` bunun `authorized_keys` satırını yazdırır ([GIT.tr.md](GIT.tr.md) §7.2) | Tamamlandı |
| `apeiron push <remote> [<ref>] [--rate <hız>] [--replace]` (`prune`'dan sonra `--replace` uzak deponun izlemesini sağlar, [FORMAT.tr.md](FORMAT.tr.md) §13.4) | Bir ref'in (varsayılan `main`) snapshot'larını uzak depoya kopyalar ve ref'i orada taşır | Tamamlandı |
| `apeiron pull <remote> [<ref>] [--rate <hız>]` | Bir ref'in snapshot'larını uzak depodan kopyalar ve yerel ref'i ileri taşır | Tamamlandı |
| `apeiron report [--verify] [--remotes] [--stale-days <n>] [--all-tenants] [--web [--tenant <name>] [--since <date>]] [--standard iso27001\|soc2\|gdpr\|nis2] [--out <file> [--sign <key>]]`, `report key <file>`, `report check <file>` | Bir uyumluluk raporunu Markdown olarak (ya da `--json` ile JSON olarak) yazdırır: yedekler, bütünlük, kopyalar, koruma, saklama ve yasal saklama kilitleri, `--web` ile kullanıcılar ve denetim kaydı, `--standard` ile maddelerine eşlenmiş gerçekler; `--sign` ile imzalanır, `report check` ile denetlenir (REPORTS.tr.md §5.1); bir sorun varsa çıkış kodu 3, bozuk veri varsa 4 ([REPORTS.tr.md](REPORTS.tr.md)) | Tamamlandı |
| `apeiron retention add <refs> --days <n>`, `apeiron retention list` | Bir adın ya da ardından `*` gelen bir önekin eşleştiği ref'leri arşiv olarak tutar: yalnızca ileri giderler ve son değişikliklerinden bu yana gün sayısı geçene kadar silinmezler; bir kural asla kaldırılamaz ([ARCHIVE.tr.md](ARCHIVE.tr.md)) | Tamamlandı |
| `apeiron plugin share <name>`, `plugin unshare <name>`, `plugin list --shared`, `plugin add --from-repo <name>` | Eklentileri depoda taşır ve depodan kurar ([PLUGIN.tr.md](PLUGIN.tr.md) §5) | Tamamlandı |
| `apeiron tag <file>... [--add <tag>]... [--remove <tag>]...` | Diskteki dosyaların, yedeklerin sakladığı ve `search --tag`'in bulduğu etiketlerini gösterir ya da değiştirir; Linux ve macOS ([SEARCH.tr.md](SEARCH.tr.md) §1.1) | Tamamlandı |
| `apeiron hold add <refs> --reason <text>`, `hold list`, `hold lift <id> --reason <text>` | Ref'leri, sahip oldukları her sürümle kaldırılana kadar tutan bir yasal saklama kilidi koyar; kaldırma kalıcı olarak kaydedilir ([ARCHIVE.tr.md](ARCHIVE.tr.md) §2.1) | Tamamlandı |
| `apeiron push --all <remote> [--rate <hız>]`, `apeiron pull --all <remote> [--rate <hız>]` | Bir replikayı ya da yedek sunucuyu güncel tutmak için her ref'i push ya da pull eder; çatışmalı bir ref bırakılır ve adlandırılır, diğerleri kopyalanır; o zaman çıkış kodu 3'tür ([REPLICATION.tr.md](REPLICATION.tr.md)) | Tamamlandı |
| `apeiron web … [--replicate <remote>]... [--standby]` | Her yedekten sonra her ref'i her replikaya push eder ya da yedek almayan bir yedek sunucu kopyası sunar ([REPLICATION.tr.md](REPLICATION.tr.md)) | Tamamlandı |
| `apeiron web … --schedule` | Zamanlanmış işleri sunucunun içinde, onun deposu ve klasörleri üzerinde çalıştırır; bir admin onları herhangi bir bilgisayardan Zamanlama sayfasında düzenler ([DAEMON.tr.md](DAEMON.tr.md) §3.2) | Tamamlandı |
| `apeiron web … --audit-syslog <target>` | Her denetim olayını bir syslog sunucusuna (`udp://host:port`) ya da `/dev/log` gibi yerel bir sokete de gönderir ([AUDIT.tr.md](AUDIT.tr.md) §5) | Tamamlandı |
| `apeiron key remove <id>` | Bir parolayı ya da kurtarma anahtarını siler; sonuncusu silinemez | Tamamlandı |

Bir `<snapshot>`; ref adı (`main`), tam snapshot kimliği ya da tek bir snapshot'a uyuyorsa kimliğin ilk 8 ya da daha fazla karakteri olarak yazılabilir. `~N` eki ilk ebeveynler üzerinden N adım geri gider: `main~1`, `main`'den önceki snapshot'tır.

## 4. Bir yedeğin sakladıkları

| Öğe | Saklanır | Durum |
| --- | --- | --- |
| Dosyalar, klasörler, sembolik bağlar | Evet | Tamamlandı |
| İzin bitleri ve değişiklik zamanı | Evet | Tamamlandı |
| Linux ve macOS'ta sahip (uid/gid) | Evet | Tamamlandı |
| Genişletilmiş öznitelikler | Yalnızca Linux ve macOS'ta dosya etiketleri, `user.xdg.tags` ([SEARCH.tr.md](SEARCH.tr.md) §1.1); diğerleri henüz değil | Devam ediyor |
| Sabit bağlar | Ayrı dosyalar olarak; aralarındaki bağ korunmaz ([FORMAT.tr.md](FORMAT.tr.md) §6.3) | Tamamlandı |
| Aygıt dosyaları, soketler, borular | Hayır; atlanır ve raporlanır | Tamamlandı |

Okunurken değişen bir dosya okunduğu hâliyle saklanır ve uyarı olarak raporlanır. Boyutu ve zamanı ref'in son snapshot'ının kaydettiğiyle aynı olan ve zamanı o snapshot'tan en az 2 saniye eski olan dosya değişmemiş sayılır ve okunmaz; bu, değişmemiş dosyaların yedeğini hızlandırır ([PERFORMANCE.tr.md](PERFORMANCE.tr.md)). Bir dosyayı değiştirip eski zamanını geri koyan program görülmez; `--reread` her dosyayı okur. Senkron da aynısını yapar. Geri yükleme izinleri ve zamanları yeniden oluşturur; sahipleri yalnızca bunları ayarlama yetkisiyle çalıştırıldığında.

### 4.1 Dışarıda bırakmak

`--exclude <pattern>` ve yedeklenen klasördeki `.apeironignore` dosyasının her satırı, yedeğin okumadığı şeyleri adlandırır. Eşleşen dosya ya da klasör içindekilerle birlikte dışarıda kalır; `--json` çıktısındaki `excluded` alanı onları sayar.

| Kalıp | Eşleştiği |
| --- | --- |
| `*.tmp`, `node_modules`, `build/` | Her derinlikte o ad, büyük küçük harf ayrımı olmadan; `*` herhangi karakterler, `?` tek karakter yerine geçer |
| `docs/old`, `/notes.txt` | Klasörün kökünden o yol; orada `*` `/` üzerinden de geçer |
| `@node`, `@python`, `@rust`, `@java`, `@cache`, `@os`, `@editors` | Hazır bir küme: `node_modules`, `.next` …; `__pycache__`, `.venv`, `*.pyc` …; `target`; `.gradle`; `.cache`; `.DS_Store`, `Thumbs.db` …; `*.swp`, `*~` |
| `@dev` | `@rust`, `@node`, `@python`, `@java`, `@os` ve `@editors` birlikte |
| `@gitignore` | Klasörün `.gitignore` dosyalarının adlandırdıkları, Git'in okuduğu gibi, `!` ile ve en derindeki dosyanın kararıyla; `--gitignore` da aynısını verir |
| `+.bashrc`, `+/.config/nvim` | Kökten yalnızca bu yollar ve içlerindekiler; geri kalan her şey dışarıda kalır |
| `# metin`, boş satır | Dosyada hiçbir şey |

`.apeironignore` sıradan bir dosyadır: diğerleri gibi yedeklenir, geri yüklenir ve eşitlenir. Yeni bir yedeğin dışında bırakılan yol eski yedeklerde durur. Senkron böyle yolları silmek yerine onlara dokunmaz ([SYNC.tr.md](SYNC.tr.md) §5.1).

### 4.2 Arşiv içe aktarmak

`apeiron import`, arşivi diske açmadan olduğu gibi okur ve yeni bir snapshot olarak saklar; depoda zaten olan içerik yeniden saklanmaz. Arşiv herhangi birinden gelebilir, bu yüzden:

| Arşivde | Ne olur |
| --- | --- |
| `..`, sıfır baytı ya da 256'dan fazla düzey içeren yol | Uyarıyla dışarıda bırakılır; çıkış kodu 3 |
| Kökten başlayan yol (`/etc/x`) | Snapshot'ın içinde saklanır (`etc/x`) |
| Sembolik bağlantı | Neyi gösterirse göstersin bağlantı olarak tutulur; izlenmez |
| Sabit bağlantı | Dosyası daha önce geldiyse onun içeriği; yoksa uyarı |
| Aygıt dosyaları, borular ya da zip dosyasında parolalı girdi | Uyarıyla dışarıda bırakılır |
| Aynı yol iki kez | Açarken olduğu gibi sonraki girdi geçerlidir |
| Kesik ya da bozuk veri | Komut başarısız olur, ref taşınmaz; saklananı `gc` siler |

Bir 7z arşivi LZMA, LZMA2 kullanmalı ya da sıkıştırmasız olmalı ve parolasız olmalıdır; diğerleri hatayla durur. RAR 1.3'ten RAR 7'ye kadar her sürümden, katı (solid) olsun olmasın, parolasız ve tek parçalık bir RAR arşivi okunur; içindeki Windows bağı, sabit bağ ya da dosya kopyası uyarıyla dışarıda bırakılır. Başka bir biçimi, deseni dosyanın adına uyan bir içe aktarıcı eklenti okur ([PLUGIN.tr.md](PLUGIN.tr.md) §2.1).

### 4.3 Fidye yazılımı alarmı

Fidye yazılımı dosyaları yerinde şifreler ya da şifreli kopyalarını yazıp asıllarını siler, sonra yedekleri arar. Ref'inin daha önce bir snapshot'ı olan her yedek onunla karşılaştırılır:

| İşaret | Alarm ne zaman |
| --- | --- |
| Çok dosyaya dokunulmuş | Önceki snapshot'ın en az 20 dosyası değişmiş ya da silinmiş ve bunlar dosyalarının en az `--alarm-percent`'i (varsayılan 50) |
| İçerik rastgeleleşmiş | En çok 100 değişmiş dosyadan en az 10'u ve okunanların en az yarısı şimdi rastgele görünüyor (ilk 64 KiB'ında bayt başına 7,8 bitten fazla) ve önceden görünmüyordu (7,0'dan az) |

Snapshot yine de saklanır; çünkü kanıttır ve öncekiler geçmişte kalır. `backup` ardından `warning: possible ransomware: …` yazar, `--json` çıktısındaki `alarm` alanı sayıları tutar ve çıkış kodu 3'tür. `--hold-on-alarm` ref'e ayrıca bir yasal saklama kilidi koyar ([ARCHIVE.tr.md](ARCHIVE.tr.md) §2.1): ref bir `admin` kilidi kaldırana kadar yalnızca ileri gider, silinemez ya da budanamaz ve çöp toplama her sürümü tutar. Arka plan hizmetinin bir işi ise başarısız olur, hiçbir şey push etmez, böylece başka yerlerdeki kopyalar ellerindekini korur ve webhook'ları haber verir ([DAEMON.tr.md](DAEMON.tr.md) §3, §8). `--alarm-percent 0` alarmı kapatır, örneğin planlı bir yeniden düzenleme için.

### 4.4 restic ve Borg yedeklerini içe aktarmak

`apeiron restic import <repository> [--ref <name>]` ve `apeiron borg import <repository> [--ref <name>]`, bu programların yedeklerini Apeiron'a getirir; böylece taşınırken geçmişleri kaybolmaz. Programın kendisi kurulu olmalıdır: restic'in her snapshot'ı ve Borg'un her arşivi için Apeiron, programa deponun `tmp/` klasörüne bir tar arşivi yazdırır (`restic dump --archive tar <id> /`, `borg export-tar`), onu §4.2'deki gibi içe aktarır ve siler. Parola programın okuduğu gibi okunur: `RESTIC_PASSWORD` ya da `RESTIC_PASSWORD_FILE`, `BORG_PASSPHRASE` ya da `BORG_PASSCOMMAND`.

| | restic | Borg |
| --- | --- | --- |
| Ref | Bilgisayar ve snapshot'ın ilk klasörü başına `import/restic/<host>/<folder>`; `--ref`, `import/restic`'in yerini alır | `import/borg` ya da `--ref` |
| Snapshot'ın zamanı | Snapshot'ınki | Arşivinki; onu yapan bilgisayarın yerel zamanı |
| Mesaj, bilgisayar | `restic snapshot <kısa kimlik>`; snapshot'ın bilgisayarı | `borg archive <ad>` |
| Sıra | En eski önce; böylece en yenisi ref'indir | Aynısı |

İçe alınan her snapshot, geldiği kimliği `meta` içinde `import.restic` ya da `import.borg` olarak tutar ve ikinci bir çalıştırma yalnızca yeni olanı içe aktarır. İçerideki yollar, programın snapshot'ının kökünden itibaren sakladığı yollardır.

## 5. Çıkış kodları

| Kod | Anlamı |
| --- | --- |
| 0 | Başarılı |
| 1 | Hata; depoda hiçbir şey değişmedi |
| 2 | Kullanım hatası (yanlış komut ya da seçenek) |
| 3 | Uyarılarla bitti (ör. atlanan dosyalar) ya da `sync` veya `merge` çatışma buldu ya da `sync` dosyaları sonraki tura bıraktı |
| 4 | `verify`, `restore-test` ya da `report --verify` bozulma buldu; `repair --from` veriyi yerine koyamadı; rapor ya da denetim kaydı değişmiş (`report check`, `web audit verify`); `daemon once` ya da `daemon status` içinde başarısız bir iş; `daemon test-webhooks` içinde kabul edilmeyen bir webhook |
| 130 | Ctrl+C ile iptal edildi |

## 6. Örnek oturum

```bash
apeiron init /mnt/backup/apeiron
export APEIRON_REPO=/mnt/backup/apeiron
apeiron backup ~/Documents --message "first backup"
apeiron backup ~/Documents
apeiron log
apeiron diff main~1 main
apeiron restore main /tmp/documents-restored
apeiron verify
```

## 7. Crate'ler ve kütüphaneler

| Crate | Görev | Durum |
| --- | --- | --- |
| `apeiron` | Herkese açık Rust API'si ([API.tr.md](API.tr.md) §8) | Devam ediyor |
| `apeiron-services` | API'nin kullandığı klasör ↔ snapshot, fark ve dışa aktarma mantığı | Devam ediyor |
| `apeiron-cli` | `apeiron` programı ve kısa adı `ape` | Devam ediyor |
| `apeiron-remote` | SFTP ve S3 uzak depoları (ADR-018) | Tamamlandı |

| İhtiyaç | Önerilen kütüphane | Gerekçe |
| --- | --- | --- |
| Komut satırı ayrıştırma | `clap` | En yaygın Rust ayrıştırıcısı; yardım metnini üretir ve seçenekleri denetler |
| JSON çıktı | `serde_json` | `serde` için standart JSON kütüphanesi; `serde` yapılandırmada zaten kullanılıyor |
| Ctrl+C | `ctrlc` | Küçük ve yaygın; Linux, macOS ve Windows'ta aynı kod |
| Gizli parola sorma | `rpassword` | Küçük ve yaygın; Linux, macOS ve Windows'ta terminalden ekrana yansıtmadan okur |
| SFTP | `russh`, `russh-sftp` | Saf Rust SSH ve SFTP, Windows'ta da (ADR-018) |
| S3 | `object_store` | Apache Arrow tarafından bakılır; S3'te koşullu yazma (ADR-018) |
| tar, zip ve 7z dışa aktarma | `tar`, `zip`, `sevenz-rust2` | Saf Rust; arşivler standart `tar`, `unzip` ve `7z` araçlarıyla izinler ve sembolik bağlar korunarak açılır |
| RAR içe aktarma | `rars` | Saf Rust, Apache-2.0; her RAR sürümünü okur, yalnızca okuma kısmı derlenir |
| Yerel ağda cihaz bulma | `mdns-sd` | Saf Rust çoklu yayın DNS'i, MIT ya da Apache-2.0, yaygın kullanılır; bir sistem hizmeti gerektirmez |

## 8. Açık sorular

| Soru | Öneri |
| --- | --- |
| `backup` için varsayılan ref | `main`; birden fazla klasör için `--ref backup/<name>` |
| `restore` boş olmayan bir klasöre yazabilir mi? | Karar verildi: yalnızca `--overwrite` ile; bu seçenek snapshot'ta olmayan hiçbir dosyayı silmez |
| `export` RAR dosyası yazabilir mi? | Hayır. RAR, RARLAB'in kendi biçimidir ve ücretsiz unRAR kodu arşiv oluşturmak için kullanılamaz; Apeiron yalnızca açık biçimler yazar. `import` RAR dosyalarını okur (bölüm 4.2) |
| Aynı depoda eşzamanlı komutlar | Karar verildi: komutlar yan yana çalışabilir; `gc` yalnızca tek başına çalışır, aksi hâlde "kilitli" hatasıyla durur ([FORMAT.tr.md](FORMAT.tr.md) §12) |
