#!/bin/sh
# Builds Rec.app (release) with the capture helper and assets inside.
set -e
cd "$(dirname "$0")/.."
cargo build --release
APP=target/Rec.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/rec "$APP/Contents/MacOS/rec"
cp target/release/rec-helper "$APP/Contents/MacOS/rec-helper"
cp -R assets "$APP/Contents/MacOS/assets"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Rec</string>
<key>CFBundleIdentifier</key><string>dev.dipxsy.rec</string>
<key>CFBundleExecutable</key><string>rec</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>LSMinimumSystemVersion</key><string>15.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSCameraUsageDescription</key><string>Rec records your camera next to your screen.</string>
<key>NSMicrophoneUsageDescription</key><string>Rec records your microphone with your screen.</string>
<key>NSScreenCaptureUsageDescription</key><string>Rec captures your screen.</string>
</dict></plist>
PLIST
echo "Built $APP (needs ffmpeg: brew install ffmpeg)"
