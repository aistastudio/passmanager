#!/bin/sh
# Запуск из распакованного комплекта без зависимости от рабочего каталога.
set -eu
base="$(cd "$(dirname "$0")" && pwd)"
export WEB_STATIC_DIR="${WEB_STATIC_DIR:-$base/web/dist}"
export ADMIN_STATIC_DIR="${ADMIN_STATIC_DIR:-$base/admin/dist}"
exec "$base/passmanager-sync-server" "$@"
