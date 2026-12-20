<div align="center">

# 💳 Payment Middleware & Aggregator Backend

**Rust rewrite of the Laravel payment middleware, built on Laravel for Rust.**

[![Rust 1.99](https://img.shields.io/badge/Rust-1.99-000000?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Laravel for Rust 0.3](https://img.shields.io/badge/Laravel_for_Rust-0.3-FF2D20?style=flat-square&logo=laravel&logoColor=white)](https://crates.io/crates/laravel-rust)
[![Edition 2024](https://img.shields.io/badge/Edition-2024-4E4376?style=flat-square)](https://doc.rust-lang.org/edition-guide/rust-2024/index.html)
[![MySQL](https://img.shields.io/badge/MySQL-8-4479A1?style=flat-square&logo=mysql&logoColor=white)](https://www.mysql.com)
[![Redis](https://img.shields.io/badge/Redis-7-DC382D?style=flat-square&logo=redis&logoColor=white)](https://redis.io)
[![Tests](https://img.shields.io/badge/tests-324_passing-brightgreen?style=flat-square)](#-testing)

High-performance payment gateway aggregation platform that normalizes payment flows across multiple providers
(**Duitku, Midtrans, Xendit, SPNPay, Stripe, Paprika, Bank AGI**) into a single, unified API interface.

This crate is the Rust port of [`../laravel`](../laravel): same MySQL schema, same Redis keys, same HTTP contract,
so both apps can run side by side during the cutover.

</div>

---

## 🧭 Documentation Navigation

| Topic | Description | Link |
|:---|:---|:---:|
| 🚀 **Quick Start** | Build, configure, migrate, and run the server. | [⚡ **Jump to setup**](#-quick-start) |
| 🏗️ **Architecture** | Layered flow: routes → controllers/handlers → services → repositories → models. | [📖 **Backend layout**](#️-architecture) |
| 📋 **Migration Plan** | The phase-by-phase port plan from the PHP app. | [🗺️ **PLAN.md**](PLAN.md) |
| 📈 **Migration Progress** | Per-phase status, verification results, and the real bugs found while porting. | [✅ **PROGRESS.md**](PROGRESS.md) |
| 🚢 **Cutover Guide** | nginx upstream, supervisor programs, and the switch-over checklist. | [📦 **CUTOVER.md**](deploy/CUTOVER.md) |
| 💳 **Payment Gateways** | Which gateway supports which flow. | [📂 **Gateway matrix**](#-supported-payment-gateways) |
| 🧪 **Testing** | Run the suite against the real MySQL and Redis. | [🧪 **Testing**](#-testing) |

---

## ✨ Highlights

| | |
|:---|:---|
| 🦀 **Same framework ideas** | Built on [`laravel-rust`](https://crates.io/crates/laravel-rust) 0.3: Eloquent-style models, a container, config sections, console commands, queue workers, and a scheduler. |
| 🔁 **Drop-in queue** | A Redis queue driver that speaks Laravel PHP's exact key layout and payloads (`queues:<name>`, `:delayed`, `:reserved`, `:notify`, Lua scripts, PHP-serialized commands), so PHP and Rust workers take each other's jobs. |
| 🗄️ **Frozen database** | The same MySQL schema as PHP; no migration rewrites. Models map the real columns (`DECIMAL` as `Decimal`, JSON columns as `Value`). |
| 🔐 **Sanctum-compatible tokens** | `{id}\|{plain}` with `sha256(plain)` in the token column, so tokens issued by one app work in the other. |
| 📬 **OTP interop** | Admin OTPs live at `admin_otp:{purpose}:{email}` as `{code_hash, attempts}` with bcrypt hashes PHP wrote. |
| 🧩 **One class per file** | Requests, responses, repositories, services, middleware, and errors follow the PHP tree name for name. |

---

## ⚡ Quick Start

### Prerequisites

- **Rust 1.99** (edition 2024)
- **MySQL 8** with the PHP app's schema
- **Redis 7** (queue, cache, OTP, tokens)

### 1. Configure

The app reads the same variables as the PHP app from `.env`:

```bash
cp .env.example .env   # if you keep one around, otherwise write .env by hand
```

| Variable | Purpose |
|:---|:---|
| `APP_KEY` | Encryption key for deterministic ids (e.g. Paprika's `X-EXTERNAL-ID`). |
| `APP_URL`, `SERVER_PORT` | The public URL and the port `serve` listens on (default `2000`; this project runs `2001`). |
| `DB_*` | MySQL connection. |
| `REDIS_HOST`, `REDIS_PORT`, `REDIS_PASSWORD` | Shared Redis. |
| `REDIS_PREFIX` | Redis key prefix; defaults to `{APP_NAME}_database_`, matching Laravel. |
| `QUEUE_CONNECTION=redis` | Use the PHP-compatible queue driver. |
| `PAYMENT_URL`, `SOCKET_API_URL` | Hosted payment page and socket notification base URLs. |
| `BANK_AGI_ALLOWED_HOSTS` | Comma-separated hosts the Bank AGI base URL may point at. |
| `ADMIN_OTP_*` | OTP lifetime, resend cooldown, daily cap, attempts, and whether to expose the code (local only). |

### 2. Build and run

```bash
cargo build --release

# HTTP server
cargo run -- serve --host=127.0.0.1 --port=2001

# Queue worker (callbacks, OTP mail, notifications, payouts)
cargo run -- queue:work redis

# Scheduler (daily token pruning)
cargo run -- schedule:work
```

Migrations use the PHP app's migration files:

```bash
cargo run -- migrate            # run pending migrations
cargo run -- migrate:status     # what ran
cargo run -- migrate:fresh      # drop everything and re-run (never on production data)
```

### 3. Useful console commands

```bash
cargo run -- list               # every command
cargo run -- route:list         # every registered route
cargo run -- queue:failed       # failed jobs
cargo run -- queue:retry all    # push them back onto the queue
cargo run -- queue:flush        # delete them
```

> [!NOTE]
> Running the PHP and Rust workers against the same queue at once is fine for interop testing,
> but during cutover stop one side first so each job runs once.

---

## 🏗️ Architecture

The layers mirror the PHP app, one module per PHP folder:

```text
src/
├── app.rs                     # Application bootstrap: config, services, commands, routes, middleware
├── main.rs                    # Entrypoint (app::configure().run())
├── auth.rs                    # Authenticate + SanctumGuard wiring
├── config/                    # Config sections read from the environment
├── enums/                     # Backed enums, one file per PHP enum
├── exceptions/                # Service errors (GatewayError, PayoutError, AuthError)
├── http/
│   ├── controllers/admin/     # Backoffice controllers
│   ├── handlers/              # Public, client, merchant, webhook, and UAT endpoints
│   ├── middleware/            # One file per PHP middleware
│   ├── current_token.rs       # Request token extension
│   └── sanctum_guard.rs       # Bearer-token RequestGuard
├── jobs/                      # Queued jobs + the PHP <-> Rust job class table
├── models/
│   ├── entity/                # MySQL models
│   ├── request/               # *_request.rs, one per PHP request class
│   └── response/              # *_response.rs, one per PHP resource class
├── queue/                     # PHP-compatible Redis driver, payloads, PHP serialize parser
├── repositories/              # Data access, one file per PHP repository
├── routes/                    # api.rs and web.rs
├── services/                  # Business logic, one file per PHP service
└── support/                   # ApiResponse, pagination, signature, URL and format helpers
```

### Request flow

```text
HTTP request
   │
   ▼
routes/api.rs ──► middleware (throttle, auth, access)
   │
   ▼
http/handlers | http/controllers ──► services ──► repositories ──► models/entity ──► MySQL
   │                                    │
   │                                    └──► queue (Redis, PHP layout)
   ▼
models/response  ──►  ApiResponse envelope  ──►  JSON
```

---

## 💳 Supported Payment Gateways

| Gateway | Module | Notes |
|:---|:---|:---|
| **Duitku** | `services/payment/gateway/duitku.rs` | Hosted payment portal and direct channels. |
| **Midtrans** | `services/payment/gateway/midtrans.rs` | Snap checkout. |
| **Xendit** | `services/payment/gateway/xendit.rs` | Invoice checkout and history. |
| **SPNPay** | `services/payment/gateway/spnpay.rs` | Payment portal and direct closed amount. |
| **Stripe** | `services/payment/gateway/stripe.rs` | Hosted checkout, PaymentIntent, confirm card. |
| **Paprika** | `services/payment/gateway/paprika.rs`, `paprika_snap.rs` | SNAP 1.0 QRIS and virtual accounts. |
| **Bank AGI** | `services/payment/gateway/bank_agi.rs` | BI SNAP QRIS, status query, notifications. |

Callbacks verify each gateway's signature (`support/signature.rs`) before anything is written.

---

## 🔁 PHP <-> Rust Interop

Both apps can share one deployment while the migration is finished:

| Shared thing | How it stays compatible |
|:---|:---|
| **Redis queue** | Same keys, same Lua scripts, same payload envelope. Rust jobs are written as PHP envelopes (`data.command` PHP-serialized) and PHP payloads are read back into Rust payloads. |
| **Failed jobs** | Written to `failed_jobs` with PHP's columns (`uuid`, `connection`, `queue`, `payload`, `exception`, `failed_at`), so `queue:retry` in either app can re-queue them. |
| **Cache** | When the cache store is Redis, the key is `laravel_database_` + `laravel_cache_` + key, as PHP builds it. |
| **Tokens** | Personal access tokens keep PHP's `{id}\|{plain}` format and `sha256` hash. |
| **OTP** | The same Redis key and JSON shape, with bcrypt hashes readable by both. |
| **Database** | One schema, one set of rows. |

The queue driver lives in [`src/queue/redis_driver.rs`](src/queue/redis_driver.rs); the job class table in
[`src/jobs/php.rs`](src/jobs/php.rs).

---

## 🧪 Testing

The suite runs against the real test database (`db_middleware_payment_rust_test`) and the shared Redis:

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

Current status: **324 tests passing**, clippy clean.

```text
tests/
├── smoke.rs, enums.rs, models.rs, support.rs      # Foundation parity with PHP
├── admin_*.rs, access_service.rs                  # Backoffice auth, RBAC, CRUD
├── gateway_*.rs, callbacks.rs, *_callback.rs      # Gateway adapters and webhooks
├── order_*.rs, client_payment.rs                  # Merchant and checkout flows
├── redis_queue_parity.rs, redis_interop.rs        # PHP <-> Rust Redis interop
├── queue_monitor.rs, jobs.rs                     # Queue monitor and job retry policy
├── otp_interop.rs, token_interop.rs               # Shared OTP and token formats
└── route_*.rs, web_shell.rs                       # Route surface and backoffice shell
```

> [!TIP]
> Tests share one MySQL database with no per-test transactions, so they use random
> keys and references to stay independent between runs.

---

## 🐳 Docker and Deployment

```bash
docker build -t middleware-payment-rust .

docker run --rm -p 8000:8000 --env-file .env middleware-payment-rust
```

The image runs `supervisord` with three programs: `web` (HTTP), `worker` (`queue:work`), and
`scheduler` (`schedule:work`). See [`deploy/`](deploy) for the supervisor configs and
[`deploy/CUTOVER.md`](deploy/CUTOVER.md) for the nginx upstream switch.

---

## 📋 Project Status

The migration plan (`PLAN.md`) runs in phases; `PROGRESS.md` records what is done and why.
Open items need a server, credentials, or a decision rather than code:

- Production cutover (nginx upstream, stopping the PHP container)
- Queue workers and the scheduler on the deployment servers
- A golden replay of real callback payloads (needs a production dump)
- The `orders.id` primary-key schema decision
- PHP's `file` cache store, which `laravel-rust` does not provide

---

## 🤝 Contributing

1. Keep the PHP app as the reference: `../laravel` decides behavior, this crate follows it.
2. One class per file, named after the PHP class in snake case (`CreatePaymentMethodRequest` →
   `create_payment_method_request.rs`).
3. Add a test for every behavior change; keep `cargo clippy --all-targets -- -D warnings` clean.
4. Update `PROGRESS.md` when a migration item is finished.

---

## 📄 License

Private project. Not published to crates.io (`publish = false`).
