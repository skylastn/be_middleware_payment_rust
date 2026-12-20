# Cutover PHP → Rust

The Rust app is a drop-in replacement for the PHP backend: the same database
schema, the same Redis keys, the same API envelopes, and the same backoffice
shell. Both can run side by side (strangler pattern) until the switch.

## 1. Prepare

```bash
cd rust
cp .env.example .env              # or copy the PHP app's .env
# Check these values:
#   APP_KEY / APP_ENV / APP_DEBUG
#   DB_* (same database as PHP), REDIS_*, PAYMENT_URL
#   MAIL_* (OTP mail), SOCKET_API_URL (realtime notifications)
cargo build --release
cargo run -- migrate:status      # never run migrations against the PHP database
```

The database is owned by the PHP migrations. Do **not** run Rust migrations
against it; the Rust models match the existing tables.

## 2. Rehearse in parallel

Run the Rust server next to PHP, on another port:

```bash
./target/release/middleware-payment serve --host=127.0.0.1 --port=2001
```

Point a test client at `:2001` and compare with `:2000` (PHP):

- merchant order create / status / check
- each gateway webhook, with the gateway's sandbox
- admin OTP login and the dashboard

The test suite covers these paths:
`cargo test` (all parity tests) and `cargo clippy --all-targets -- -D warnings`.

## 3. Start the services

Install `deploy/supervisor.conf` and start the group:

```bash
sudo supervisorctl reread
sudo supervisorctl update
sudo supervisorctl status middleware-payment:*
```

It runs three programs: the web server, two queue workers, and the scheduler
(the daily `tokens:prune`).

## 4. Switch traffic

1. Put the site into maintenance if you need zero lost webhooks.
2. Stop the PHP queue workers first, so old jobs finish:
   `supervisorctl stop laravel-worker:*` (PHP supervisor config).
3. Point Nginx at the Rust upstream (`deploy/nginx.conf`) and reload:
   `sudo nginx -t && sudo nginx -s reload`.
4. Watch the logs: `/var/log/middleware-payment/{web,worker,scheduler}.log`.

## 5. Verify

```bash
curl -s localhost:2000/api/version          # {"name":"middleware-payment",...}
curl -sI localhost:2000/dashboard           # 200, the backoffice shell
```

Send one test webhook from each live gateway and confirm the merchant callback.

## 6. Decommission PHP

Only after a quiet period with no errors:

1. Stop the PHP containers (`docker compose down`) and disable their supervisor.
2. Keep the PHP directory and its database backup for one release as rollback.
3. Rollback: restart the PHP containers and restore the old Nginx upstream.

## Docker deployment

`Dockerfile` builds a self-contained image: the release binary, the Vite assets,
and supervisor running the web server, two queue workers, and the scheduler.

```bash
docker build -t middleware-payment-rust .
docker run -d -p 8000:8000 \
  -e APP_KEY=base64:... \
  -e DB_HOST=... -e DB_DATABASE=... -e DB_USERNAME=... -e DB_PASSWORD=... \
  -e REDIS_HOST=... -e REDIS_PASSWORD=... \
  middleware-payment-rust
```

The image was verified locally: `/api/version` answers 200 and the workers and
scheduler stay up. Two things to configure on the host:

- **`APP_KEY`** is required for anything that touches encryption, sessions, or
  cookies: without it the backoffice shell answers 500 (the API still works).
- **Trusted hosts**: a request whose `Host` header is not in the `TrustHosts`
  list is answered 400. Point the public domain at the container, or extend the
  trusted hosts for local probes.

## Notes

- `APP_KEY` must be a 32-byte key (`base64:` of 32 bytes) for AES-256-CBC. The
  PHP key may be a different length: generate one with `cargo run -- key:generate`
  and keep it stable, since sessions and encrypted columns depend on it.
- Vite assets are served by the app from `public/build`; rebuild them with
  `pnpm run build` in the PHP app when the frontend changes.
- Queue: set `QUEUE_CONNECTION=redis` (as the PHP app does). The Rust `redis`
  queue driver (`src/queue/redis_driver.rs`) reads and writes Laravel PHP's own
  layout (`laravel_database_queues:<name>` list, `:delayed`/`:reserved`/
  `:notify`) and payloads (PHP-serialized `data.command`), so a Rust worker can
  run PHP-dispatched jobs and the PHP worker can run Rust-dispatched ones.
  `REDIS_QUEUE_BLOCK_FOR` defaults to 5, as in PHP. A job whose PHP class has
  no Rust counterpart fails and is recorded in `failed_jobs` (PHP columns).
  Iterate the switch as before: stop one side's workers first and let the
  in-flight jobs finish.
