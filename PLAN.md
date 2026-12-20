# Plan Migrasi: Laravel (PHP) → Laravel for Rust

> Proyek: **Payment Middleware & Aggregator Backend**
> Sumber: `../laravel/` (Laravel 13 + PHP 8.6, 160 file, ±18.000 baris di `app/`)
> Target: `rust/` memakai crate `laravel-rust` 0.3 (Laravel for Rust, berbasis Axum)
> Dokumen ini adalah rencana eksekusi per fase, bukan ringkasan arsitektur.

---

## 0. Prinsip Dasar

1. **Database dibekukan.** Rust membaca skema MySQL yang sama (tabel, enum, JSON, index fungsional, tabel log dinamis). Tidak ada migration ulang.
2. **Redis dibekukan.** Semua key harus identik agar PHP dan Rust bisa jalan bersamaan.
   **Penting:** facade Redis Laravel menambahkan prefix `config('database.redis.options.prefix')`
   = `env('REDIS_PREFIX', Str::slug(env('APP_NAME','laravel'),'_').'_database_')` ke SEMUA key;
   dengan APP_NAME=Laravel key asli berawalan `laravel_database_` (mis. `laravel_database_admin_otp:...`).
   Rust menerapkan prefix yang sama lewat `config::redis::redis_key_prefix()` + `RedisService::key()`,
   jadi sebutan key di bawah adalah key logis (tanpa prefix):
   `admin_otp:{purpose}:{email}`, `admin_otp:daily:{email}:{Ymd}`, `payment_token:*`, `snap_token:*`,
   `project:token:{sha256}`, `payment:categories:version`, `payment:methods:version`,
   `order:counter:{Ymd}`, `lock:order:create:{type}:{reference}`, `queues:*`.
3. **Kontrak HTTP dibekukan.** Envelope `{status, code, message, data}` dipertahankan, termasuk quirk:
   `failedResponse` selalu HTTP **400** walau `code` = 404/500, `successResponse` selalu HTTP **200**.
4. **Strangler pattern.** PHP tetap hidup sampai endpoint Rust lulus parity test. Nginx mengarahkan per prefix.
5. **Parity dulu, perbaikan belakangan.** Perubahan perilaku hanya dengan persetujuan klien merchant.
6. **Satu penulis per endpoint saat cutover.** Tidak ada dua proses menulis data yang sama bersamaan.

---

## 1. Peta Fase

| Fase | Nama | Fokus | Estimasi |
|:---:|:---|:---|:---:|
| 0 | Bootstrap | Skeleton, config, DB, Redis, logging | 3–5 hari |
| 1 | Domain & Infrastruktur Inti | Model, enum, helper, Redis service | 7–10 hari |
| 2 | Auth Admin, RBAC & Discovery | OTP, token, access, endpoint baca | 7–10 hari |
| 3 | Webhook & Callback | Semua callback gateway + signature | 10–15 hari |
| 4 | Merchant Order API | Order, payment, payout, adapter gateway | 12–15 hari |
| 5 | Client Flow & Frontend | Token checkout, Inertia React | 5–10 hari |
| 6 | Queue, Worker & Scheduler | Job, worker, scheduler, queue monitor | 5–7 hari |
| 7 | Admin CRUD, Cutover & Decommission | CRUD admin, project logs, cutover | 8–12 hari |

**Total: ± 11 minggu** untuk 1 engineer; ± 6–8 minggu bila 2 orang paralel
(1 orang gateway/webhook, 1 orang admin/infra).

---

## 2. Fase 0 — Bootstrap & Fondasi Proyek

**Tujuan:** `rust/` bisa dikompilasi, connect ke MySQL & Redis yang sama, dan punya logging yang aman.

### Pekerjaan
- [x] `rust/Cargo.toml`:
  - `edition = "2024"`, `rust-version = "1.99"`, `[lib] name = "app"`.
  - `laravel-rust = { version = "0.3", default-features = false, features = ["database-mysql", "redis"] }`
  - Helper: `serde`, `serde_json`, `chrono`, `uuid`, `thiserror`, `tracing`, `hmac`, `sha2`, `subtle`.
- [x] Struktur direktori sesuai skeleton:
  `src/{main.rs, app.rs, lib.rs, testing.rs}`, `src/routes/{mod,api,web}.rs`,
  `src/http/{handlers,middleware}`, `src/models/`, `src/services/`, `src/jobs/`, `src/config/`, `src/console/mod.rs`.
