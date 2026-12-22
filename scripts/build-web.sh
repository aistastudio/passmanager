#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
PATH="$PWD/server/target/web-tools/bin:$PATH"
if ! command -v wasm-bindgen >/dev/null || [ "$(wasm-bindgen --version)" != "wasm-bindgen 0.2.114" ]; then
  echo 'Run cargo install wasm-bindgen-cli --version 0.2.114 --locked --root ./server/target/web-tools' >&2
  exit 1
fi
cargo build --manifest-path web/auth/Cargo.toml --locked --release --target wasm32-unknown-unknown --target-dir web/auth/target
wasm-bindgen --target web --out-dir web/generated --out-name auth web/auth/target/wasm32-unknown-unknown/release/passmanager_web_auth.wasm
pnpm exec tsc --project web/tsconfig.json
pnpm exec vite build web
