#!/bin/sh
# Запускать с DATABASE_URL отдельной тестовой БД PostgreSQL.
set -eu
cd "$(dirname "$0")/.."
: "${DATABASE_URL:?Укажите отдельную тестовую базу PostgreSQL в DATABASE_URL}"
pnpm build
pnpm --dir admin build
pnpm build:web
pnpm test
cargo test --locked --manifest-path sync-protocol/Cargo.toml
WEB_TEST_DIST="$PWD/web/dist" ADMIN_TEST_DIST="$PWD/admin/dist" cargo test --locked --manifest-path server/Cargo.toml -- --include-ignored
cargo test --locked --manifest-path src-tauri/Cargo.toml
