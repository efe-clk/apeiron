> **English:** [SDK.md](SDK.md)

# Apeiron C ABI ve SDK'lar

> **Durum: Devam ediyor.** Aşama 3'ün 4. işi ([ROADMAP.tr.md](ROADMAP.tr.md) §5) tamamlandı: C ABI, Python SDK'sı ve ortak uygunluk test paketi. JSON şemaları, akış olarak dosya içeriği ve C++ SDK'sı tamamlandı; sonraki dalganın SDK'ları daha sonra gelir. Arkasındaki kararlar ADR-015, ADR-016 ve ADR-024'tür ([DECISIONS.tr.md](DECISIONS.tr.md)).

Apeiron, tek bir C arayüzü (C ABI) üzerinden birçok dilden kullanılır. Her SDK bu arayüzün üzerinde ince bir katmandır; hiçbiri Apeiron'un mantığını yeniden yazmaz. Böylece aynı işlem her dilde aynı sonucu verir.

## 1. Katmanlar

```mermaid
flowchart TB
    PY["Python SDK"]
    CPP["C++ SDK"]
    OTHER["Go · C# · Java/Kotlin · Swift · JS/TS · Zig"]
    ABI["C ABI<br/>apeiron-ffi · libapeiron"]
    API["Rust API<br/>apeiron"]
    PY --> ABI
    CPP --> ABI
    OTHER --> ABI
    ABI --> API
```

| Parça | Görev | Durum |
| --- | --- | --- |
| `apeiron-ffi` | `libapeiron`'u (paylaşılan ve statik kütüphane) üretir; C başlık dosyası `crates/apeiron-ffi/include/apeiron.h`'dir | Tamamlandı |
| Python SDK | `sdk/python`; C ABI'yi `ctypes` ile kullanır | Tamamlandı |
| C++ SDK | `sdk/cpp`; C ABI üzerinde tek başlık dosyası, C++17 için | Tamamlandı |
| Uygunluk test paketi | `sdk/conformance`; Rust'tan C ABI üzerinden, Python ve C++ üzerinden çalıştırılır (bölüm 6) | Tamamlandı |
| JSON şemaları | `sdk/schema/apeiron.schema.json`: her istek, sonuç, ilerleme ve hata değerinin makinece okunabilir tanımı (bölüm 3) | Tamamlandı |
| Diğer SDK'lar | Her dilde o dile uygun sarmalayıcılar; bir kısmı şemalardan üretilir | Planlandı |

## 2. C ABI tasarımı

