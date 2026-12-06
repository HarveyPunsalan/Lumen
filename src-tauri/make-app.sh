#!/bin/zsh
# Wraps the debug binary in a minimal .app so macOS has a bundle identity for
# Screen Recording permission. Ad-hoc signed; rebuilds change the signature.
set -euo pipefail
cd "$(dirname "$0")"

cargo build

APP="Lumen.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp target/debug/lumen "$APP/Contents/MacOS/lumen"
cp Info.plist "$APP/Contents/Info.plist"

PLIST="$APP/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Add :CFBundleExecutable string lumen" "$PLIST"
/usr/libexec/PlistBuddy -c "Add :CFBundleIdentifier string cloud.lumen.app" "$PLIST"
/usr/libexec/PlistBuddy -c "Add :CFBundleName string Lumen" "$PLIST"
/usr/libexec/PlistBuddy -c "Add :CFBundleDisplayName string Lumen" "$PLIST"
/usr/libexec/PlistBuddy -c "Add :CFBundlePackageType string APPL" "$PLIST"
/usr/libexec/PlistBuddy -c "Add :CFBundleShortVersionString string 0.1.0" "$PLIST"
/usr/libexec/PlistBuddy -c "Add :CFBundleVersion string 1" "$PLIST"
/usr/libexec/PlistBuddy -c "Add :LSMinimumSystemVersion string 13.0" "$PLIST"
/usr/libexec/PlistBuddy -c "Add :NSHighResolutionCapable bool true" "$PLIST"

codesign --force --sign - "$APP"
echo "Built src-tauri/$APP"
