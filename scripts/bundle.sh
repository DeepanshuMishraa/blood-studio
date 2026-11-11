#!/bin/sh
# Builds Cue.app (release) with the capture helper and assets inside.
set -e
cd "$(dirname "$0")/.."
cargo build --release
APP=target/Cue.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/cue "$APP/Contents/MacOS/cue"
cp target/release/cue-helper "$APP/Contents/MacOS/cue-helper"
cp -R assets "$APP/Contents/Resources/assets"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Cue</string>
<key>CFBundleIdentifier</key><string>dev.dipxsy.cue</string>
<key>CFBundleExecutable</key><string>cue</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>LSMinimumSystemVersion</key><string>15.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSCameraUsageDescription</key><string>Cue records your camera next to your screen, and reads the screen of an iPhone connected by cable.</string>
<key>NSMicrophoneUsageDescription</key><string>Cue records your microphone with your screen.</string>
<key>NSScreenCaptureUsageDescription</key><string>Cue captures your screen.</string>
</dict></plist>
PLIST

# Sign with a stable identity so macOS keeps Screen Recording/Camera/Mic grants across rebuilds.
# Ad-hoc signatures change every build, which makes TCC ask again. Override with CUE_SIGN_IDENTITY.
IDENTITY="${CUE_SIGN_IDENTITY:-$(security find-identity -v -p codesigning | awk -F'"' '/"/{print $2; exit}')}"
if [ -z "$IDENTITY" ]; then
  echo "error: no code signing identity found; permissions would reset on every build." >&2
  echo "Create one in Xcode (Settings > Accounts > Manage Certificates) or set CUE_SIGN_IDENTITY." >&2
  exit 1
fi
# Screen Recording permission is granted to Cue. Give its capture helper the same code
# identity so ScreenCaptureKit requests inherit the grant instead of prompting for a second app.
codesign --force --timestamp=none --identifier dev.dipxsy.cue --sign "$IDENTITY" "$APP/Contents/MacOS/cue-helper"
codesign --force --timestamp=none --identifier dev.dipxsy.cue --sign "$IDENTITY" "$APP"
codesign --verify --strict "$APP"
echo "Built $APP signed by \"$IDENTITY\" (needs ffmpeg: brew install ffmpeg)"