ABI bilerek küçük tutulur: hiç değişmeyen birkaç işlev vardır; işlemler ve değerleri JSON olarak tanımlanır ([ADR-015](DECISIONS.tr.md#adr-015-c-abi-sınırında-json-değerler)).

| Kural | Açıklama |
| --- | --- |
| Adlar | Her sembol `apeiron_` ile başlar; türler opak yapılardır (`apeiron_repo`, `apeiron_job`) |
| Durum kodları | Her işlev bir `int32_t` döndürür: başarıda `0`, aksi hâlde [API.tr.md](API.tr.md) §8.6'daki hata kodu. `-1` (`APEIRON_PENDING`) "henüz bitmedi" demektir |
| Hata ayrıntıları | Bir hatadan sonra `apeiron_last_error()`, çağıran iş parçacığının hatasını JSON olarak döndürür: kod, tür, mesaj, yol. Metin kütüphaneye aittir ve o iş parçacığındaki bir sonraki başarısız çağrıya kadar geçerlidir |
| JSON değerler | İstekler ve sonuçlar, [API.tr.md](API.tr.md) §8.7 biçiminde UTF-8 JSON metinleridir; NULL bir istek `{}` demektir |
| Giriş metinleri | `const char*`, NUL ile biten UTF-8; yalnızca çağrı süresince ödünç alınır; NULL ya da geçersiz UTF-8 `invalid_input` hatasıdır |
| Çıkış metinleri | Bir `char**` çıkış parametresine yazılır; sahibi çağırandır ve `apeiron_string_free` ile serbest bırakılır. Çağrı başarısız olunca çıkış parametresi NULL'dır |
| Tutamaçlar | `_init`, `_open`, `_unlock` ve `_start` işlevleriyle oluşturulur ve eşleşen `_free` işleviyle bırakılır; bırakılmış bir tutamaç kullanılamaz, NULL bırakılabilir |
| İş parçacıkları | Depo tutamaçları aynı anda birden fazla iş parçacığından kullanılabilir; bir iş, okuyucu ya da yazıcı tutamacı aynı anda tek bir iş parçacığından |
| Panik yok | Apeiron içindeki bir panik asla sınırı geçmez; 11 (`Internal`) hata koduna dönüşür |
| Sürüm denetimi | `apeiron_abi_version()` ABI sürümünü döndürür, şimdi 0.2; bir SDK ana sürümü farklı ya da ara sürümü daha eski bir kütüphaneyi reddeder |

### 2.1 İşlevler

| İşlev | Ne yapar |
| --- | --- |
| `apeiron_abi_version()` | `major << 16 \| minor` biçiminde ABI sürümü |
| `apeiron_repo_init(path, &repo)` | Bir depo oluşturur ve açar |
| `apeiron_repo_init_encrypted(path, password, &repo, &recovery_key)` | Şifreli bir depo oluşturur, açar ve kurtarma anahtarını döndürür |
| `apeiron_repo_open(path, &repo)` | Bir depoyu açar |
| `apeiron_repo_unlock(path, secret, &repo)` | Bir depoyu bir parola ya da kurtarma anahtarıyla açar |
| `apeiron_repo_free(repo)` | Bir depo tutamacını kapatır |
| `apeiron_call(repo, operation, request_json, &result_json)` | Kısa bir işlemi çalıştırır: `info`, `resolve`, `log`, `list`, `list_page`, `diff`, `diff_text`, `duplicates`, `refs`, `reflog`, `operations`, `reviews`, `review`, `open_review`, `note_review`, `merge_review`, `create_ref`, `delete_ref`, `merge`, `cherry_pick`, `rebase`, `prune`, `repair`, `keys`, `add_password`, `add_recovery_key`, `remove_key`, `remotes`, `add_remote`, `remove_remote`, `retention`, `add_retention`, `holds`, `add_hold`, `lift_hold`, `review_rules`, `require_review`; bir `repo` ile ya da onsuz: `conflicts`, `resolve_conflict`, `plugins`, `plugin_add`, `plugin_remove`, `plugin_settings`, `store_plugins`, `install_plugin`, `saved_searches`, `save_search`, `forget_search` |
| `apeiron_start(repo, operation, request_json, &job)` | Uzun bir işlemi başlatır: `backup`, `restore`, `export`, `import_archive`, `verify`, `gc`, `gc_remote`, `push`, `pull`, `push_all`, `pull_all`, `report`, `repair_from`, `restore_test`, `search`, `sync`, `switch`, `git_import`, `git_export` ve NULL bir `repo` ile `clone` |
| `apeiron_job_progress(job, &progress_json)` | Anlık ilerlemeyi okur |
| `apeiron_job_cancel(job)` | İşin durmasını ister |
| `apeiron_job_wait(job, timeout_ms, &result_json)` | Sonucu bekler; süre önce dolarsa `APEIRON_PENDING` döndürür (negatif bir süre sınırsız bekler). Sonuç ya da işin hatası bir kez verilir |
| `apeiron_job_free(job)` | Bir işi bırakır; çalışan bir iş önce iptal edilir |
| `apeiron_reader_open(repo, request_json, &reader)` | Bir snapshot'taki dosyayı okumak için açar (bölüm 2.3) |
| `apeiron_reader_read(reader, buffer, capacity, &read)` | Sonraki baytları okur; dosyanın sonunda `read` 0'dır |
| `apeiron_reader_free(reader)` | Okuyucuyu bırakır |
| `apeiron_writer_open(repo, request_json, &writer)` | Bir yedeğe dosya eklemeye başlar (bölüm 2.3) |
| `apeiron_writer_write(writer, data, length)` | Dosyaya bayt ekler |
| `apeiron_writer_finish(writer, &result_json)` | Dosyayı bitirir ve yeni bir snapshot olarak saklar |
| `apeiron_writer_free(writer)` | Yazıcıyı bırakır; bitirilmemişse hiçbir şey saklanmaz |
| `apeiron_last_error()` | Bu iş parçacığındaki son başarısız çağrının hatası, JSON olarak |
| `apeiron_string_free(s)` | Kütüphanenin döndürdüğü bir metni serbest bırakır |

Bir işlemin isteği, [API.tr.md](API.tr.md) §8.3'teki isteğin JSON hâlidir. Düz değer alan işlemler şu alanları kullanır: `resolve` `{"spec"}`, `reflog` ve `remove_remote` `{"name"}`, `operations` `{"limit"}` (verilmezse hepsi), `review` `{"id"}`, `add_password` `{"password"}`, `remove_key` `{"id"}`, `add_remote` `{"name", "url"}`, `plugins` `{"dir"}`, `plugin_add` `{"file", "allow", "dir"}`, `plugin_settings` `{"name", "text", "dir"}`, `plugin_remove` `{"name", "dir"}`, `store_plugins` `{"store"}`, `install_plugin` `{"name", "store", "allow", "dir"}`, `add_retention` `{"refs", "days"}`, `add_hold` `{"refs", "reason"}`, `lift_hold` `{"id", "reason"}`, `require_review` `{"refs", "approvals", "author"}`, `conflicts` `{"folder"}`, `resolve_conflict` `{"folder", "copy", "keep"}`, `saved_searches` `{"file"}`, `search` alanlarıyla birlikte `save_search` `{"name", "file"}`, `forget_search` `{"name", "file"}`; kullanıcının eklenti klasörü ve arama dosyası için `dir` ve `file` verilmeyebilir; diğerleri `{}` alır. Bilinmeyen bir işlem `unsupported` hatasıdır.

Başlık dosyası Rust kodundan `cbindgen` ile üretilir; depodaki başlık farklıysa bir test başarısız olur, böylece kütüphaneden asla ayrışamaz.

### 2.2 C ile örnek

`sdk/c/example.c` bir klasörü yedekler ve snapshot'ı listeler; CI onu Linux ve macOS'ta derler ve çalıştırır. Özü:

```c
apeiron_repo *repo = NULL;
if (apeiron_repo_open("/mnt/backup/apeiron", &repo) != 0) {
    fprintf(stderr, "%s\n", apeiron_last_error());
    return 1;
}
apeiron_job *job = NULL;
apeiron_start(repo, "backup",
              "{\"source\": \"/home/ada/Documents\", \"ref\": \"main\"}", &job);
char *result = NULL;
while (apeiron_job_wait(job, 200, &result) == APEIRON_PENDING) {
    char *progress = NULL;
    apeiron_job_progress(job, &progress);
    puts(progress);
    apeiron_string_free(progress);
}
puts(result);
apeiron_string_free(result);
apeiron_job_free(job);
apeiron_repo_free(repo);
```

### 2.3 Akış olarak dosya içeriği

Çoğu işlem yollar üzerinde çalışır. Bu işlevler bir dosyanın baytlarını ABI'den parça parça geçirir; bellek kullanımı dosyanın boyutuna bağlı değildir ([ADR-045](DECISIONS.tr.md#adr-045-c-abi-iş-parçacığı-olmadan-okur-bir-iş-parçacığıyla-yazar)). Değerler şemanın `streams` bölümündedir.

| Okuyucu | Yazıcı |
| --- | --- |
| İstek `{"snapshot", "path"}` | İstek `{"ref", "folder", "name", "message", "host"}`; alınmış bir ad [SHARE.tr.md](SHARE.tr.md) §7'deki gibi ` (2)` alır |
| Olmayan dosya, klasör ya da bağlantı açılırken başarısız olur | Hatalı ad ya da ref açılırken başarısız olur |
| Her parça, herhangi bir baytı verilmeden önce denetlenir | `finish` sonucu snapshot, yol ve boyuttur |
| Bir hatadan sonra her okuma da başarısız olur; böylece delikli bir dosya hiçbir zaman sağlam görünmez | Bir hatadan sonra her çağrı da başarısız olur; yalnızca `finish` bir şey saklar, yazıcıyı onsuz bırakmak hiçbir şey saklamaz |
| Beklerken kilit tutmaz, depo serbest kalır | Depoya başka yazmalar, yazıcı bitene ya da bırakılana kadar bekler: yazıcıyı tutan iş parçacığı arada yazma başlatmamalıdır, yoksa kendini bekler |
| Bu sırada snapshot'ı silen bir `gc`, sonraki okumayı başarısız yapar, asla yanlış bayt verdirmez | `finish` öncesi bir çökmede hiçbir şey kaybolmaz: ref kımıldamamıştır |

Python'da `repo.open_file(snapshot, path)` bir dosya nesnesidir; `repo.add_file(ref, name)` ise bittiğinde dosyayı saklayan, bir istisnayla çıkıldığında hiçbir şey saklamayan bir `with` bloğudur.

## 3. Şemalar

`sdk/schema/apeiron.schema.json`, ABI'yi geçen her değeri Rust türlerinden üretilen ve depoya eklenen JSON Schema olarak tanımlar; böylece SDK'lar tipli sınıflarını elle yazmak yerine üretebilir: `operations` içinde her işlem için `long` olup olmadığı, `request` ve `result`, ardından `progress` ve `error`, türler de `$defs` içinde. Dosya türlerden farklıysa bir test başarısız olur (`APEIRON_BLESS=1 cargo test -p apeiron-ffi-rs` onu yeniden yazar) ve uygunluk paketi karşılaştığı her isteği, sonucu ve hatayı ona karşı denetler. Eklemeli olmayan bir şema değişikliği, 1.0'dan önce API'nin ara sürümünü, sonra ana sürümünü yükseltir ([API.tr.md](API.tr.md) §6).

## 4. SDK kuralları

| Kural | Açıklama |
| --- | --- |
| Kendi mantığı yok | Bir SDK yalnızca değerleri dönüştürür ve C ABI'yi çağırır |
| Dile uygun | Her SDK kendi dilinin alışkanlıklarına uyar: Python ve C++'ta hata türü başına istisna, Python'da context manager, C++'ta RAII |
| Tipli | İstekler ve sonuçlar şemalardan üretilen tipli sınıflar olur; üretilene kadar Python, alan adıyla ya da anahtarla okunan kayıtlar döndürür, C++ ise JSON metni verir ([ADR-046](DECISIONS.tr.md#adr-046-c-sdksı-tek-başlık-dosyasıdır-ve-jsonı-metin-olarak-geçirir)) |
| İşler | Her SDK `progress()`, `cancel()` ve zaman aşımlı `wait()` sunar; ayrıca sorgulamanın üzerine, ilerlemeyi dilin kendi yöntemiyle (yineleyici, geri çağrı, olay) bildiren bir kolaylık ekler |
| Paketleme | Program ve kütüphane Cargo ile derlenir ve kurulur; proje sahibi bunu Python wheel'lerine tercih etti (2026-11-06). Python SDK'sı kütüphaneyi `APEIRON_LIB` ile bulur |
| Aynı testler | Her SDK ortak uygunluk test paketinden geçer (bölüm 6) |

## 5. SDK dalgaları

| Dalga | Diller | Durum |
| --- | --- | --- |
| İlk | Rust (`apeiron` crate'inin kendisi), C (ABI), Python | Tamamlandı |
| İlk | C++ | Tamamlandı |
| Sonraki | Go, C#, Java/Kotlin, Swift, JavaScript/TypeScript, Zig | Planlandı |

### 5.1 Python ile örnek

```python
import apeiron

with apeiron.Repository.open("/mnt/backup/apeiron") as repo:
    job = repo.backup("/home/ada/Documents", ref="main")
    for progress in job.watch(interval=0.2):
        print(progress.items_done, progress.bytes_done)
    report = job.result()
    print(report.snapshot)
```

Her işlemin aynı adlı bir yöntemi vardır (`repo.search("*.pdf", history=True)` bir iş döndürür); `repo.call(name, **request)` ve `repo.start(name, **request)` her işleme adıyla ulaşır. Hatalar, türlerine göre adlandırılmış istisnalardır; örneğin `apeiron.NotFoundError` ve `apeiron.PasswordError`, hepsi `apeiron.ApeironError`'ın alt sınıfıdır. `sdk/python/README.md`, SDK'nın kütüphaneyi nasıl bulacağını gösterir.

### 5.2 C++ ile örnek

```cpp
#include <apeiron.hpp>
#include <iostream>

int main() try {
    auto repo = apeiron::Repository::open("/mnt/backup/apeiron");
    auto job = repo.start("backup", R"({"source": "/home/ada/Documents", "ref": "main"})");
    std::cout << job.watch([](const std::string& progress) { std::cout << progress << "\n"; }) << "\n";

    auto writer = repo.add_file(R"({"ref": "main", "name": "note.txt"})");
    writer.write("hello");
    std::cout << writer.finish() << "\n";
} catch (const apeiron::NotFoundError& e) {
    std::cerr << "missing: " << e.what() << "\n";
}
```

Her işleme `repo.call` ve `repo.start` ile adıyla ulaşılır; `apeiron::json_string` bir metni istek için tırnaklar. Bir işin sonucunu ikinci kez istemek, C ABI'de olduğu gibi `InternalError` verir.

## 6. Uygunluk test paketi

| Parça | Açıklama | Durum |
| --- | --- | --- |
| Senaryolar | `sdk/conformance` içinde, adımları (dosya yaz, depo aç, işlem çağır ya da başlat, dosya oku) beklenen sonuç ya da hata türüyle listeleyen JSON dosyaları; beklenen değer, sonuç onu içerdiğinde uyar | Tamamlandı |
| Çalıştırıcılar | Rust çalıştırıcısı C işlevlerini doğrudan çağırır; Python ve C++ çalıştırıcıları kendi SDK'ları üzerinden gider | Tamamlandı |
| CI | Üç çalıştırıcı da her senaryoyu Linux, macOS ve Windows'ta çalıştırır; diller arasındaki bir fark derlemeyi başarısız yapar | Tamamlandı |

## 7. İlk sürümün sınırları

| Sınır | Plan |
| --- | --- |
| Akış bir dosya ekler ya da okur; bir dosyayı yerinde değiştiremez ya da içinde atlayamaz | Planlanmıyor: nesneler değişmez ve atlamayı isteyen bir şey yok |
| Python'da tipli sınıflar ve wheel yok | Planlanmıyor; Python, deponun bir kopyasından kullanılan ince bir katman olarak kalır |
| Uzak kullanım yok | Aynı JSON değerler arka plan hizmetine gönderilecek |
