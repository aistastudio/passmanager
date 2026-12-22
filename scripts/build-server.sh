#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
pnpm build:web
pnpm --dir admin build
# На macOS strip может повредить выравнивание LINKEDIT библиотек proc-macro.
CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP=none cargo build --locked --release --manifest-path server/Cargo.toml --target-dir server/target
bundle="$(mktemp -d server/target/passmanager-server.XXXXXX)"
mkdir "$bundle/web" "$bundle/admin"
cp -R web/dist "$bundle/web/"
cp -R admin/dist "$bundle/admin/"
cp server/target/release/passmanager-sync-server "$bundle/"
cp server/README.md "$bundle/"
cp scripts/start-server.sh "$bundle/start.sh"
chmod +x "$bundle/start.sh"
host="$(rustc -vV | sed -n 's/^host: //p')"
archive="server/target/passmanager-server-$host.tar.gz"
COPYFILE_DISABLE=1 tar -czf "$archive" -C "$bundle" .
echo "Сервер и сайт собраны в $bundle"
echo "Архив $archive"
