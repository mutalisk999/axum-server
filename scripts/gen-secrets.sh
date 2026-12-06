#!/usr/bin/env bash
# Generate AES-256-GCM encrypted DATABASE_PASS and JWT_SECRET for docker compose.
# Usage: ./scripts/gen-secrets.sh [db_plaintext] [jwt_plaintext]
set -euo pipefail
cd "$(dirname "$0")/.."

CONFIG_PASS="${CONFIG_PASS:-testpass}"
DB_PLAIN="${1:-rootpass}"
JWT_PLAIN="${2:-$(openssl rand -hex 32)}"

cargo build --release --bin axum-server
BIN=target/release/axum-server

DB_ENC="$("$BIN" encrypt "$CONFIG_PASS" "$DB_PLAIN")"
JWT_ENC="$("$BIN" encrypt "$CONFIG_PASS" "$JWT_PLAIN")"

cat > .env <<ENVEOF
CONFIG_PASS=$CONFIG_PASS
DATABASE_PASS=$DB_ENC
JWT_SECRET=$JWT_ENC
ENVEOF

echo "Wrote .env for docker compose (CONFIG_PASS=$CONFIG_PASS)."
echo "Now run:  docker compose up --build"
