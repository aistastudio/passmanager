#!/bin/sh
# Local builds on macOS. Keep the executable path stable for Native Messaging.
set -eu
cd "$(dirname "$0")/.."
platform=${1:-mac}
case "$platform" in
  mac|win|all) ;;
  *) echo "Usage: pnpm desktop:local [mac|win|all]" >&2; exit 2 ;;
esac

[ ! -L build ] || { echo "Expected a local build directory" >&2; exit 1; }
mkdir -p build
stage=$(mktemp -d build/.staging.XXXXXX)
# Keep the backup if a replacement was interrupted before it could be restored.
trap 'if [ ! -e "$stage/previous" ]; then rm -rf "$stage"; fi' EXIT
config='{"build":{"beforeBuildCommand":"pnpm build:local"}}'
export CARGO_TARGET_DIR="$PWD/src-tauri/target"

if [ "$platform" != win ]; then
  APPLE_SIGNING_IDENTITY=- pnpm tauri build --ci --bundles app --config "$config" -- --locked
  ditto "$CARGO_TARGET_DIR/release/bundle/macos/Passmanager.app" "$stage/Passmanager.app"
  codesign --verify --deep --strict "$stage/Passmanager.app"
fi

if [ "$platform" != mac ]; then
  target=x86_64-pc-windows-msvc
  export PATH="$(brew --prefix llvm)/bin:$(brew --prefix lld)/bin:$PATH"
  pnpm tauri build --ci --runner cargo-xwin --target "$target" --bundles nsis --config "$config" -- --locked
  version=$(node -p "require('./src-tauri/tauri.conf.json').version")
  cp "$CARGO_TARGET_DIR/$target/release/bundle/nsis/Passmanager_${version}_x64-setup.exe" "$stage/Passmanager-Setup.exe"
fi
ditto extension "$stage/extension"

# Only replace completed builds. Leave other platforms and unrelated files alone.
for item in "$stage"/*; do
  dest="build/${item##*/}"
  if [ -e "$dest" ] || [ -L "$dest" ]; then
    mv "$dest" "$stage/previous"
    if ! mv "$item" "$dest"; then
      mv "$stage/previous" "$dest"
      exit 1
    fi
    rm -rf "$stage/previous"
  else
    mv "$item" "$dest"
  fi
  echo "$PWD/$dest"
done
