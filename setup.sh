#!/usr/bin/env bash
# Build a local preview and open it. Never copy the app into /Applications.
set -euo pipefail
cd "$(dirname "$0")"

die() { printf '%s\n' "$*" >&2; exit 1; }

os=$(uname -s)
arch=$(uname -m)
app="$PWD/dist/Blood Studio.app"
case "$os" in
    Darwin)
        if [[ $arch == x86_64 && $(sysctl -in sysctl.proc_translated 2>/dev/null) == 1 ]]; then
            exec /usr/bin/arch -arm64 /bin/bash ./setup.sh "$@"
        fi
        [[ $arch == arm64 ]] || die "The macOS build of Blood Studio requires Apple Silicon."
        macos=$(sw_vers -productVersion)
        [[ ${macos%%.*} -ge 15 ]] || die "Blood Studio requires macOS 15 or newer."
        export PATH="$PATH:/opt/homebrew/bin:/usr/local/bin"
        ;;
    Linux)
        [[ $arch != aarch64 ]] || arch=arm64
        export BLOOD_CC="${BLOOD_CC:-$PWD/scripts/linux-cc}"
        ;;
    *) die "Use macOS or Linux. For Windows see scripts/windows.md." ;;
esac

# Hash build inputs, including added and removed assets. A clean rerun can
# launch offline without fetching packages or regenerating the icon set.
version=$(awk -F'"' '/^[[:space:]]*toolchain:/ {print $2; exit}' workspace.blood)
[[ -n $version ]] || die "Missing toolchain version in workspace.blood."
stamp="$PWD/dist/.preview-$os-$arch"
fingerprint=$(
    {
        printf '%s\n' "${BLOOD_STUDIO_SIGN_IDENTITY:-${CUE_SIGN_IDENTITY:--}}" "${BLOOD_CC:-}"
        shasum -a 256 setup.sh workspace.blood package.lock scripts/bundle-blood.sh scripts/linux-cc
        find blood assets -type f -exec shasum -a 256 {} + | LC_ALL=C sort
    } | shasum -a 256 | cut -d' ' -f1
)

rebuilt=false
launch() {
    if [[ $os == Darwin ]]; then
        if [[ $# -gt 0 ]]; then
            exec open -n "$app" --args "$@"
        fi
        # A rebuilt bundle must launch new code even if an older preview is running.
        if [[ $rebuilt == true ]]; then exec open -n "$app"; fi
        exec open "$app"
    fi
    exec "$PWD/dist/blood-studio" "$@"
}

if [[ -f $stamp && $(cat "$stamp") == "$fingerprint" ]]; then
    if [[ $os == Darwin && -x "$app/Contents/MacOS/blood-studio" && -x "$app/Contents/MacOS/cue-helper" ]] &&
        codesign --verify --deep --strict "$app" 2>/dev/null; then
        launch "$@"
    elif [[ $os == Linux && -x dist/blood-studio && -x dist/cue-helper ]]; then
        launch "$@"
    fi
fi

if [[ $os == Darwin ]]; then
    if ! xcode-select -p >/dev/null 2>&1; then
        xcode-select --install || true
        die "Finish installing the Xcode Command Line Tools, then rerun ./setup.sh."
    fi
    sdk=${SDKROOT:-$(xcrun --sdk macosx --show-sdk-path)}
    cc=${BLOOD_CC:-$(xcrun --sdk macosx --find clang)}
    export SDKROOT="$sdk" BLOOD_CC="$cc"
    if ! "$cc" -std=c23 -fobjc-arc -x objective-c -fsyntax-only - <<<'#import <AppKit/AppKit.h>'; then
        die "Blood UI requires Xcode Command Line Tools 16.3 or newer."
    fi
    if ! command -v ffmpeg >/dev/null || ! command -v ffprobe >/dev/null; then
        if ! command -v brew >/dev/null || ! brew install ffmpeg; then
            echo "Continuing without video tools. Install FFmpeg and ffprobe for playback and export." >&2
        fi
    fi
fi

# Use the workspace's exact compiler without changing the user's default.
toolchain="$PWD/target/toolchains/blood-$version-$os-$arch"
export PATH="$toolchain:$HOME/.blood/toolchains/v$version:$PATH:$HOME/.blood/bin"

mkdir -p target/toolchains dist
stage=$(mktemp -d "$PWD/target/setup.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT

installed=$(blood --version 2>/dev/null || true)
if [[ $installed != "blood $version" && $installed != "blood $version "* ]]; then
    # Checksums from the pinned release's SHA256SUMS.txt.
    case "$version-$os-$arch" in
        0.0.22-Darwin-arm64) host='macos-arm64'; checksum=c25990eff1787df0a1be04a66173f5f46c32d0c9c90766ec3b28a70d6f17d5c4 ;;
        0.0.22-Linux-x86_64) host='linux-x86_64'; checksum=f2189452575967f00d754e8a9c67dc6a915f9d8e8110b65514dcf52547e20b7b ;;
        0.0.22-Linux-arm64) host='linux-arm64'; checksum=2a40114ff137097ea3910351f8859762712af567d5d4387ccf92ed15071da468 ;;
        *) die "Install Blood $version for $os $arch and rerun ./setup.sh." ;;
    esac
    echo "Fetching Blood $version for $host…"
    archive="blood-$version-$host.tar.gz"
    curl -fsSL --retry 3 "https://github.com/anomalyco/blood/releases/download/v$version/$archive" -o "$stage/$archive"
    (cd "$stage" && printf '%s  %s\n' "$checksum" "$archive" | shasum -a 256 -c -)
    mkdir "$stage/compiler"
    tar -xzf "$stage/$archive" -C "$stage/compiler"
    [[ -x "$stage/compiler/blood" && -s "$stage/compiler/std-store/sysroot.k2" ]] || die "Incomplete Blood archive."
    if [[ -e $toolchain ]]; then mv "$toolchain" "$stage/previous"; fi
    mv "$stage/compiler" "$toolchain"
    hash -r
fi

echo "Building Blood Studio with Blood $version…"
blood pkg fetch
if [[ $os == Darwin ]]; then
    scripts/bundle-blood.sh --preview
else
    blood build grab.main -o "$stage/cue-helper"
    blood build app.main -o "$stage/blood-studio"
    mv "$stage/cue-helper" "$stage/blood-studio" dist/
fi
printf '%s\n' "$fingerprint" > "$stage/stamp"
mv "$stage/stamp" "$stamp"
rm -rf "$stage"
trap - EXIT
rebuilt=true
launch "$@"
