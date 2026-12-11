#!/usr/bin/env bash
# Builds BetterRGB on Linux (and macOS, untested).
#
#   scripts/build.sh            portable folder + .tar.gz in dist/
#   scripts/build.sh --bundle   also a .deb installer via the Tauri bundler
#   scripts/build.sh --test     run tests and validate every preset first
#
# Needs: Rust (stable), Node 20+, and on Linux the WebKitGTK dev packages (see docs/SETUP.md).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
BUNDLE=0 TEST=0
for a in "$@"; do
  case "$a" in
    --bundle) BUNDLE=1 ;;
    --test) TEST=1 ;;
    -h|--help) sed -n 2,9p "$0"; exit 0 ;;
    *) echo "unknown option: $a" >&2; exit 2 ;;
  esac
done
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"

if [ "$TEST" = 1 ]; then
  echo "==> tests"
  cargo test --release
  cargo run --release -q -p betterrgb-cli -- validate-preset --all presets
fi

echo "==> UI frontend"
(cd apps/betterrgb-ui && { [ -d node_modules ] || npm ci --no-audit --no-fund; } && npm run build)

echo "==> daemon and CLI"
cargo build --release -p betterrgb-daemon -p betterrgb-cli

echo "==> UI shell"
cargo build --release -p betterrgb-ui --features custom-protocol

OUT="dist/betterrgb-$VERSION-$TRIPLE"
rm -rf "$OUT" && mkdir -p "$OUT"
cp "$TARGET_DIR/release/betterrgb-daemon" "$TARGET_DIR/release/betterrgb-ui" "$TARGET_DIR/release/betterrgb-cli" "$OUT/"
cp -r presets "$OUT/presets"
cp README.md PRESET_AUTHORING.md LICENSE "$OUT/" 2>/dev/null || true
tar -C dist -czf "$OUT.tar.gz" "$(basename "$OUT")"
echo "portable build: $OUT.tar.gz"

if [ "$BUNDLE" = 1 ]; then
  echo "==> installer (.deb)"
  BIN=apps/betterrgb-ui/src-tauri/binaries
  mkdir -p "$BIN"
  cp "$TARGET_DIR/release/betterrgb-daemon" "$BIN/betterrgb-daemon-$TRIPLE"
  cp "$TARGET_DIR/release/betterrgb-cli" "$BIN/betterrgb-cli-$TRIPLE"
  (cd apps/betterrgb-ui && npx tauri build --bundles deb --config src-tauri/tauri.bundle.conf.json)
  find "$TARGET_DIR/release/bundle" -name '*.deb' -exec cp {} dist/ \;
  ls dist/*.deb
fi
