# axum-server

基于 **axum + tokio** 的全异步 Rust API 服务脚手架，由一个 FastAPI 脚手架移植而来。
采用 `controller -> service -> database` 分层架构，内置 AES-256-GCM 加密密钥、
JWT 认证 + Redis 令牌黑名单、限流、后台任务、MySQL，以及可选的 etcd。

[English](README.md) | 中文

## 特性

- **全异步**：axum 0.7 处理器、`sqlx` MySQL 连接池、`redis` `ConnectionManager`；
  CPU 密集的 bcrypt 放在 `spawn_blocking` 上执行，不阻塞事件循环。
- **分环境配置**：`.env.dev` / `.env.testing` / `.env.prod`，由 `USE_CONFIG`
  选择。生产环境默认 `pool=20`、`mock_auth=false`。
- **密钥加密存储**：`JWT_SECRET` 和 `DATABASE_PASS` 为 AES-256-GCM 加密的十六进制
  字符串（密钥 = `CONFIG_PASS` 的 SHA-256）。与原 Python 版 `AesGcm` 字节级兼容。
- **JWT 认证**：HS256，7 天有效期，基于 Redis 的黑名单（登出 / 刷新会吊销旧令牌）。
  黑名单键为 `token_blacklist:<sha256(token)>`，原始 JWT 不会写入 Redis 键空间。
- **限流**：Redis 固定窗口（原子 INCR+EXPIRE Lua 脚本）+ 内存滑动窗口兜底
  （上限 1 万个桶）；支持可信代理跳数的 `X-Forwarded-For` 解析。
- **Redis 多拓扑**：`standalone` | `sentinel` | `cluster`。
- **真实 MySQL 持久化**：用户服务使用参数化 `sqlx` 查询；迁移脚本编译期嵌入，
  启动时自动应用。
- **后台任务**：`TaskManager` + `CancellationToken`，支持 Ctrl-C / SIGTERM
  优雅停机（容器发送的是 SIGTERM）。IO 任务（`start`）与 CPU 密集任务
  （`start_blocking`）入口分离，避免重计算挤占服务请求的异步 worker 线程。
- **可选组件**：etcd（`--features etcd`）、图形验证码（`--features captcha`）。
- **统一错误**：`{"detail": "..."}` JSON 响应，与 FastAPI 的 `HTTPException` 一致。

## 目录结构

    src/
      main.rs            精简二进制：启动编排 + encrypt CLI
      lib.rs             库根（让 tests 能 use axum_server::*）
      app.rs             AppState、路由、CORS、启动逻辑
      config/            基于环境变量的 Config
      controller/        路由：mock / auth / users
      service/           业务逻辑：auth_service、user_service
      database/          sqlx 连接池辅助 + 迁移执行器
      utils/             加密、jwt、bcrypt、redis、限流、日志、etcd
      thread_task/       异步后台 TaskManager
    migrations/          sqlx 迁移（users 表）
    tests/
      api.rs             HTTP 集成测试（无需外部基建）
      user_db.rs         DB 集成测试（依赖 TEST_DATABASE_URL 才运行）
    .github/workflows/   CI：build + test + clippy，含 MySQL 服务容器

## 路由（前缀 `/api`）

| 方法 | 路径 | 认证 | 说明 |
|---|---|---|---|
| GET | `/api/mock/hello` | - | 健康检查 / hello |
| POST | `/api/auth/login` | - | 登录（mock admin）-> bearer 令牌 |
| POST | `/api/auth/refresh` | - | 刷新令牌（吊销旧令牌）|
| POST | `/api/auth/logout` | Bearer | 吊销令牌 |
| POST | `/api/users/users` | Bearer | 创建用户 |
| GET | `/api/users/users/:id` | Bearer | 获取用户 |
| PUT | `/api/users/users/:id` | Bearer | 更新用户 |
| DELETE | `/api/users/users/:id` | Bearer | 删除用户 |

mock 登录（仅 dev/testing）：`admin` / `admin123`。

## 配置

复制 `.env.example` 并填写。`.env` 中的 `USE_CONFIG` 决定加载哪个环境文件：
`development` -> `.env.dev`，`testing` -> `.env.testing`，`production` ->
`.env.prod`。所有变量（含三种 Redis 模式 standalone / sentinel / cluster）见
`.env.example`。sentinel 模式下 `REDIS_PASSWORD` 与 `REDIS_SENTINEL_PASSWORD`
是分开的：前者认证数据主库，后者认证哨兵本身。

### 加密

密钥以加密形式存储。用内置 CLI 生成：

    cargo run -- encrypt <CONFIG_PASS> <明文>

