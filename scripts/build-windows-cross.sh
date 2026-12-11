#!/usr/bin/env bash
# Cross-builds the Windows x64 version of BetterRGB on Linux with MinGW-w64 (no MSVC SDK needed).
#
#   scripts/build-windows-cross.sh            daemon, CLI and UI .exe files + portable .zip
#   scripts/build-windows-cross.sh --bundle   also the NSIS installer (needs makensis)
#
# Needs: rustup target add x86_64-pc-windows-gnu; apt install mingw-w64 nsis zip
# (with the posix thread model: update-alternatives --set x86_64-w64-mingw32-g{cc,++} ...-posix).
# Native Windows builds (scripts\build.ps1, MSVC) are the primary route; this is for building
# and testing from Linux.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
BUNDLE=0
[ "${1:-}" = "--bundle" ] && BUNDLE=1
TRIPLE=x86_64-pc-windows-gnu
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"

# Link the GCC/C++ runtimes statically so the .exe files need no MinGW DLLs. Luau (C++) asks for
# -lstdc++, which would pick libstdc++.dll.a; a folder holding only the static archive wins.
STATIC_DIR="$TARGET_DIR/mingw-static"
mkdir -p "$STATIC_DIR"
cp "$(x86_64-w64-mingw32-g++ -print-file-name=libstdc++.a)" "$STATIC_DIR/libstdc++.a"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-L native=$STATIC_DIR -C link-arg=-static -C link-arg=-static-libgcc -C link-arg=-static-libstdc++"

echo "==> UI frontend"
(cd apps/betterrgb-ui && { [ -d node_modules ] || npm ci --no-audit --no-fund; } && npm run build)

echo "==> daemon, CLI and UI for $TRIPLE"
cargo build --release --target $TRIPLE -p betterrgb-daemon -p betterrgb-cli
cargo build --release --target $TRIPLE -p betterrgb-ui --features custom-protocol

REL="$TARGET_DIR/$TRIPLE/release"
for exe in betterrgb-daemon betterrgb-cli betterrgb-ui; do
  dlls="$(x86_64-w64-mingw32-objdump -p "$REL/$exe.exe" | awk '/DLL Name/{print $3}' | grep -iE 'libstdc|libgcc|winpthread' || true)"
  if [ -n "$dlls" ]; then echo "error: $exe.exe still needs MinGW DLLs: $dlls" >&2; exit 1; fi
done

OUT="dist/windows/betterrgb-$VERSION-x86_64-windows"
rm -rf "$OUT" && mkdir -p "$OUT"
cp "$REL/betterrgb-daemon.exe" "$REL/betterrgb-ui.exe" "$REL/betterrgb-cli.exe" "$OUT/"
# GNU-target Tauri builds load WebView2 through this loader DLL (MSVC builds link it statically).
cp "$REL/WebView2Loader.dll" "$OUT/"
cp -r presets "$OUT/presets"
cp README.md PRESET_AUTHORING.md LICENSE "$OUT/"
(cd dist/windows && rm -f "$(basename "$OUT").zip" && zip -qr "$(basename "$OUT").zip" "$(basename "$OUT")")
echo "portable build: $OUT.zip"

if [ "$BUNDLE" = 1 ]; then
  echo "==> NSIS installer"
  BIN=apps/betterrgb-ui/src-tauri/binaries
  mkdir -p "$BIN"
  cp "$REL/betterrgb-daemon.exe" "$BIN/betterrgb-daemon-$TRIPLE.exe"
  cp "$REL/betterrgb-cli.exe" "$BIN/betterrgb-cli-$TRIPLE.exe"
  (cd apps/betterrgb-ui && npx tauri build --target $TRIPLE --bundles nsis --config src-tauri/tauri.bundle.conf.json)
  find "$REL/bundle/nsis" -name '*.exe' -exec cp {} dist/windows/ \;
  ls -la dist/windows/*.exe
fi