- [x] `.env` di `rust/` (salin nilai dari `../laravel/.env`; `APP_KEY` di-generate).
- [x] `src/config/database.rs` → MySQL dari `DB_HOST/DB_PORT/DB_DATABASE/...`.
- [x] `src/config/services.rs` → `PAYMENT_URL`, `SOCKET_API_URL`, dsb. (tanpa `env()` liar, semua lewat config).
- [x] Logging + **redaksi field sensitif** (port `SENSITIVE_KEYS` dari `LogHelper`).
- [x] Route `/up` (health) dan `GET /api/version` (sementara).
- [x] `tests/smoke.rs`: koneksi DB (`SELECT 1`), Redis `PING`, unit test redaksi log.
- [x] `.env.testing` untuk database test MySQL terpisah.

### Deliverable
`cargo run` menyalakan server di port 2000; `/up` → 200; `cargo test` hijau.

### Kriteria Selesai
- [x] Build bersih `cargo clippy --all-targets -- -D warnings`.
- [x] Koneksi ke DB & Redis produksi-dev berhasil.
- [x] Payload log `{ "stripe_secretkey": "x" }` ter-redaksi jadi `***REDACTED***`.
- [x] Tidak ada `env()` di luar `src/config/`.

### Risiko
- Framework 0.x: pin versi di `Cargo.lock`, jangan upgrade di tengah migrasi.
- Skeleton resmi memakai path sibling (`omega-workspace`); kita pakai dependency crates.io agar standalone.

---

## 3. Fase 1 — Domain Model, Enum & Infrastruktur Inti

**Tujuan:** semua entitas, enum, helper, dan Redis service tersedia dengan perilaku identik.

### Pekerjaan

**Model (`src/models/`)** — 17 tabel:
`Order`, `Project`, `PaymentGateway`, `PaymentRepository`, `PaymentMethod`, `PaymentCategory`,
`Setting`, `User`, `AccessRole`, `AccessRolePermission`, `AccessRolePermissionTarget`,
`PersonalAccessToken`, `OrderHistory`, `Payout`, `PayoutHistory`.

**Enum (`src/enums/`)** — port dari 15 enum PHP, termasuk alias:
- `ProjectSlug::from_name` → `bank_agi`, `agi`, `artha-graha`, `bank-artha-graha`.
- `OrderStatus::from_name` → `PAID/SETTLEMENT/SETTLED/CAPTURE` → `SUCCESS`; `DENY/DENIED/CANCEL/CANCELED/CANCELLED/VOIDED` → `FAILED`; `EXPIRE` → `EXPIRED`.
- `PaymentModeType`, `AccessResource`, `AccessScope`, `UserRole`, `SurchargeMode`, `DirectFlow`,
  `StripePaymentMethodType`, `PayoutGateway`, `OtpPurpose`, `NetworkType`, `NetworkStatus`,
  `NetworkCode`, `TransferStatus`.

**Helper (`src/support/`)**:
- `ApiResponse<T>` → envelope kompatibel (`success`, `success_response`, `failed_response`,
  `unauthorized_response`, `format_pagination`).
- `FormatHelper` (`is_not_empty`, dsb.), `PaginationHelper` (clamp `per_page` maks 100).
- `OrderIdGenerator`: Redis `INCR order:counter:{Ymd}` + `EXPIRE 172800`, format `YYYYMMDD-NNNNN`.
- `PayoutReferenceGenerator`.
- `LogHelper`: redaksi + tulis ke tabel log project bila `id_project` diberikan.

**Infrastruktur**:
- `RedisService`: `get/set/setex/has/ttl/del/remember/increment/decrement/lock/unlock/llen/lrange/zcard/zrange/info`,
  plus `generate_payment_token`, `get_payment_token`, `delete_payment_token`,
  `store_snap_access_token`, `get_snap_access_token` dengan key yang sama persis.
- `ProjectRepository`, `SettingRepository`, `BaseRepository`-equivalent.

### Deliverable
Library domain lengkap + unit test.

### Kriteria Selesai
- [x] Test parity `from_name()` untuk **semua** nilai & alias enum.
- [x] Snapshot JSON `ApiResponse` identik dengan output PHP untuk 6 bentuk respons.
- [x] Test kompatibilitas Redis dua arah: PHP menulis → Rust membaca, Rust menulis → PHP membaca.
- [x] `OrderIdGenerator` menghasilkan format yang sama dengan counter yang sama.

### Test PHP yang diport
`AccessEnumsTest`, `RedisServiceTest`, `LogRedactionTest`, `BankAgiLogRedactionTest`.

