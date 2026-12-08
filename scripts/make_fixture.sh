#!/usr/bin/env bash
# Собирает эталонную базу KeePassXC (KDBX 3.1) для интеграционных тестов.
#
#   scripts/make_fixture.sh
#
# Нужен keepassxc-cli (KeePassXC 2.8+). Пароль базы и записей — "test".
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/src-tauri/tests/fixtures/keepassxc31.kdbx"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

KEEPASSXC_CLI="${KEEPASSXC_CLI_OVERRIDE:-/Applications/KeePassXC.app/Contents/MacOS/keepassxc-cli}"
if [ ! -x "$KEEPASSXC_CLI" ]; then
  KEEPASSXC_CLI="$(command -v keepassxc-cli || true)"
fi
if [ -z "$KEEPASSXC_CLI" ] || [ ! -x "$KEEPASSXC_CLI" ]; then
  echo "keepassxc-cli не найден" >&2
  exit 1
fi

mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

printf 'Hello, attachments!\n' > "$WORK/hello.txt"
head -c 256 /dev/urandom > "$WORK/blob.bin"

printf 'test\ntest\n' | "$KEEPASSXC_CLI" db-create -p -q "$OUT"
printf 'test\n' | "$KEEPASSXC_CLI" mkdir -q "$OUT" Work
printf 'test\n' | "$KEEPASSXC_CLI" mkdir -q "$OUT" Personal

printf 'test\nhunter2\n' | "$KEEPASSXC_CLI" add -q -u octocat --url https://github.com --notes 'line one
line two' -p "$OUT" Work/GitHub
printf 'test\n' | "$KEEPASSXC_CLI" add -q -u someone -g -L 12 "$OUT" Work/Expired
printf 'test\nmoney\n' | "$KEEPASSXC_CLI" add -q -u client --url https://bank.example -p "$OUT" Personal/Bank
printf 'test\n' | "$KEEPASSXC_CLI" add -q -u anon --notes 'запись без пароля' "$OUT" Personal/NoPassword
printf 'test\ninbox-pass\n' | "$KEEPASSXC_CLI" add -q -u me -p "$OUT" Inbox

printf 'test\n' | "$KEEPASSXC_CLI" attachment-import -q "$OUT" Work/GitHub hello.txt "$WORK/hello.txt"
printf 'test\n' | "$KEEPASSXC_CLI" attachment-import -q "$OUT" Personal/Bank blob.bin "$WORK/blob.bin"

echo "created $OUT"
"$KEEPASSXC_CLI" --version
