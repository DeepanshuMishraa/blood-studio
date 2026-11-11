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
cp -R assets "$APP/Contents/Resources/assets"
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
<key>NSCameraUsageDescription</key><string>Rec records your camera next to your screen, and reads the screen of an iPhone connected by cable.</string>
<key>NSMicrophoneUsageDescription</key><string>Rec records your microphone with your screen.</string>
<key>NSScreenCaptureUsageDescription</key><string>Rec captures your screen.</string>
</dict></plist>
PLIST

# Sign with a stable identity so macOS keeps Screen Recording/Camera/Mic grants across rebuilds.
# Ad-hoc signatures change every build, which makes TCC ask again. Override with REC_SIGN_IDENTITY.
IDENTITY="${REC_SIGN_IDENTITY:-$(security find-identity -v -p codesigning | awk -F'"' '/"/{print $2; exit}')}"
if [ -z "$IDENTITY" ]; then
  echo "error: no code signing identity found; permissions would reset on every build." >&2
  echo "Create one in Xcode (Settings > Accounts > Manage Certificates) or set REC_SIGN_IDENTITY." >&2
  exit 1
fi
# Screen Recording permission is granted to Rec. Give its capture helper the same code
# identity so ScreenCaptureKit requests inherit the grant instead of prompting for a second app.
codesign --force --timestamp=none --identifier dev.dipxsy.rec --sign "$IDENTITY" "$APP/Contents/MacOS/rec-helper"
codesign --force --timestamp=none --identifier dev.dipxsy.rec --sign "$IDENTITY" "$APP"
codesign --verify --strict "$APP"
echo "Built $APP signed by \"$IDENTITY\" (needs ffmpeg: brew install ffmpeg)"
