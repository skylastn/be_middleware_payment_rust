# Progres Migrasi (per fase)

Dokumen ini mencatat status eksekusi `PLAN.md`. Setiap fase ditandai **Selesai**
hanya bila kriteria selesainya di `PLAN.md` terpenuhi.

| Fase | Nama | Status | Catatan |
|:---:|:---|:---:|:---|
| 0 | Bootstrap | ✅ Selesai | Skeleton `laravel-rust` 0.3, config dari `.env` PHP, MySQL + Redis, `/up`, smoke test |
| 1 | Domain & Infrastruktur Inti | ✅ Selesai | 13 enum (alias PHP), 15 model diuji terhadap skema MySQL asli, `ApiResponse`, `LogHelper`, `PaginationHelper`, `FormatHelper`, `RedisService` |
| 2 | Auth Admin, RBAC & Discovery | ✅ Selesai | OTP login, token kompatibel Sanctum, guard, middleware admin/access, RBAC parity test, dan 5 discovery endpoint dengan cache Redis |
| 3 | Webhook & Callback | ✅ Selesai | 7 gateway + payout Stripe + 2 handshake SNAP; 24 test PHP acuan (`WebhookSignatureEnforcementTest`, `PaprikaCallbackTest`) lulus sebagai bukti ekspektasi |
| 4 | Merchant Order API | 🚧 Berjalan (adapter 7 gateway selesai) | Listing/summary/detail/create/set-success HTTP dengan project token; adapter Xendit, Midtrans, Duitku; payout Stripe + callback payout; normalisasi status per gateway. Sisa: adapter SPNPay/Stripe/Paprika/AGI, check status, client flow |
| 5 | Client Flow & Frontend | 🚧 Berjalan | API client flow + shell backoffice React (Vite) selesai & teruji |
| 6 | Queue, Worker & Scheduler | 🚧 Berjalan | Job callback/kotifikasi/OTP/payout dengan retry policy PHP, command `tokens:prune` + schedule harian, `QueueMonitorService` (Redis & database). RabbitMQ menyusul |
| 7 | Admin CRUD & Cutover | 🚧 Berjalan | CRUD kategori/metode/gateway/repository/setting dengan RBAC dan aturan kredensial admin-only. Project management + log table dinamis, users & access roles (sinkron permission). Semua API admin selesai. Artefak cutover (nginx, supervisor, panduan) tersedia di rust/deploy |

## Hasil Verifikasi Terakhir

```text
cargo test                          # 325 test lulus, 0 gagal
cargo clippy --all-targets -- -D warnings   # bersih
```

Test suite:

- `tests/smoke.rs` (4) - aplikasi boot, `/up`, `/api/version`, config section.
- `tests/enums.rs` (13) - parity semua enum PHP + alias.
- `tests/support.rs` (12) - envelope response, redaksi log, pagination, format.
- `tests/models.rs` (4) - CRUD model terhadap skema MySQL produksi.
- `tests/admin_auth.rs` (4) - OTP login, token Sanctum-compatible, `/me`, logout.
- `tests/access_service.rs` (7) - parity `AccessServiceTest.php`: admin bypass, tanpa role, scope selected/all/none, target kosong.
- `tests/payment_discovery.rs` (8) - kategori/metode publik, filter gateway & kategori, detail, metode nonaktif tersembunyi, 404.

## Keputusan Teknis yang Sudah Diambil

1. **Database & Redis dibekukan.** Rust memakai `.env` yang sama dengan PHP.
   Database test terpisah: `db_middleware_payment_rust_test` (salinan skema).
2. **Skema skema MySQL yang sama**. Model Rust memetakan kolom asli
   (`amount` sebagai `Decimal`, `payment_repositories.value` sebagai JSON).
3. **Envelope response dipertahankan**, termasuk quirk HTTP 400 untuk semua error.
4. **Token Sanctum-compatible**: `{id}|{plain}`, kolom `token` = `sha256(plain)`.
5. **OTP Redis-compatible**: `admin_otp:{purpose}:{email}` = `{code_hash, attempts}`.
6. **Port Rust = 2001**, karena port 2000 dipakai container PHP yang sedang jalan.
7. **Guard terdaftar lewat `with_services`** dan `Authenticate::via::<SanctumGuard>()`.

## Bug Nyata yang Ditemukan Saat Porting

1. `payment_methods.bankCode` - `#[serde(rename)]` hanya mengubah nama JSON; kolom
   database butuh `#[column("bankCode")]`. Tanpa itu semua query metode gagal.