---

## 4. Fase 2 — Auth Admin, RBAC & Discovery Endpoint

**Tujuan:** admin bisa login lewat Rust dan seluruh endpoint baca (kategori/metode pembayaran) bekerja.

### Pekerjaan
- [x] **OTP login** (`AdminAuthController`): `POST /api/login/request-otp`, `POST /api/login/verify-otp`.
  - Redis key & JSON `{code_hash, attempts}` sama; bcrypt (`$2y$`) kompatibel.
  - Cooldown 60 dtk, maks 3/hari, maks 5 percobaan, TTL 10 menit.
  - `SendAdminOtpMail` (SMTP).
- [ ] **Token backoffice** (pengganti Sanctum):
  - `RequestGuard` custom: baca `Authorization: Bearer {id}|{plain}`,
    cari `personal_access_tokens` dengan `token = sha256(plain)`, cek `expires_at`.
  - Buat token dengan `expires_at` = 2880 menit (`BACKOFFICE_TOKEN_TTL_MINUTES`).
  - `GET /api/admin/me`, `POST /api/admin/logout`.
- [x] **RBAC**: `AccessService` (`permissions_for`, `can_read`, `can_write`,
  `allowed_repository_ids`, `allowed_project_ids`, `allowed_order_repository_ids`),
  middleware `admin` dan `access:{resource}` / `access:{resource}:write`.
- [x] **Rate limit** `throttle:api` (120/menit; webhook 600/menit).
- [x] **Discovery endpoint** (`PaymentController` baca):
  `GET /api/payment/getPaymentCategory`, `/getPaymentMethod`, `/getDetailPaymentMethod`,
  `/category/{id}`, `/method/{id}`.
- [x] **Cache**: `payment:categories:version`, `payment:methods:version`, `remember` TTL 86400.

### Kriteria Selesai
- [x] Token Sanctum lama (dibuat PHP) tetap valid di Rust, dan sebaliknya.
- [x] OTP yang dibuat PHP bisa diverifikasi Rust (dan sebaliknya).
- [x] Matriks izin `access:{resource}` sama: admin bypass, sub-role sesuai scope/write.
- [x] Respons discovery byte-identik (setelah normalisasi urutan key).

### Test PHP yang diport
`AccessManagementApiTest`, `AccessMiddlewareRoutingTest`, `AccessServiceTest`,
`AccessRoleSeederTest`, `PaymentCategoryAndMethodTest`, `AdminSessionLifetimeTest`,
`MultiAccountSessionTest`.

---

## 5. Fase 3 — Webhook & Callback Gateway

**Tujuan:** seluruh callback gateway diproses Rust dengan signature enforcement yang sama (fail-closed).

### Pekerjaan
- [x] Raw body extractor (wajib untuk HMAC Stripe).
- [x] Route group:
  - `/api/callback/{duitku,midtrans,xendit,spnpay,stripe,payout/stripe,paprika,test}`
  - `/api/paprika/{snap/v1.0/access-token/b2b,webhook,callback}`
  - `/api/bank/agi/{access-token,notify-va,notify-qris}`
- [x] Verifikasi signature per gateway:
  - Stripe: `Stripe-Signature` (`t`, `v1`, HMAC-SHA256, toleransi 300 dtk).
  - Paprika: RSA-SHA256 (`openssl`), header `X-CLIENT-KEY/X-TIMESTAMP/X-SIGNATURE`.
  - Bank AGI: BI SNAP signature + `X-SIGNATURE`.
  - Duitku/SPNPay: signature wajib; tolak bila credential/ signature kosong.
- [x] Transisi status order, tulis `order_histories`, dispatch `SendMerchantCallback`.
- [x] Idempotensi callback (order yang sudah SUCCESS tidak diproses ulang).
- [x] `callbackTest` hanya aktif di non-production.

### Kriteria Selesai
- [x] Test fail-closed untuk semua gateway.
- [ ] Golden replay: payload callback asli → PHP dan Rust menghasilkan status order,
  `order_histories`, dan respons yang sama.
- [x] Tidak ada panik/500 pada payload rusak; perilaku sama dengan PHP.

### Test PHP yang diport
`WebhookSignatureEnforcementTest`, `CallbackTestEndpointTest`, `PaprikaCallbackTest`,
`BankAgiSignatureTest`, `BankAgiIntegrationTest` (bagian webhook), `SecurityHardeningTest`.

---

## 6. Fase 4 — Merchant Order API & Gateway Adapter