把打印出的十六进制填入 `JWT_SECRET` / `DATABASE_PASS`。启动时应用从环境变量读取
`CONFIG_PASS`，缺失则交互式提示输入。

## 本地运行

    # 1. 准备环境文件和加密密钥
    cp .env.example .env            # 设置 USE_CONFIG + CONFIG_PASS
    cargo run -- encrypt mypass 'my-db-password'            # -> DATABASE_PASS
    cargo run -- encrypt mypass "$(openssl rand -hex 32)"   # -> JWT_SECRET
    # 在 .env.dev 填入 DATABASE_* / JWT_SECRET / REDIS_URL ...

    # 2. 运行（用户接口需要可连接的 MySQL）
    CONFIG_PASS=mypass cargo run

服务监听 `SERVER_HOST:SERVER_PORT`（默认 `0.0.0.0:7788`）。DB 可达时启动会自动
执行迁移。

## 用 Docker 运行

一键拉起 MySQL + Redis + 应用：

    ./scripts/gen-secrets.sh        # 加密密钥并写入 compose 用的 .env
    docker compose up --build

## 测试

    cargo test

- **单元测试**（11 个）：AES-GCM 往返 / 错误密码 / 坏十六进制，邮箱校验，
  JWT 签发-验签 / 篡改 / 过期，限流的 `X-Forwarded-For` 可信跳数解析。
- **HTTP 集成测试**（`tests/api.rs`，4 个）：hello、未授权 401、mock-admin 登录、
  错误凭据 401 —— 全部通过 `app::test_state` 实现，无需外部基建。
- **DB 集成测试**（`tests/user_db.rs`）：完整的用户 CRUD 往返。未设置
  `TEST_DATABASE_URL` 时跳过，因此默认运行仍无需基建：

      TEST_DATABASE_URL=mysql://root:rootpass@127.0.0.1:3306/test_db \
        cargo test --test user_db

CI（`.github/workflows/ci.yml`）针对一个 MySQL 服务容器运行 build + test +
clippy，并注入 `TEST_DATABASE_URL`，使 DB 测试在 CI 中实际执行。

## 后台任务

`TaskManager` 运行具名后台任务，每个任务有自己的 `CancellationToken`（根 token
的子 token，因此 `stop_all` 能级联取消全部）。有两个入口，选对很重要，因为 tokio
是协作式调度——任务只在 `.await` 处才让出 worker 线程。

- **`start`** —— 用于 IO 密集 / 异步工作。闭包返回一个 future，跑在异步 worker
  线程池上（即服务 HTTP 请求的那个池）。凡是会 `.await` 的都用它：定时器、网络、
  数据库、Redis。

- **`start_blocking`** —— 用于不 `.await` 的 CPU 密集计算。闭包是同步的，跑在
  tokio 专用的 blocking 线程池上，与异步 worker 物理隔离。若改用 `start` 跑这类
  活，会在整个计算期间钉住一个 worker 线程，拖垮请求延迟
  （见 `tests::blocking_task_does_not_stall_io_tasks`）。

```rust
// IO 密集：异步闭包，跑在 worker 池。
tm.start("ticker", "Ticker", |token| async move {
    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(1)) => { /* ... */ }
        }
    }
}).await;

// CPU 密集：同步闭包，跑在 blocking 池。
tm.start_blocking("cpu", "CPU hog", |token| {
    while !token.is_cancelled() {
        do_a_chunk();   // 分块计算，块间检查 token
    }
}).await;
```

**协作式取消。** blocking 任务无法被抢占或强制取消：`CancellationToken` 只能让它
在下一个检查点退出。因此 `start_blocking` 的闭包必须周期性查 `token.is_cancelled()`
并尽快返回——否则 `stop` / `stop_all` 会一直阻塞到它自己跑完。用 `start` 启动的 IO
任务则在 `.await` 点干净取消。

## 安全说明

- 令牌吊销（黑名单）检查依赖 Redis。Redis 不可用时该检查被跳过，一个尚未到期但已
  吊销的令牌会被接受直到自然过期 —— 这是刻意的「可用性优先于严格吊销」权衡。若需
  fail-closed 部署，在 `auth_service::verify_token` 中当
  `state.redis.available()` 为 false 时直接拒绝即可。
- 密钥静态加密（AES-256-GCM），绝不记录日志或返回给客户端。
- 所有 SQL 均参数化（`.bind(...)`）；唯一拼进查询的 `format!` 是编译期常量列名，
  不含任何用户输入。

## 可选特性

    cargo build --features etcd      # 启用 etcd 客户端
    cargo build --features captcha   # 启用图形验证码