2. `Route {id}` harus diekstrak lewat `Params<T>`, bukan argumen `String` biasa.
3. Kolom `DECIMAL` tidak bisa dibaca sebagai `f64`; model memakai `laravel::numeric::Decimal`.
4. Config default database Laravel Rust adalah `postgres`; harus di-set ke `mysql`.
5. Sesi MySQL harus `SET time_zone = '+00:00'` seperti `DB_TIMEZONE` PHP; tanpa itu
   perbandingan `TIMESTAMP` bergeser 7 jam.
6. MySQL membulatkan `TIMESTAMP` ke detik terdekat (bisa ke atas), jadi window waktu
   di callback perlu 1 detik slack agar order yang baru dibuat tidak terlewat.
7. Test Rust di MySQL tidak memakai transaksi (tidak ada migration), jadi data antar-run
   menumpuk: test yang bergantung pada kredensial harus memakai secret unik per test.
8. `HttpFake` hanya aktif selama handle-nya dipegang (`let _http = client::fake()...`).
9. Reference order unik di DB test namun bertahan antar-run: pakai reference acak per test.
10. `update!` hanya menulis kolom yang berbeda dari nilai saat model dimuat. Jangan set field
    manual sebelum memanggil `update!`, karena perubahannya tidak akan ditulis.
11. `Model::update()` mengembalikan `()`, bukan model: reload dengan `find()` bila perlu.
12. `db::raw!("... IN ({...values})")` memakai spread untuk daftar binding.
13. `Decimal` mencetak dengan skala kolom DB (`5000.00`), bukan seperti PHP (`5000`):
    bandingkan lewat `to_f64()` atau normalisasi saat serialisasi.
14. `rand::ThreadRng` bukan `Send`: jangan sampai hidup melintasi `.await`, atau handler
    gagal dikompilasi sebagai non-Send future. Scope generator di blok sendiri.
15. `TestRequest::token()` mengirim `Authorization: Bearer`; middleware project membaca
    header `Token`, jadi test harus memakai `.header("Token", ...)`.
16. Handler dengan `Request` harus menaruh `Request` sebagai argumen terakhir; gunakan
    `#[laravel::routing::debug_handler]` sementara untuk melihat alasan penolakan.
17. `payment_gateways.key` TIDAK unik di skema, dan baris menumpuk antar-run: pencarian
    repository harus mempertimbangkan semua gateway dengan key itu (terbaru menang),
    dan test harus menunjuk repository lewat `paymentRepositoryId` bila mungkin.
18. Kolom `id` UUID tidak punya default di DB: model memakai `#[model(hooks)]` +
    `Hooks::creating` untuk mengisi UUID saat create.
19. Update parsial: kolom non-null tidak menerima `Option`. Rangkaian update harus
    dibangun kondisional per field yang dikirim.
