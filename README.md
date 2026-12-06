# axum-server

A fully-async Rust API-server scaffold built with **axum + tokio**, a port of a
FastAPI scaffold. Layered `controller -> service -> database`, with AES-256-GCM
encrypted secrets, JWT auth + Redis token blacklist, rate limiting, background
tasks, MySQL, and optional etcd.

English | [简体中文](README_CN.md)

## Features

- **Async everywhere**: axum 0.7 handlers, `sqlx` MySQL pool, `redis`
  `ConnectionManager`; CPU-bound bcrypt runs on `spawn_blocking`.
- **Config by environment**: `.env.dev` / `.env.testing` / `.env.prod`,
  selected by `USE_CONFIG`. Production defaults to `pool=20`, `mock_auth=false`.
- **Encrypted secrets**: `JWT_SECRET` and `DATABASE_PASS` are AES-256-GCM
  encrypted hex (key = SHA-256 of `CONFIG_PASS`). Byte-compatible with the
  original Python `AesGcm`.
- **JWT auth**: HS256, 7-day tokens, Redis-backed blacklist (logout / refresh
  revoke the old token). Blacklist keys are `token_blacklist:<sha256(token)>`,
  so a raw JWT is never written into the Redis keyspace.
- **Rate limiting**: Redis fixed-window (atomic INCR+EXPIRE Lua), in-memory
  sliding-window fallback (bounded at 10k buckets); trusted-proxy-hop aware
  `X-Forwarded-For` parsing.
- **Redis topologies**: `standalone` | `sentinel` | `cluster`.
- **Real MySQL persistence**: the user service runs parameterized `sqlx`
  queries; migrations are embedded and applied at startup.
- **Background tasks**: `TaskManager` + `CancellationToken`, graceful shutdown
  on Ctrl-C / SIGTERM (containers send SIGTERM). Separate entry points for IO
  tasks (`start`) and CPU-bound tasks (`start_blocking`) keep heavy computation
  off the async worker threads that serve requests.
- **Optional**: etcd (`--features etcd`), image captcha (`--features captcha`).
- **Errors**: unified `{"detail": "..."}` JSON, matching FastAPI `HTTPException`.

## Layout

    src/
      main.rs            thin binary: startup wiring + encrypt CLI
      lib.rs             library root (so tests can use axum_server::*)
      app.rs             AppState, router, CORS, startup
      config/            env-driven Config
      controller/        routes: mock / auth / users
      service/           business logic: auth_service, user_service
      database/          sqlx pool helpers + migrations runner
      utils/             crypto, jwt, bcrypt, redis, rate_limit, logger, etcd
      thread_task/       async background TaskManager
    migrations/          sqlx migrations (users table)
    tests/
      api.rs             HTTP integration tests (infra-free)
      user_db.rs         DB integration test (gated on TEST_DATABASE_URL)
    .github/workflows/   CI: build + test + clippy, with a MySQL service

## Routes (prefix `/api`)

| Method | Path | Auth | Description |
|---|---|---|---|
| GET | `/api/mock/hello` | - | Health/hello |
| POST | `/api/auth/login` | - | Login (mock admin) -> bearer token |
| POST | `/api/auth/refresh` | - | Refresh token (revokes old) |
| POST | `/api/auth/logout` | Bearer | Revoke token |
| POST | `/api/users/users` | Bearer | Create user |
| GET | `/api/users/users/:id` | Bearer | Get user |
| PUT | `/api/users/users/:id` | Bearer | Update user |
| DELETE | `/api/users/users/:id` | Bearer | Delete user |

Mock login (dev/testing only): `admin` / `admin123`.

## Configuration

Copy `.env.example` and fill in. `USE_CONFIG` (in `.env`) picks the env file:
`development` -> `.env.dev`, `testing` -> `.env.testing`, `production` ->
`.env.prod`. See `.env.example` for every variable, including the three Redis
modes (standalone / sentinel / cluster). For sentinel, `REDIS_PASSWORD` and
`REDIS_SENTINEL_PASSWORD` are separate: the former authenticates to the data
master, the latter to the sentinels themselves.

### Encryption

Secrets are stored encrypted. Generate a value with the built-in CLI:

    cargo run -- encrypt <CONFIG_PASS> <plaintext>

