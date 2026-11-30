#!/bin/bash
# Lays out the Linux app directory under crates/veld-desktop/target/bundle/veld-native/
# and writes the AppArmor profile an installer would place next to it.
# CI runs this on ubuntu-24.04 and then the app's --selftest (ci.yml, desktop-native).
#
# On Linux there are no per-helper bundles: CEF re-executes the helper binary
# (`veld-native-helper`, which platform/linux.rs hands to CEF as
# browser_subprocess_path) and finds its resources next to the main executable, so
# the layout is one flat directory.
#
# Usage: bundle-linux.sh [debug|release]
#   CEF_PATH         where cef-dll-sys keeps (or should download) the CEF
#                    distribution: either the distribution itself (a directory
#                    holding libcef.so) or a cache root that contains
#                    <version>/cef_linux_<arch>/libcef.so. Skips the 145 MB
#                    download when the distribution is already there.
#   VELD_INSTALL_DIR the absolute directory the bundle will be installed to, which
#                    the AppArmor profile is attached to. Defaults to the bundle
#                    directory in target/, which is what CI and local runs need.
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

# The distribution: CEF_PATH when it holds one, else wherever cef-dll-sys unpacked
# it inside target/.
CEF_LIB=""
if [ -n "${CEF_PATH:-}" ] && [ -d "$CEF_PATH" ]; then
  CEF_LIB="$(find "$CEF_PATH" -maxdepth 4 -name libcef.so 2>/dev/null | head -1 || true)"
fi
if [ -z "$CEF_LIB" ]; then
  CEF_LIB="$(ls "$TARGET"/build/cef-dll-sys-*/out/cef_linux_*/libcef.so 2>/dev/null | head -1 || true)"
fi
if [ -z "$CEF_LIB" ] || [ ! -f "$CEF_LIB" ]; then
  echo "cannot find libcef.so (set CEF_PATH)" >&2
  exit 1
fi
CEF_DIR="$(dirname "$CEF_LIB")"

rm -rf "$OUT"
mkdir -p "$OUT"
cp "$TARGET/veld-desktop" "$OUT/veld-native"
cp "$TARGET/veld-desktop-helper" "$OUT/veld-native-helper"
# Everything the CEF distribution ships next to its library: the .so files, the
# .pak resources, icudtl.dat, the V8 snapshots, locales/.
cp -R "$CEF_DIR"/. "$OUT/"
# Both binaries link libcef.so, which now sits beside them, but the dynamic loader
# does not look in an executable's own directory unless told to. cargo's own
# LD_LIBRARY_PATH only covers `cargo run` and `cargo test`.
if ! command -v patchelf >/dev/null; then
  echo "patchelf is required to make the bundle relocatable (apt install patchelf)" >&2
  exit 1
fi
patchelf --set-rpath '$ORIGIN' "$OUT/veld-native" "$OUT/veld-native-helper"
# The Chromium sandbox stays ON, through unprivileged user namespaces, so the
# setuid chrome-sandbox helper is not wanted (a build script could not give it
# root anyway) and the binary must not be left behind to be picked instead.
rm -f "$OUT/chrome-sandbox"

# Ubuntu 23.10+ sets kernel.apparmor_restrict_unprivileged_userns=1, which denies
# user namespaces to every unconfined program that is not allowed by a profile. An
# installer places this file at /etc/apparmor.d/veld-desktop-native and loads it
# (`sudo apparmor_parser -r`). The profile is unconfined apart from granting
# `userns`, so it widens nothing but that. The attachment covers the browser
# process and the helper: CEF's zygote and renderers are the helper binary.
INSTALL_DIR="${VELD_INSTALL_DIR:-$OUT}"
cat > "$HERE/target/bundle/veld-desktop-native.apparmor" <<PROFILE
# Lets Veld Native's Chromium sandbox create unprivileged user namespaces.
# Install as /etc/apparmor.d/veld-desktop-native, then:
#   sudo apparmor_parser -r /etc/apparmor.d/veld-desktop-native
abi <abi/4.0>,
include <tunables/global>

profile veld-desktop-native $INSTALL_DIR/{veld-native,veld-native-helper} flags=(unconfined) {
  userns,

  # Site-specific additions.
  include if exists <local/veld-desktop-native>
}
PROFILE
echo "BUNDLE OK: $OUT"
echo "APPARMOR PROFILE: $HERE/target/bundle/veld-desktop-native.apparmor"
