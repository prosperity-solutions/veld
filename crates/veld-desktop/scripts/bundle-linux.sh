#!/bin/bash
# Lays out the Linux app directory under crates/veld-desktop/target/bundle/veld-native/.
# UNTESTED: written alongside the macOS bundler but never run on Linux.
#
# On Linux there are no per-helper bundles: CEF re-executes the helper binary
# (`veld-desktop-helper`, set as browser_subprocess_path) and finds its resources
# next to the main executable, so the layout is one flat directory.
#
# Usage: bundle-linux.sh [debug|release]
#   CEF_PATH   a directory holding libcef.so and its resources (the extracted
#              CEF distribution), to skip the download.
set -euo pipefail

PROFILE="${1:-debug}"
HERE="$(cd "$(dirname "$0")/.." && pwd)"
cd "$HERE"

if [ "$PROFILE" = release ]; then
  cargo build --release --bins
else
  cargo build --bins
fi
TARGET="$HERE/target/$PROFILE"
OUT="$HERE/target/bundle/veld-native"

CEF_DIR="${CEF_PATH:-}"
if [ -z "$CEF_DIR" ] || [ ! -f "$CEF_DIR/libcef.so" ]; then
  CEF_DIR="$(dirname "$(ls "$TARGET"/build/cef-dll-sys-*/out/cef_linux_*/libcef.so 2>/dev/null | head -1)")"
fi
if [ -z "$CEF_DIR" ] || [ ! -f "$CEF_DIR/libcef.so" ]; then
  echo "cannot find libcef.so (set CEF_PATH)" >&2
  exit 1
fi

rm -rf "$OUT"
mkdir -p "$OUT"
cp "$TARGET/veld-desktop" "$OUT/veld-native"
cp "$TARGET/veld-desktop-helper" "$OUT/veld-native-helper"
# Everything the CEF distribution ships next to its library: the .so files, the
# .pak resources, icudtl.dat, the V8 snapshots, locales/.
cp -R "$CEF_DIR"/. "$OUT/"
# chrome-sandbox needs setuid root to be used, which a build script cannot give;
# the app runs with --no-sandbox on Linux until packaging installs it properly.
rm -f "$OUT/chrome-sandbox"
echo "BUNDLE OK: $OUT"
