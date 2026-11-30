#!/bin/bash
# Builds and ad-hoc signs "Veld Native.app" under crates/veld-desktop/target/bundle/.
# Never launches anything.
#
# Why not cef-rs's `bundle-cef-app`: it needs a cargo-metadata workspace layout
# and gives every helper the same bundle id. macOS wants each helper role to have
# its own id (the GPU helper in particular is matched by it), so this lays the
# bundle out directly.
#
# Usage: bundle-macos.sh [debug|release]
#   CEF_PATH   a directory holding "Chromium Embedded Framework.framework", to
#              skip the 145 MB download cef-dll-sys would otherwise make.
#   VELD_NATIVE_REGISTER_SCHEME=1
#              declare the `veld://` URL scheme in the app's Info.plist. Off by
#              default: see the comment where it is applied.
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

NAME="Veld Native"
ID="dev.veld.desktop.native"
APP="$HERE/target/bundle/$NAME.app"

# The version the rest of the repo ships, from the workspace root.
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$HERE/../../Cargo.toml" | head -1)"
VERSION="${VERSION:-0.0.0}"

# The framework: CEF_PATH when given, else wherever cef-dll-sys unpacked it.
if [ -n "${CEF_PATH:-}" ] && [ -d "$CEF_PATH/Chromium Embedded Framework.framework" ]; then
  CEF_FW="$CEF_PATH/Chromium Embedded Framework.framework"
else
  CEF_FW="$(ls -d "$TARGET"/build/cef-dll-sys-*/out/cef_macos_*/"Chromium Embedded Framework.framework" 2>/dev/null | head -1)"
fi
if [ -z "$CEF_FW" ] || [ ! -d "$CEF_FW" ]; then
  echo "cannot find Chromium Embedded Framework.framework (set CEF_PATH)" >&2
  exit 1
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Frameworks"

write_plist() { # path exec bundle-id ui_element(0|1) [icon-file]
  local ui="" icon=""
  if [ "$4" = 1 ]; then ui='<key>LSUIElement</key><string>1</string>'; fi
  if [ -n "${5:-}" ]; then icon="<key>CFBundleIconFile</key><string>$5</string>"; fi
  cat > "$1" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleDevelopmentRegion</key><string>English</string>
<key>CFBundleExecutable</key><string>$2</string>
<key>CFBundleIdentifier</key><string>$3</string>
<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
<key>CFBundleName</key><string>$2</string>
<key>CFBundleDisplayName</key><string>$2</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleSignature</key><string>????</string>
<key>CFBundleVersion</key><string>$VERSION</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
$icon
<key>LSEnvironment</key><dict><key>MallocNanoZone</key><string>0</string></dict>
<key>LSFileQuarantineEnabled</key><true/>
<key>LSMinimumSystemVersion</key><string>11.0</string>
$ui
<key>NSSupportsAutomaticGraphicsSwitching</key><true/>
<key>NSHighResolutionCapable</key><true/>
<key>NSCameraUsageDescription</key><string>$2</string>
<key>NSMicrophoneUsageDescription</key><string>$2</string>
</dict></plist>
PL
  plutil -lint "$1" >/dev/null
}

# The app icon, when sips and iconutil can make one from the Electron shell's PNG.
ICON=""
ICON_PNG="$HERE/../../desktop/assets/icon.png"
if [ -f "$ICON_PNG" ] && command -v iconutil >/dev/null && command -v sips >/dev/null; then
  SET="$(mktemp -d)/icon.iconset"
  mkdir -p "$SET"
  for s in 16 32 128 256 512; do
    sips -z $s $s "$ICON_PNG" --out "$SET/icon_${s}x${s}.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) "$ICON_PNG" --out "$SET/icon_${s}x${s}@2x.png" >/dev/null
  done
  if iconutil -c icns "$SET" -o "$APP/Contents/Resources/icon.icns" 2>/dev/null; then ICON="icon"; fi
fi

cp "$TARGET/veld-desktop" "$APP/Contents/MacOS/$NAME"
write_plist "$APP/Contents/Info.plist" "$NAME" "$ID" 0 "$ICON"

# The `veld://` scheme, **only when asked for** (VELD_NATIVE_REGISTER_SCHEME=1),
# which is for a bundle that is going to be installed as the app. The scheme is
# the installed Electron app's today, and LaunchServices gives it to whichever
# bundle registered last: a development bundle that carries it would take every
# session link away from the app the user actually runs. The key is a property of
# the bundle's Info.plist, so a `cargo run` (no bundle) can never register it, and
# the app's handling of the links needs no registration to be testable.
if [ "${VELD_NATIVE_REGISTER_SCHEME:-0}" = 1 ]; then
  /usr/libexec/PlistBuddy \
    -c "Add :CFBundleURLTypes array" \
    -c "Add :CFBundleURLTypes:0 dict" \
    -c "Add :CFBundleURLTypes:0:CFBundleURLName string $ID" \
    -c "Add :CFBundleURLTypes:0:CFBundleURLSchemes array" \
    -c "Add :CFBundleURLTypes:0:CFBundleURLSchemes:0 string veld" \
    "$APP/Contents/Info.plist"
  plutil -lint "$APP/Contents/Info.plist" >/dev/null
fi

cp -R "$CEF_FW" "$APP/Contents/Frameworks/"

make_helper() { # name-suffix id-suffix
  local H="$NAME Helper$1"
  local HAPP="$APP/Contents/Frameworks/$H.app"
  mkdir -p "$HAPP/Contents/MacOS" "$HAPP/Contents/Resources"
  cp "$TARGET/veld-desktop-helper" "$HAPP/Contents/MacOS/$H"
  write_plist "$HAPP/Contents/Info.plist" "$H" "$ID.helper$2" 1
}
make_helper ""            ""
make_helper " (GPU)"      ".gpu"
make_helper " (Renderer)" ".renderer"
make_helper " (Plugin)"   ".plugin"
make_helper " (Alerts)"   ".alerts"

# Sign inside-out: framework, helpers, then the app around them. Ad-hoc only;
# the Developer ID signature is release CI's, as for the Electron app.
codesign --force --sign - "$APP/Contents/Frameworks/Chromium Embedded Framework.framework"
for h in "$APP"/Contents/Frameworks/*Helper*.app; do codesign --force --sign - "$h"; done
codesign --force --deep --sign - "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"
echo "BUNDLE OK: $APP"