20. DDL dinamis memakai `db::connection("mysql")?.query(AssertSqlSafe(...)).statement()`;
    nama tabel hanya boleh dibangun dari id numerik.`

## Fase 3 (Selesai) - Catatan

- [x] Callback SPNPay, Duitku, Paprika, Stripe, Midtrans, Xendit, Bank AGI, payout Stripe, dan access token SNAP (Paprika + AGI).
- [x] Signature semua gateway dengan vektor uji PHP.
- [x] Rate limit webhook 600/menit (bucket terpisah).
- [ ] Golden replay PHP vs Rust untuk payload callback asli (ditunda; parity dikunci lewat test per gateway).

## Fase 6 (Berjalan)

- [x] Job `SendMerchantCallback`, `SendPayoutCallback`, `SendNotificationJob`, `SendAdminOtpMail`.
- [x] Command `tokens:prune` + jadwal harian (pengganti `sanctum:prune-expired`).
- [ ] Worker `queue:work` dijalankan di deployment (systemd/supervisor).
- [x] `QueueMonitorService`: overview, active jobs, failed jobs, retry/forget/flush.
- [x] Endpoint HTTP admin queue monitor (8 route, admin-only) + `TestQueueJob`.
- [ ] RabbitMQ dan worker `queue:work` di deployment.
- [ ] Client payment flow (Fase 5) dan admin CRUD (Fase 7) menyusul.

## Langkah Berikutnya (Fase 4)

- [x] Listing, summary, detail, dan create order lewat HTTP dengan project token.
- [x] Adapter Xendit, Midtrans, dan Duitku.
- [x] Payout Stripe (`POST /api/payout/create`) + validasi SSRF callback URL.
- [x] `POST /api/order/set-success`.
- [x] Normalisasi status per gateway (`OrderStatusResource`).
- [x] Adapter SPNPay (checkout lokal + token Redis) dan Stripe (hosted checkout, surcharge, direct flow).
- [x] Adapter Paprika (QRIS + VA, SNAP token/signature, `X-EXTERNAL-ID` harian).
- [x] Adapter Bank AGI (QRIS generate, token B2B cached di Redis, validasi base URL & channel id).
- [x] `GET /api/order/checkOrderStatus` (inquiry Xendit/Midtrans/Duitku + normalisasi).
- [x] `POST /api/order/stripe/confirm` (PaymentIntent, mapping status).
- [x] Client payment flow API (`/api/client/*`): token Redis, detail, check status, create payment, discovery.
- [x] Shell backoffice (HTML + Vite manifest) dan aset statis `/build/*`.
- [x] Frontend React SPA dipakai ulang dari build Vite yang sudah ada.
- [x] Admin order: `GET /admin/orders/{id}`, `POST /admin/orders/{id}/resend-callback`, `POST /admin/orders/{id}/set-success`.
- [x] Dashboard admin + gateway history.

## Sisa (butuh keputusan/akses tambahan)

- [ ] Eksekusi cutover produksi (nginx upstream, stop container PHP) - lihat `deploy/CUTOVER.md`.
- [x] Show `payment-gateways/{id}`, `payment-methods/{id}`, `payment-categories/{id}`.
- [x] `payment-repositories/{id}/test-order` dan `projects/sync-missing-log` (sinkronisasi dioptimalkan: 1 query + create per tabel hilang).
- [x] Endpoint `other` (Duitku encrypt/sync) dan `test/queue`.
- [x] Endpoint UAT: repositories, generate-qr, query-status, notify, orders, probe bank-agi.
- [ ] RabbitMQ dan worker `queue:work` yang berjalan di server.
- [x] Payload job PHP <-> worker Rust sudah saling dipertukarkan (lihat sesi "Antrean
      Redis PHP <-> Rust" di bawah). Catatan lama: worker Rust sebelumnya mengambil job dari
      layout PHP tetapi gagal decode `data.command`, lalu membuangnya.
- [x] Keputusan: `PostmanSyncService` DIPENSIUNKAN. Bukan route API, melainkan dua command console
      (`postman:export`, `postman:sync`) yang membangun koleksi dokumentasi dari kode PHP dan
      mengunggahnya bila `POSTMAN_API_KEY` diisi. Koleksi statis tetap ada di `laravel/postman/`,
      dan generator 757 baris itu tidak memengaruhi runtime pembayaran. Bila dokumentasi dibutuhkan
      lagi, koleksinya bisa diimpor dari folder tersebut.
- [ ] TEMUAN SKEMA: tabel `orders` tidak punya PRIMARY KEY pada `id` (migrasi PHP hanya
      `$table->string('id', 15)`; terverifikasi di DB aplikasi dan DB test). Karena itu
      beberapa baris bisa berbagi satu id, dan `Order::find(id)` bisa mengembalikan baris
      mana pun di antaranya. Counter Redis (`order:counter:{tanggal}`) memisahkan id selama
      counter dan DB tetap sinkron; bila tidak (misalnya DB dipulihkan dari backup atau
      counter di-flush), order baru menimpa/menyisip di samping baris lama.
      Mitigasi test: reset counter + cari order lewat `reference` (unik).
      Perbaikan sebenarnya butuh perubahan skema produksi (keputusan operator).
- [x] FLAKY GATEWAY TESTS (selesai). Akar: `orders.id` tanpa primary key + counter Redis yang
      tertinggal dari tabel, sehingga `create!` bisa mengembalikan objek baris lain yang berbagi id.
      Perbaikan: `OrderIdGenerator` mengejar counter ke id numerik tertinggi lalu memverifikasi id
      bebas; test memakai lock bersama (`tests/common/mod.rs`), kredensial unik, dan lookup lewat
      `reference`. Verifikasi: 3 run penuh berturut-turut tanpa kegagalan.
      Catatan: skema `orders.id` (tanpa PK) masih seperti aslinya di PHP; itu keputusan produksi.
- [x] Restrukturisasi folder mengikuti arsitektur PHP: `models/entity/` (entity),
      `services/{payment/gateway,system,socket,mail}`, dan
      `http/controllers/admin/{payment_category,payment_method}_controller.rs` + `helpers.rs`.
- [x] Controller admin dipecah per resource: `payment_category`, `payment_method`, `payment_gateway`,
      `payment_repository`, `setting`, `gateway_history`, `payment` (+ `helpers`).
- [x] Controller project, project-log, user, access-role, queue, dan dashboard dipecah per resource.
- [x] Tipe request dipindahkan ke `models/request/{payment,access,auth,user}.rs`.
- [x] Tipe response dipindahkan ke `models/response/{payment,project,user}.rs`.
- [x] Lapisan repository dimulai: `repositories/system/{setting,project}_repository.rs` (controller memakai repository, bukan query langsung).
- [x] Repository access role (`paginated`, `active`, `users_count`, sinkronisasi permission + target) dan user (`paginated`, `email_taken`, token).
- [x] Repository order (`latest_by_reference`, `latest_by_id`, `find_one_by_value`, window, reference+type).
- [x] Repository dashboard (`orders` dalam rentang, hitungan entity, project/repository terbaru).
- [x] Repository payment (`PaymentGatewayRepository`, `PaymentRepositoryRepository`, `PaymentCategoryRepository`, `PaymentMethodRepository`); listing kategori & gateway memakainya.
- [x] Lapisan repository selesai untuk entity utama; controller lain masih boleh memanggil model langsung.
- [~] Order nyata di sandbox setiap gateway: rangka `tests/live_gateway.rs` (opt-in lewat
      `LIVE_SANDBOX=1` + kunci sandbox) sudah tersedia dan lulus sebagai no-op tanpa kredensial.
      Belum dijalankan sungguhan karena kunci sandbox tidak tersedia di sesi ini.
- [x] Fail-closed per gateway dikunci test: Stripe (secret salah, body diubah, timestamp basi,
      header hilang/rusak), Bank AGI (signature salah, token hilang), Midtrans, Xendit, Duitku,
      SPNPay, Paprika.
- [x] `dispatch(...)->after_commit()`: job dalam transaksi yang di-rollback tidak terkirim,
      yang di-commit terkirim (tests/jobs.rs).
- [x] OTP lintas proses: hash bcrypt yang ditulis PHP bisa diverifikasi Rust dan sebaliknya
      (tests/otp_interop.rs, memakai PHP CLI sungguhan).
- [x] Token Sanctum lintas proses: token buatan Rust dikenali lewat hash PHP, dan token
      `{id}|{plain}` buatan PHP diterima `TokenService::find_valid` (tests/token_interop.rs).
- [x] Matriks izin `access:{resource}` (admin bypass, scope/write) teruji di `tests/access_service.rs`.
- [x] Urutan & nama key payload discovery sama dengan `PaymentMethodResource` PHP.
- [x] Queue monitor: `INFO` Redis di-parse dari teksnya. Sebelumnya di-decode sebagai map dan
      selalu gagal, sehingga detail (versi, memory, uptime) kosong; kini terisi.
- [x] Worker `queue:work` dijalankan lokal terhadap antrean Redis dan database: prosesnya hidup
      dan mengambil antrean (`Processing jobs from database:default`).
- [ ] TEMUAN ANTREAN DATABASE: driver queue `database` Rust mengikat `available_at`/`created_at`
      sebagai DATETIME, sedangkan tabel `jobs` Laravel memakai `int unsigned` (epoch detik).
      Dispatch ke koneksi database karena itu GAGAL ("Out of range value for column
      available_at"). Antrean Redis adalah jalur yang kompatibel dengan PHP; cutover sebaiknya
      tetap memakai Redis.
- [x] Job tak terbaca kini dicatat ke `failed_jobs` berformat PHP (lihat sesi "Antrean
      Redis PHP <-> Rust" di bawah).
- [x] Callback Xendit kini meng-dispatch `SendNotificationJob` setelah callback merchant, seperti PHP.
- [x] Callback Duitku men-dispatch job `SendMerchantCallback` (retry 5x), bukan kirim langsung.
- [x] Callback Paprika, Stripe confirm, order `set-success`, admin resend, dan payout kini
      men-dispatch job (retry), sama seperti PHP. Sisa pengiriman langsung hanya pada gateway
      yang memang mengirim langsung di PHP (Midtrans, SPNPay, Xendit) atau callback gateway
      masuk yang jawabannya harus segera dikembalikan.
- [x] Aplikasi hasil restrukturisasi dijalankan ulang dan diverifikasi lewat HTTP:
      `/api/version` 200, `/dashboard` 200 (shell), `/api/payment/getPaymentCategory` 200,
      `/up` 200, dan `/` 302 ke `/dashboard`.
- [~] Golden replay (payload callback asli -> PHP vs Rust): TIDAK BISA dijalankan di lingkungan ini.
      Database aplikasi PHP hanya berisi 9 order dan tidak satu pun menyimpan payload callback
      (`callback` kosong), jadi tidak ada payload asli untuk di-replay. Butuh dump produksi.
      Parity status order tetap terkunci 41 test callback per gateway terhadap DB/Redis nyata.
- [x] Image Docker di-build ulang setelah restrukturisasi dan diverifikasi berjalan:
      `/api/version` 200, `/dashboard` 200, serta web, 2 worker, dan scheduler RUNNING.
- [x] Transaksi DB pada callback Duitku: update order dan baris history commit bersama, seperti
      `DB::beginTransaction` di PHP.
- [x] Jalur tulis lain yang di PHP memakai transaksi dibungkus sesi "Antrean Redis PHP <-> Rust"
      (SPNPay/Paprika callback, admin set-success, Stripe confirm, payout create, duitku sync,
      UAT generate-qr/notify-qris; order create sudah sebelumnya).
- [x] Transaksi DB pada callback Stripe: perubahan status dan baris history commit bersama.
- [x] Transaksi DB pada callback Midtrans dan Xendit: perubahan status dan baris history commit bersama.
- [x] Transaksi DB pada `POST /api/order/set-success`: perubahan status dan history commit bersama.
- [x] Transaksi DB pada pembuatan user admin (`POST /api/admin/users/create`).
- [x] Transaksi DB pada pembuatan order: seluruh adapter dijalankan di dalam satu transaksi
      (`gateway::create_order`), sehingga kegagalan adapter me-rollback baris order. Pesan dan
      kode HTTP dari adapter tetap utuh.
- [x] Transaksi DB pada hapus user admin: pencabutan token dan penghapusan akun atomik.
- [x] Transaksi DB pada update user admin.
- [x] Transaksi DB pada create/update AccessRole: role dan permission commit bersama.

## Sesi Lanjutan - Parity Rute, Middleware, dan Redis Prefix

- [x] **TEMUAN BESAR - Redis key prefix PHP.** Facade Redis Laravel menambahkan
      `config('database.redis.options.prefix')` = `env('REDIS_PREFIX', Str::slug(env('APP_NAME', 'laravel'), '_').'_database_')`
      ke SEMUA key yang disentuhnya. Di aplikasi ini APP_NAME=Laravel, jadi key asli PHP
      berawalan `laravel_database_` (terbukti langsung: `laravel_database_admin_otp:...`,
      `laravel_database_payment_token:...`, `laravel_database_payment:categories:version`,
      `laravel_database_queues:default`). Sebelum perbaikan ini Rust memakai key TANPA prefix
      sehingga OTP, payment token, snap token, order counter, lock, versi cache discovery,
      cache project token, dan key antrean PHP vs Rust saling tidak terlihat saat keduanya
      berjalan berdampingan.
      Perbaikan: `config::redis::redis_key_prefix()` (membaca `REDIS_PREFIX` lewat config
      `Services`, fallback `Str::slug(APP_NAME,'_') + "_database_"`), `RedisService::key()`
      yang dipakai `get_json/set_json/delete/ttl/lock/unlock`, prefiks di
      `AdminOtpRepository`, `OrderIdGenerator`, `PaymentDiscoveryService::bump`, queue
      monitor (`keys_for`: prefixed + bare + hash-tagged), serta `socket_service::cache_token`
      lewat RedisService. Helper test (`tests/common`, `tests/support`, `otp_interop`)
      diperbarui. Dikunci `tests/redis_interop.rs::the_redis_prefix_matches_laravels_str_slug`
      dan `php_reads_an_otp_rust_wrote_through_its_redis_service`.
- [x] **Project CRUD write** ditambahkan ke Rust (sebelumnya hanya ada di PHP):
      `POST /api/admin/projects/create`, `PUT /api/admin/projects/{id}`,
      `DELETE /api/admin/projects/{id}`. `CreateProjectRequest`/`UpdateProjectRequest`
      setara `ProjectInput` (name, type, slug, callback; slug harus anggota `ProjectSlug`).
      Create membangkitkan key(10)/secure(20)/value(60), membuat tabel `z__log__{id}`, dan
      memakai pesan `Success Create Project`. Update hanya menyentuh 4 field (kredensial
      tidak bisa diubah) dan menghapus cache token project (`project:token:{sha256(value)}`,
      key Redis berprefix). Delete mengembalikan payload project dan pesan `Success`.
      Test: `tests/admin_project.rs` (5 test baru).
- [x] **Middleware route disamakan dengan PHP** (`routes/api.php`):
      semua mutasi payment-categories/methods/gateways/repositories/settings/projects kini
      `EnsureAdminRole` (bukan `EnsureResourceAccess::write`; PHP memasang `admin` di dalam
      grup `access:*`; `AccessMiddlewareRoutingTest` PHP membuktikan sub-role `can_write` pun
      ditolak 403), `dashboard` kini `access:dashboard`, `gateway-history` admin-only,
      order resend-callback/set-success `access:order:write`, repository test-order
      `access:repository:write`, UAT write endpoints `access:uat:write`, hapus log project
      `access:log:write`, toggle payment method menerima `PATCH` (dan POST) seperti PHP.
      Test: `tests/route_middleware_parity.rs` (4 test).
      Test lama `a_writer_sub_role_may_create` yang bertentangan dengan PHP diubah menjadi
      `a_writer_sub_role_is_still_denied_admin_only_mutations` (baca boleh, tulis 403).
- [x] **Paritas daftar rute**: 115 rute API PHP kini semuanya ada di Rust (metode+path);
      satu-satunya ekstra Rust adalah `GET /api/version`.
- [x] **Shape `sync-missing-log`** disamakan dengan PHP:
      `{checked, created(count), existing(count), tables:[nama tabel yang baru dibuat]}`.
      Sebelumnya Rust mengembalikan `created` sebagai array tanpa `existing`/`tables`.
- [x] Transaksi DB pada project update/delete (mengikuti PHP) sudah dibungkus
      `connection.transaction`; create project + pembuatan tabel log berurutan.

## Sesi Lanjutan - Antrean Redis PHP <-> Rust, Failed Jobs, Transaksi, Prefix Cache

- [x] **Parity antrean Redis PHP <-> Rust SELESAI**:
      `src/queue/redis_driver.rs` menggantikan driver `redis` bawaan lewat
      `queue().extend("redis", ...)` dan memakai layout key + payload PHP apa adanya:
      `laravel_database_queues:<name>` (list) + `:delayed` (zset skor detik unix) +
      `:reserved` (zset skor now+90) + `:notify` (list token BLPOP);
      script push/later/pop/migrate/release/clear meniru `Illuminate\Queue\LuaScripts`.
      `retry_after` 90 (konstanta), `block_for` membaca `REDIS_QUEUE_BLOCK_FOR`
      (default 5, seperti PHP) lewat `config::queue::register`.
      **Payload dua arah**: dispatch Rust -> amplop Laravel PHP (`displayName`, `maxTries`,
      `backoff`, `data.commandName`, `data.command` = `PhpValue` serialize objek
      `App\Jobs\X` dengan properti camelCase; enum sebagai `E:...`), dan payload PHP
      yang di-reserve -> payload laravel-rust (`version/id/job/data/dispatched_at`) untuk
      worker. Mapping kelas<->nama job + nama field (`url_callback`<->`urlCallback`,
      `ttl_minutes`<->`ttlMinutes`, `raw_body`<->`rawBody`, `order_id`<->`orderId`,
      `status` enum `OrderStatus`) ada di `src/jobs/php.rs`.
      Bukti langsung: PHP `unserialize()` atas command hasil Rust berhasil (`SendMerchantCallback
      token=tok url=https://x.invalid params=...`); `php artisan queue:work redis --once --queue=interopq1`
      menjalankan job hasil dispatch Rust; `queue:work redis` Rust menjalankan payload
      `TestQueueJob` hasil tangkapan PHP. `attempts` dihitung `nilai + 1` seperti `RedisJob::attempts()`
      dan `:reserved` menyimpan JSON dengan attempts yang sudah dinaikkan. Script `pop`
      selalu `lpop` satu token `:notify` setelah mengambil job (sama dengan PHP, termasuk
      sesudah BLPOP).
      Test: `tests/redis_queue_parity.rs` (9 test: layout key, serialisasi command PHP,
      payload PHP jalan di worker Rust, data PHP->Rust, attempts/release/failed_jobs,
      delayed set, block_for default, payload PHP tak dikenal tercatat di failed_jobs,
      enum/camelCase dua arah untuk AGI+OTP) + 3 unit test `PhpValue` di
      `src/queue/php_value.rs`.
- [x] **Job tak terbaca tidak lagi hilang**: `PhpRedisJob::fail` menghapus dari `:reserved`,
      menulis baris `failed_jobs` berformat PHP (`uuid, connection, queue, payload,
      exception, failed_at`; bukan kolom laravel-rust `job_id/error`), lalu
      mengembalikan `Failed::Kept` agar framework tidak menulis baris kedua berkolom salah.
      `uuid` diambil dari payload PHP. Dikunci `tests/redis_queue_parity.rs::
      an_unknown_php_payload_is_recorded_in_failed_jobs` (payload `App\Jobs\SomePhpOnlyJob`).
- [x] **ProcessAgiCallbackJob** kini ada di Rust (`src/jobs/process_agi_callback.rs`,
      tries 5, backoff [2,5,10,30]) dan handler AGI meng-dispatch-nya (bukan inline);
      di dalamnya transaksi 3 percobaan update order + history `WEBHOOK_AGI`, dispatch
      `SendMerchantCallback` + `SendNotificationJob` seperti PHP.
- [x] **Transaksi tulis yang tersisa**: SPNPay callback (update+history), Paprika callback
      (update+history), admin set-success (update+history), Stripe confirm card
      (update+history+response), payout create (payout + 2 history + gateway, rollback
      saat gateway gagal), duitku payment sync (loop create method), UAT generate-qr dan
      notify-qris (callback + order writes). Pola: `connection.transaction(async |_| ..)`
      dengan `GatewayError`/`AgiError`/`PayoutError` diparkir lalu dikembalikan agar kode
      HTTP tetap sama.
- [x] **Cache prefix Redis**: bila `CACHE_STORE=redis`, PHP menyusun key
      `laravel_database_` (prefix facade) + `laravel_cache_` (prefix cache) + key;
      laravel-rust hanya memakai `cache.prefix`. `config::cache::register` menambahkan
      prefix facade ke `cache.prefix` bila store default redis (store memory/file tidak
      berubah). Dikunci `tests/redis_interop.rs::
      the_redis_cache_prefix_matches_php_when_the_cache_store_is_redis`.
      Catatan: `CACHE_DRIVER=file` di `.env` tidak dikenal laravel-rust (yang membaca
      `CACHE_STORE`), jadi default Rust jatuh ke memory; perilaku PHP dengan file cache
      tidak diported — storage cache Laravel tidak dibagi dengan Rust. Ini hanya relevan
      bila cutover memindahkan isi cache; tidak ada data bisnis di cache (hanya throttle).
- [ ] Catatan sisa: laravel-rust tidak punya cache store `file` (`.env` Rust hanya
      `CACHE_DRIVER=file`, bukan `CACHE_STORE`), jadi default Rust jatuh ke memory;
      throttle tetap jalan tetapi tidak berbagi counter dengan PHP. Dokumen cutover
      `deploy/CUTOVER.md` masih menyebut default `database` untuk antrean.

## Sesi Lanjutan - Penyapu Paritas Kecil

- [x] `GET /api/admin/payment-methods` (dan `GET /api/payment/getPaymentMethod`
      paginasi): `total` kini jumlah baris **sesudah filter** (search/gateway/
      is_active/categories), seperti `paginate()` PHP; sebelumnya `total` semua
      method. Test: `the_admin_method_list_total_follows_the_filters`.
- [x] `POST|PATCH /api/admin/payment-methods/{id}/toggle`: pesan sukses PHP
      `Payment method activated` / `Payment method deactivated` (sebelumnya
      `Success`), dan `is_active` dibaca dengan semantik `$request->boolean()`
      (bool JSON, `"1"`, `"true"`, `"on"`, `"yes"`; body maupun query).
      Filter `is_active` di list admin dan publik memakai semantik yang sama.
      Test: `the_toggle_message_says_which_way_it_went`,
      `the_toggle_reads_php_style_boolean_strings`.
- [x] `GET|POST /api/test/queue`: parameter `after_commit` (true/"1"/...) kini
      men-dispatch job di dalam transaksi DB dengan `afterCommit` dan
      menjawab `note: "dispatched with afterCommit() inside transaction"`,
      seperti `TestController::testQueue`. Test:
      `the_test_queue_endpoint_honours_after_commit`.

## Sesi Lanjutan - Monitor Antrean

- [x] **Bug: retry failed job hanya menghapus baris.** `QueueMonitorService::retry_failed_job`
      kini meniru `queue:retry`: payload didorong kembali ke koneksi+queue asalnya
      (attempts di-reset 0), lalu baris `failed_jobs` dihapus. Mendukung koneksi
      `redis` (lewat driver PHP-compatible) dan `database`. Test:
      `tests/redis_queue_parity.rs::retrying_a_failed_job_pushes_it_back`.
- [x] **Bentuk respons failed-jobs disamakan dengan PHP** (`getFailedJobs`):
      `{id(string), uuid, connection, queue, name, full_name, failed_at,
      exception_summary (Str::limit 200), exception_full, payload (decoded)}`.
      Sebelumnya Rust hanya mengirim `{id(number), ..., exception}`, sehingga
      kolom exception dan dialog detail di backoffice kosong. Test diperluas di
      `tests/queue_monitor.rs` dan `tests/admin_queue.rs`.
- [x] `failed_jobs.connection` yang ditulis worker Rust kini nama koneksi antrean
      (`redis`), bukan nama koneksi Redis (`default`), sehingga `queue:retry` PHP
      menemukan koneksinya. Dikunci di `tests/redis_queue_parity.rs`.

## Sesi Lanjutan - Penamaan File Mengikuti PHP

Konvensi: satu file per kelas PHP, dinamai snake_case dari nama kelasnya, dan
tipe model tidak lagi menumpang di file service/repository.

- [x] `models/request`: satu file per request PHP (`create_payment_method_request.rs`
      berisi `CreatePaymentMethodRequest`, dst). `*Input` diganti `*Request`.
      Semua file request/response bersufiks `_request.rs` / `_response.rs`
      (`order_window_request.rs`, `permission_entry_request.rs`,
      `access_role_summary_response.rs` termasuk).
- [x] `models/response`: satu file per resource PHP (`payment_method_response.rs`
      berisi `PaymentMethodResponse`, dst). `*Payload` diganti `*Response`.
- [x] `repositories/payment/payment_repository.rs` dipecah jadi
      `payment_gateway_repository.rs`, `payment_repository_repository.rs`,
      `payment_category_repository.rs`, `payment_method_repository.rs`;
      `admin_otp_repository` pindah dari `services/system/` ke `repositories/system/`.
- [x] Tipe model yang menumpang di service dipindah ke `models/`: dashboard,
      order summary/filters, gateway history, discovery view/filters, payout
      request, permissions, auth result, socket response, queue monitor
      payload, `OrderWindow`, `PermissionEntry`, `PermissionRequest`,
      `DashboardFiltersRequest`, `OrderRequest`, `OrderCreationResult`.
- [x] Error service dipindah ke modul `exceptions/` (`GatewayError`,
      `PayoutError`, `AuthError`), mengikuti `app/Exceptions` PHP.
- [x] Middleware dipecah satu file per middleware PHP
      (`ensure_admin_role.rs`, `ensure_resource_access.rs`,
      `authenticate_project_token.rs`, `authenticate_client_payment_token.rs`).
- [x] `cargo test`: 323 lulus, 0 gagal; `cargo clippy --all-targets -- -D warnings` bersih.

## Sesi Lanjutan - Audit Penamaan Menyeluruh

- [x] Duplikat `OrderCreationResult` (ada di `order_request.rs` dan
      `order_creation_response.rs`) dihapus.
- [x] Setiap file `src/` kini berisi satu tipe publik; tidak ada lagi file
      gabungan di `models`, `enums`, `http`, `jobs`, `queue`, atau `console`.
- [x] `auth_response.rs` -> `otp_requested_response.rs` + `login_response.rs`;
      `permissions_response.rs` -> `permission_response.rs` + `permissions_response.rs`;
      `access_role_response.rs` -> `access_role_response.rs` + `permission_access_response.rs`;
      `discovery_response.rs` -> `payment_method_view_response.rs` + `method_filters_request.rs`;
      `history_response.rs` -> 3 file; `order_summary_response.rs` -> summary/status + `order_filters_request.rs`;
      `queue_monitor_response.rs` -> 3 file; `dashboard_response.rs` -> 8 file.
- [x] `enums/network.rs` -> `network_type.rs`, `network_code.rs`, `network_status.rs`;
      `http/guards.rs` -> `current_token.rs`, `sanctum_guard.rs`;
      `jobs/php.rs` -> `jobs/php/{php_kind,php_field,php_job_spec}.rs`;
      `queue/redis_driver.rs` -> `php_job.rs`, `php_redis_job.rs`;
      `queue/php_value.rs` -> `php_key.rs`; `console/commands.rs` -> `prune_expired_tokens.rs`.
- [x] Test kredensial proyek TEST dibuat mandiri (menghapus proyek TEST lama dulu),
      sehingga tidak lagi bergantung sisa data run sebelumnya.
- [x] `cargo test`: 323 lulus, 0 gagal; clippy `-D warnings` bersih.

## Sesi Lanjutan - Monitor Antrean Lanjutan

- [x] Failed job dikenali lewat **uuid** juga, seperti `database-uuids` failer
      PHP (`find`/`forget` memakai `where('uuid', ...)`), tidak hanya id
      numerik. Sebelumnya id non-numerik di-parse menjadi `0` sehingga bisa
      salah menghapus baris. Test: `failed_jobs_are_addressed_by_id_or_uuid`.
- [x] Pencarian failed jobs mencakup kolom `uuid` (PHP mencari uuid, queue,
      payload, exception).
- [x] `repository_payload` (model response payment repository) dipindah dari
      `http/controllers/admin/helpers.rs` ke
      `models/response/payment/payment_repository_response.rs`.

## Sesi Lanjutan - Perintah queue:* di Tabel failed_jobs PHP

- [x] **Bug: `queue:failed`/`queue:retry` gagal** karena perintah bawaan framework
      membaca kolom `job_id`/`error`, sedangkan tabel `failed_jobs` PHP memakai
      `uuid`/`exception`. Perintah Rust sendiri (`console/queue_{failed,retry,forget,flush}.rs`)
      didaftarkan dan menggantikan perintah bawaan (registrasi dengan nama sama
      menimpa yang lama): list, retry (payload didorong kembali, attempts 0),
      forget, dan flush (`--hours`), semua lewat `QueueMonitorService`.
- [x] `QueueMonitorService::flush_failed_jobs` kini mengembalikan jumlah baris
      terhapus (dipakai pesan perintah).
- [x] Diverifikasi langsung: `queue:forget probe-uuid-2`, `queue:retry probe-uuid-1`
      (job masuk Redis dengan `attempts: 0`).
