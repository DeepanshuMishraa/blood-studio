#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
if [ "$(uname -s)" != Darwin ]; then
    echo "Blood Studio.app must be built on macOS." >&2
    exit 1
fi

identity="${BLOOD_STUDIO_SIGN_IDENTITY:-${CUE_SIGN_IDENTITY:-}}"
case "${1:-}" in
    --preview)
        output=dist
        # A local test build does not require an Apple developer certificate.
        identity=${identity:--}
        ;;
    "")
        output=target
        if [ -z "$identity" ]; then
            identity=$(security find-identity -v -p codesigning | awk -F'"' '/"/{print $2; exit}')
        fi
        if [ -z "$identity" ]; then
            echo "No signing identity found. Use ./setup.sh for a local preview or set BLOOD_STUDIO_SIGN_IDENTITY." >&2
            exit 1
        fi
        ;;
    *) echo "Usage: scripts/bundle-blood.sh [--preview]" >&2; exit 1 ;;
esac

mkdir -p "$output"
stage=$(mktemp -d "$PWD/$output/.studio.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/Blood Studio.app"
bin="$app/Contents/MacOS"
res="$app/Contents/Resources"
icons="$stage/Studio.iconset"
mkdir -p "$bin" "$res" "$icons"
blood build app.main -o "$bin/blood-studio"
blood build helper.main -o "$bin/cue-helper"
strip -x "$bin/blood-studio" "$bin/cue-helper"
cp -R assets "$res/"
mkdir -p "$res/assets/thumbs"
sips -Z 160 assets/ui/wallpaper-*.jpg --out "$res/assets/thumbs" >/dev/null
source_icon="assets/app.icon/Assets/Curious Mascot Recording Icon.png"
for n in 16 32 128 256 512; do
    sips -z "$n" "$n" "$source_icon" --out "$icons/icon_${n}x${n}.png" >/dev/null
    double=$((n * 2))
    sips -z "$double" "$double" "$source_icon" --out "$icons/icon_${n}x${n}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$res/Studio.icns"

cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Blood Studio</string>
<key>CFBundleIdentifier</key><string>dev.dipxsy.cue</string>
<key>CFBundleExecutable</key><string>blood-studio</string>
<key>CFBundleIconFile</key><string>Studio.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>LSMinimumSystemVersion</key><string>15.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSCameraUsageDescription</key><string>Blood Studio records your camera next to your screen and reads the screen of an iPhone connected by cable.</string>
<key>NSMicrophoneUsageDescription</key><string>Blood Studio records your microphone with your screen.</string>
<key>NSScreenCaptureUsageDescription</key><string>Blood Studio captures your screen.</string>
<key>NSSpeechRecognitionUsageDescription</key><string>Blood Studio turns your microphone recording into captions on this Mac.</string>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --timestamp=none --identifier dev.dipxsy.cue --sign "$identity" "$bin/cue-helper"
codesign --force --timestamp=none --identifier dev.dipxsy.cue --sign "$identity" "$app"
codesign --verify --deep --strict "$app"
dest="$output/Blood Studio.app"
# Do not disturb a working preview until the replacement passes verification.
if [ -e "$dest" ]; then mv "$dest" "$stage/previous.app"; fi
if ! mv "$app" "$dest"; then
    if [ -e "$stage/previous.app" ]; then mv "$stage/previous.app" "$dest"; fi
    exit 1
fi
echo "Built $dest"
