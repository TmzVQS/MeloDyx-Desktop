#!/usr/bin/env bash
# Construit « MéloDyx.app » (Mac Apple Silicon) et le .zip à distribuer.
#   packaging/macos.sh            → dist/MeloDyx-Mac.zip
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
APP="dist/MéloDyx.app"

rustup target add aarch64-apple-darwin >/dev/null
cargo build --release --target aarch64-apple-darwin

rm -rf dist && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/aarch64-apple-darwin/release/melodyx "$APP/Contents/MacOS/melodyx"
cp assets/icon.icns "$APP/Contents/Resources/icon.icns"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>MéloDyx</string>
    <key>CFBundleDisplayName</key><string>MéloDyx</string>
    <key>CFBundleIdentifier</key><string>io.github.tmzvqs.melodyx.bureau</string>
    <key>CFBundleExecutable</key><string>melodyx</string>
    <key>CFBundleIconFile</key><string>icon.icns</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>${VERSION}</string>
    <key>CFBundleVersion</key><string>${VERSION}</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSLocalNetworkUsageDescription</key><string>MéloDyx se synchronise avec ton téléphone sur le Wi-Fi de la maison.</string>
    <key>NSBonjourServices</key><array><string>_melodyx._tcp</string></array>
</dict>
</plist>
PLIST
codesign --force --deep --sign - "$APP"
ditto -c -k --sequesterRsrc --keepParent "$APP" "dist/MeloDyx-Mac.zip"
echo "dist/MeloDyx-Mac.zip ($(du -h dist/MeloDyx-Mac.zip | cut -f1))"
