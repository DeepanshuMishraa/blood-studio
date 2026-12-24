#!/bin/sh
# Builds the browser preview into target/preview. BLOOD_SRC is a Blood checkout for its web host.
set -e
cd "$(dirname "$0")/.."
out=target/preview
mkdir -p "$out/fonts"
blood build preview --cdylib --target wasm32-unknown-unknown -o "$out/surface.wasm"
for f in abi trap host window render editor; do cp "$BLOOD_SRC/pkg/ui/web/js/$f.js" "$out/"; done
cp "$BLOOD_SRC/pkg/ui/linux/shaders.wgsl.inc" "$out/ui.wgsl"
cp ../assets/fonts/Figtree-*.ttf ../assets/fonts/DMMono-Regular.ttf "$out/fonts/"
cp preview/index.html "$out/"
# The host paints text in system faces; Cue ships its own.
sed 's/system-ui,sans-serif/Figtree,sans-serif/; s/ui-monospace,SFMono-Regular/"DM Mono",ui-monospace/' "$out/render.js" > "$out/render.tmp"
mv "$out/render.tmp" "$out/render.js"
