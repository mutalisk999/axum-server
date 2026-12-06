# axum-server

A fully-async Rust API-server scaffold built with **axum + tokio**, a port of a
FastAPI scaffold. Layered `controller -> service -> database`, with AES-256-GCM
encrypted secrets, JWT auth + Redis token blacklist, rate limiting, background
tasks, MySQL, and optional etcd.

## Features

- **Async everywhere**: axum 0.7 handlers, `sqlx` MySQL pool, `redis`
  `ConnectionManager`; CPU-bound bcrypt runs on `spawn_blocking`.
- **Config by environment**: `.env.dev` / `.env.testing` / `.env.prod`,
  selected by `USE_CONFIG`. Production defaults to `pool=20`, `mock_auth=false`.
- **Encrypted secrets**: `JWT_SECRET` and `DATABASE_PASS` are AES-256-GCM
  encrypted hex (key = SHA-256 of `CONFIG_PASS`). Byte-compatible with the
  original Python `AesGcm`.
- **JWT auth**: HS256, 7-day tokens, Redis-backed blacklist (logout / refresh
  revoke the old token).
- **Rate limiting**: Redis fixed-window (atomic INCR+EXPIRE Lua), in-memory
  sliding-window fallback; trusted-proxy-hop aware `X-Forwarded-For` parsing.
- **Redis topologies**: `standalone` | `sentinel` | `cluster`.
- **Background tasks**: `TaskManager` + `CancellationToken`, graceful shutdown
  on Ctrl-C / SIGTERM.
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
    tests/api.rs         HTTP integration tests (infra-free)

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

15 tests: unit (AES-GCM, email, JWT, rate-limit XFF) + HTTP integration
(`tests/api.rs`, no DB/Redis needed - uses `app::test_state`).

## Optional features

    cargo build --features etcd      # enable the etcd client
    cargo build --features captcha   # enable image captcha