Put the printed hex into `JWT_SECRET` / `DATABASE_PASS`. At startup the app
reads `CONFIG_PASS` from the environment, or prompts if absent.

## Run locally

    # 1. prepare env files and encrypted secrets
    cp .env.example .env            # set USE_CONFIG + CONFIG_PASS
    cargo run -- encrypt mypass 'my-db-password'            # -> DATABASE_PASS
    cargo run -- encrypt mypass "$(openssl rand -hex 32)"   # -> JWT_SECRET
    # fill .env.dev with DATABASE_* / JWT_SECRET / REDIS_URL ...

    # 2. run (needs a reachable MySQL for the user endpoints)
    CONFIG_PASS=mypass cargo run

The server listens on `SERVER_HOST:SERVER_PORT` (default `0.0.0.0:7788`).
Migrations run automatically at startup when the DB is reachable.

## Run with Docker

Brings up MySQL + Redis + the app:

    ./scripts/gen-secrets.sh        # encrypts secrets, writes .env for compose
    docker compose up --build

## Testing

    cargo test

- **Unit** (11): AES-GCM round-trip / wrong-password / bad-hex, email
  validation, JWT sign-verify / tamper / expiry, rate-limit `X-Forwarded-For`
  trusted-hop parsing.
- **HTTP integration** (`tests/api.rs`, 4): hello, unauthorized 401, mock-admin
  login, bad-credentials 401 — all infra-free via `app::test_state`.
- **DB integration** (`tests/user_db.rs`): full user CRUD round-trip. Skipped
  unless `TEST_DATABASE_URL` is set, so the default run stays infra-free:

      TEST_DATABASE_URL=mysql://root:rootpass@127.0.0.1:3306/test_db \
        cargo test --test user_db

CI (`.github/workflows/ci.yml`) runs build + test + clippy against a MySQL
service container, with `TEST_DATABASE_URL` wired so the DB test runs there.

## Background tasks

`TaskManager` runs named background tasks, each with its own
`CancellationToken` (a child of a root token, so `stop_all` cancels everything).
There are two entry points, and picking the right one matters because tokio is
cooperatively scheduled — a task only yields a worker thread at an `.await`.

- **`start`** — for IO-bound / async work. The closure returns a future and
  runs on the async worker-thread pool (the same pool that serves HTTP
  requests). Use it for anything that `.await`s: timers, network, DB, Redis.

- **`start_blocking`** — for CPU-bound work that computes without `.await`-ing.
  The closure is synchronous and runs on tokio's dedicated blocking thread
  pool, physically isolated from the async workers. Running such work via
  `start` instead would pin an async worker for the whole computation and
  degrade request latency (see `tests::blocking_task_does_not_stall_io_tasks`).

```rust
// IO-bound: async closure, runs on the worker pool.
tm.start("ticker", "Ticker", |token| async move {
    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(1)) => { /* ... */ }
        }
    }
}).await;

// CPU-bound: sync closure, runs on the blocking pool.
tm.start_blocking("cpu", "CPU hog", |token| {
    while !token.is_cancelled() {
        do_a_chunk();   // chunk the work; check the token between chunks
    }
}).await;
```

**Cooperative cancellation.** A blocking task cannot be preempted or
force-cancelled: `CancellationToken` only lets it exit at the next checkpoint.
So a `start_blocking` closure must poll `token.is_cancelled()` periodically and
return promptly — otherwise `stop` / `stop_all` will block until it finishes on
its own. IO tasks started with `start` cancel cleanly at their `.await` points.

## Security notes

- The token revocation (blacklist) check requires Redis. When Redis is
  unavailable the check is skipped and a still-unexpired but revoked token is
  accepted until natural expiry — a deliberate availability-over-strict-
  revocation tradeoff. For a fail-closed deployment, reject in
  `auth_service::verify_token` when `state.redis.available()` is false.
- Secrets are encrypted at rest (AES-256-GCM) and never logged or returned.
- All SQL is parameterized (`.bind(...)`); the only `format!` into a query is a
  compile-time constant column list, never user input.

## Optional features

    cargo build --features etcd      # enable the etcd client
    cargo build --features captcha   # enable image captcha