**Tujuan:** merchant bisa membuat order, cek status, dan payout lewat Rust untuk semua gateway.

### Pekerjaan
- [x] Route `/api/order/*`: `index`, `summary`, `detail`, `checkOrderStatus`, `create`,
  `set-success`, `stripe/confirm`; `/api/payment/createPayment`; `/api/payout/create`.
- [x] **Strategy router** per `ProjectSlug` di handler `store` (port `match` di `OrderController`).
- [x] **Idempotency lock**: `lock:order:create:{type}:{reference}` TTL 30, fail-open bila Redis error.
- [x] Adapter per gateway (bertahap, urutan termudah dulu):
  1. Xendit → 2. Midtrans → 3. Duitku → 4. SPNPay → 5. Stripe → 6. Paprika → 7. Bank AGI.
  Masing-masing: create order, `checkStatus`, `fetchHistory`, callback (sudah di Fase 3).
- [x] Surcharge/fee calculator (`SurchargeMode`, Stripe zero-decimal currency).
- [x] Payout: `PayoutService` (router `PayoutGateway`) + `StripePayoutService`.
- [ ] Transaksi DB + rollback pada error, seperti controller PHP.

### Kriteria Selesai
- [ ] Order nyata berhasil dibuat di **sandbox** setiap gateway (kredensial dari `.env.test`).
- [x] Duplicate request mengembalikan 409 dengan pesan yang sama.
- [ ] `checkOrderStatus` mencocokkan respons gateway asli.
- [ ] Validasi input menghasilkan pesan & status yang sama dengan PHP.

### Test PHP yang diport
`OrderFilterApiTest`, `OrderGlobalValueTest`, `OrderIdempotencyLockTest`,
`OrderSetSuccessAdminTest`, `OrderStatusAndCallbackConsistencyTest`,
`PaprikaOrderCreateTest`, `PaprikaVATest`, `StripeSurchargeTest`, `PaymentServiceTest`,
`PaprikaServiceTest`, `BankAgiIntegrationTest` (bagian order).

---

## 7. Fase 5 — Client Payment Flow & Frontend Inertia

**Tujuan:** checkout client dan backoffice React berjalan di atas Rust.

### Pekerjaan
- [x] **Token checkout**: `AuthenticateClientPaymentToken` (header `Token` → `payment_token:*`),
  cek kecocokan `reference`.
- [x] Endpoint `/api/client/order/{detail,checkOrderStatus,createPayment}` dan
  `/api/client/payment/{getPaymentCategory,getPaymentMethod,getDetailPaymentMethod}`.
- [x] Halaman web: `/`, `/login`, `/dashboard`, `/admin/{resource}...` (Blade → Inertia page).
- [ ] Inertia setup (`HandleInertiaRequests`, root view `resources/views/app.html`).
- [ ] Port React SPA (157 file TS/TSX) dari `resources/js/src/features/{auth,dashboard,logs,queue,uat}`
  ke `resources/js/pages/` + shared components; jalankan Vite Plus.
- [x] Static assets `public/build`, CORS sesuai `CORS_ALLOWED_ORIGINS`.

### Kriteria Selesai
- [ ] Alur checkout penuh: merchant buat order → client buka halaman → pilih metode →
  bayar → status berubah → callback.
- [ ] Semua layar backoffice (login, dashboard, logs, queue, uat) berfungsi terhadap API Rust.
- [ ] Tidak ada regresi tampilan dibanding versi PHP.

---

## 8. Fase 6 — Queue, Worker & Scheduler

**Tujuan:** pekerjaan asinkron berjalan dengan retry/failed-job yang setara.

### Pekerjaan
- [x] Job (`#[derive(Queueable)]` + `#[job]`):
  - `SendMerchantCallback` (`tries = 5`, `backoff = 10`, header `Token`, timeout 30s, retry 2×).
  - `SendPayoutCallback` (`tries = 5`, `backoff = 10`).
  - `SendNotificationJob` (`tries = 3`, `backoff = 5`, socket API).
  - `SendAdminOtpMail` (`tries = 3`, `backoff = 10`).
  - `ProcessAgiCallbackJob` (`tries = 5`, `backoff = [2,5,10,30]`).
  - `TestQueueJob`.
