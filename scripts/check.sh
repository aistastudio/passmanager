#!/bin/sh
# Запускать с DATABASE_URL отдельной тестовой БД PostgreSQL.
set -eu
cd "$(dirname "$0")/.."
: "${DATABASE_URL:?Укажите отдельную тестовую базу PostgreSQL в DATABASE_URL}"
pnpm build
pnpm --dir admin build
pnpm build:web
pnpm exec vitest run --maxWorkers="${VITEST_MAX_WORKERS:-4}"
node --test scripts/check-browser-extension.mjs scripts/check-preview-release.mjs
if [ "$(uname -s)" = Darwin ]; then
    # Только временные программные ключи. Без диалогов Touch ID и доступа к личным базам.
    mkdir -p src-tauri/target/tests
    xcrun swiftc -parse-as-library -O -module-cache-path src-tauri/target/tests/module-cache \
        src-tauri/native/TouchID.swift src-tauri/native/TouchIDTests.swift -o src-tauri/target/tests/touch-id
    src-tauri/target/tests/touch-id
    echo "Touch ID: Swift tests passed"
fi
cargo test --locked --manifest-path sync-protocol/Cargo.toml
WEB_TEST_DIST="$PWD/web/dist" ADMIN_TEST_DIST="$PWD/admin/dist" cargo test --locked --manifest-path server/Cargo.toml -- --include-ignored
cargo test --locked --manifest-path src-tauri/Cargo.toml