- [x] `dispatch(...)->after_commit()` di dalam transaksi.
- [ ] `src/config/queue.rs`: koneksi `redis` dan `database` dengan nama tabel `jobs`/`failed_jobs` yang sama.
- [ ] Worker: `cargo run -- queue:work --queue=default --tries=3 --backoff=30 --timeout=60 --concurrency=2`.
- [x] Scheduler (`src/console/mod.rs`): prune token kedaluwarsa `daily`.
- [x] `QueueMonitorService` + endpoint `/api/admin/queue/*` (parse `queues:*` Laravel).
- [ ] `RabbitMQService` (fitur `lapin`) bila masih dipakai produksi.

### Kriteria Selesai
- [ ] Job yang di-dispatch PHP bisa dieksekusi worker Rust (payload kompatibel), dan sebaliknya.
- [ ] Job gagal masuk `failed_jobs` dengan `tries`/`backoff` yang sama; bisa di-retry.
- [ ] Queue monitor menampilkan angka yang sama dengan PHP.

### Test PHP yang diport
`AdminQueueMonitorTest`, `RabbitMQServiceTest`.

---

## 9. Fase 7 — Admin CRUD, Cutover & Decommission

**Tujuan:** sisa endpoint admin diport, lalu trafik dipindah penuh ke Rust.

### Pekerjaan
- [x] `PaymentController` CRUD: payment gateway, repository, method, category, settings.
- [x] Project: CRUD, logs (tabel dinamis `log__{id}` / fallback `z__log__{id}`), `log-keys`,
  clear logs, sync-missing-log. **Validasi id numerik** sebelum menyusun nama tabel.
- [x] Users & AccessRole CRUD (permissions + targets).
- [x] Dashboard (`AdminDashboardController`), gateway history, UAT endpoints.
- [x] `CredentialExposureTest` parity: kredensial hanya untuk admin.
- [x] **Cutover bertahap di Nginx:**
  1. Prefix `/api/payment/get*` (baca) → 2. callback → 3. order → 4. admin → 5. web.
  2. Feature flag per prefix; rollback cepat ke upstream PHP.
- [ ] Matikan container PHP setelah 1–2 minggu stabil.
- [x] Keputusan: `PostmanSyncService` (757 baris) diport atau dipensiunkan bersama tooling PHP.

### Kriteria Selesai
- [x] Semua 112 route punya padanan Rust (atau keputusan eksplisit untuk dipensiunkan).
- [ ] Tidak ada error rate/latensi regresi setelah cutover.
- [x] Container PHP dimatikan; deployment Rust mandiri (Dockerfile + Supervisor/systemd).

### Test PHP yang diport
`ProjectLogsTest`, `PaymentRepositoryTest`, `AccessRepositoriesTest`, `AccessRoleRelationsTest`,
`CredentialExposureTest`, `ProductionMigrationCompatibilityTest`, `PostmanSyncTest` (opsional).

---

## 10. Matriks Lengkap 38 Test PHP → Fase

| # | Test | Fase |
|--:|:---|:---:|
| 1 | AccessEnumsTest | 1 |
| 2 | RedisServiceTest | 1 |
| 3 | LogRedactionTest | 1 |
| 4 | BankAgiLogRedactionTest | 1 |
| 5 | AccessManagementApiTest | 2 |
| 6 | AccessMiddlewareRoutingTest | 2 |
| 7 | AccessServiceTest | 2 |
| 8 | AccessRoleSeederTest | 2 |
| 9 | PaymentCategoryAndMethodTest | 2 |
| 10 | AdminSessionLifetimeTest | 2 |
| 11 | MultiAccountSessionTest | 2 |
| 12 | WebhookSignatureEnforcementTest | 3 |
| 13 | CallbackTestEndpointTest | 3 |
| 14 | PaprikaCallbackTest | 3 |
| 15 | BankAgiSignatureTest | 3 |
| 16 | SecurityHardeningTest | 3 |
| 17 | OrderFilterApiTest | 4 |
| 18 | OrderGlobalValueTest | 4 |
| 19 | OrderIdempotencyLockTest | 4 |
| 20 | OrderSetSuccessAdminTest | 4 |
| 21 | OrderStatusAndCallbackConsistencyTest | 4 |
| 22 | PaprikaOrderCreateTest | 4 |
| 23 | PaprikaVATest | 4 |
| 24 | StripeSurchargeTest | 4 |
| 25 | PaymentServiceTest | 4 |
| 26 | PaprikaServiceTest | 4 |
| 27 | BankAgiIntegrationTest | 3–4 |
| 28 | AdminQueueMonitorTest | 6 |
| 29 | RabbitMQServiceTest | 6 |
| 30 | ProjectLogsTest | 7 |
| 31 | PaymentRepositoryTest | 7 |
| 32 | AccessRepositoriesTest | 7 |
| 33 | AccessRoleRelationsTest | 7 |
| 34 | CredentialExposureTest | 7 |
| 35 | ProductionMigrationCompatibilityTest | 7 |
| 36 | PostmanSyncTest | 7 (opsional) |
| 37 | ExampleTest (Feature) | — |
| 38 | ExampleTest (Unit) | — |

---

## 11. Strategi Parity & Koeksistensi

### 11.1 Harness Golden Test
1. Siapkan dump MySQL kecil + fixture Redis.
2. Jalankan request yang sama ke PHP (`:2000`) dan Rust (`:2001`).
3. Bandingkan: status code, header penting, dan JSON (normalisasi urutan key, normalisasi float).
4. Simpan snapshot di `rust/tests/golden/`.

### 11.2 Aturan Koeksistensi
- Hanya satu proses yang menulis untuk endpoint tertentu (diatur Nginx).
- Redis lock dipakai bersama, jadi idempotensi tetap berlaku lintas proses.
- Token, OTP, dan session kompatibel dua arah.
- Queue: worker PHP dan worker Rust tidak boleh mengonsumsi antrean yang sama dalam waktu lama.

### 11.3 CI
- `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`.
- Job CI parity (PHP + Rust) hanya untuk endpoint yang sudah diport.

---

## 12. Deployment Cutover

```nginx
# contoh bertahap
location ^~ /api/payment/get { proxy_pass http://rust_upstream; }
location ^~ /api/callback   { proxy_pass http://rust_upstream; }
location ^~ /api/order      { proxy_pass http://rust_upstream; }
location ^~ /api/admin      { proxy_pass http://rust_upstream; }
location /                  { proxy_pass http://php_upstream; }
```

- Port Rust default `2000` (sesuai `SERVER_PORT`).
- Health check `/up`.
- Rollback: cukup ubah upstream kembali ke PHP (tanpa migrasi data).
- Setelah stabil: matikan `supervisor` PHP (octane, queue-worker, scheduler) dan container-nya.

---

## 13. Risiko Utama & Mitigasi

| Risiko | Dampak | Mitigasi |
|:---|:---|:---|
| Framework masih 0.x, API berubah | Build pecah di tengah migrasi | Pin `Cargo.lock`, baca `docs/upgrade.md`, upgrade hanya di awal fase |
| Sanctum & middleware kustom tidak ada di framework | Auth tidak kompatibel | `RequestGuard` custom yang membaca tabel & format token yang sama |
| Enkode JSON beda (float, key order) | Merchant client rusak diam-diam | Serializer khusus + golden test |
| Quirk HTTP status (semua error 400) | Perilaku client berubah | Replikasi dulu, perbaiki dengan persetujuan |
| Signature/encryption beda byte | Webhook ditolak/diterima salah | Vektor uji dari data asli produksi |
| Format antrean Redis/RabbitMQ | Job hilang/duplikat saat paralel | Payload kompatibel, satu konsumen per antrean |
| Tabel log dinamis | SQL injection / query rusak | Validasi id numerik + query builder ter-parameter |
| Timezone (app UTC, DB +00, UI Jakarta) | Filter tanggal meleset | Semua query UTC, format di layer response |
| Redis lock fail-open vs fail-closed | Order dobel saat Redis down | Port semantik eksplisit + dokumentasi |
| Frontend Inertia ≠ SPA lama | Regresi UI backoffice | Port halaman satu per satu, serve aset lama sebagai fallback |

---

## 14. Definisi Selesai (Definition of Done) per Fase

Sebuah fase dianggap selesai hanya jika:
1. Semua item checklist fase itu terpenuhi.
2. Test parity untuk endpoint terkait hijau (PHP vs Rust).
3. `cargo clippy --all-targets -- -D warnings` bersih.
4. Tidak ada regresi pada test dari fase sebelumnya.
5. Endpoint yang sudah diport bisa diarahkan Nginx ke Rust dan rollback ke PHP tanpa migrasi data.
6. Dokumentasi singkat di `rust/docs/` diperbarui (endpoint, env baru, keputusan).

---

## 15. Langkah Berikutnya

Mulai **Fase 0**:
```bash
cd rust
cargo init --lib --name middleware-payment
# tambahkan [lib] name = "app", dependency laravel-rust 0.3, lalu scaffold src/
```

Setelah Fase 0 selesai, lanjut Fase 1 (domain & enum) sebelum menyentuh gateway apa pun.
