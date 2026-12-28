# Blood Studio desktop

The native interface uses [Allo 1.2.5](https://allo.joshpuckett.me/) by Josh Puckett for sans-serif text. Regular, Medium, SemiBold and Bold are bundled unmodified from the [official release](https://allo.joshpuckett.me/downloads/Allo-1.2.5.zip) under the [SIL Open Font License](../../assets/fonts/allo/OFL.txt). No system font installation is needed. Geist Mono is bundled for timecodes, values and code. Typography saved inside capture projects is independent of the interface.

Run from the workspace root using Blood 0.0.22:

```sh
mkdir -p target
blood build app.main -o target/blood-studio
target/blood-studio --library /path/to/library
```

Pass a project folder directly to open it. `BLOOD_STUDIO_LIBRARY` overrides the default library directory; `CUE_LIBRARY` is also accepted. Use `--settings` or `--capture-bar` to open those windows at launch. Place the platform's `cue-helper` (`cue-helper.exe` on Windows) beside the executable, or set `CUE_HELPER` to its full path. Recording previews need `ffmpeg` and `ffprobe`.

On macOS run `scripts/bundle-blood.sh` with a signing identity available in Keychain. `BLOOD_STUDIO_SIGN_IDENTITY` selects a specific one. The script packages both Blood executables and the application resources in `target/Blood Studio.app`, retaining the existing bundle identifier to preserve permission grants.

On Linux, use Clang 19+, a Vulkan driver, wgpu-native v29 and development packages for Wayland, XCB, XCB RandR, xkbcommon, Fontconfig, FreeType and HarfBuzz. Install the wgpu-native release's `include/webgpu/*.h` and `lib/libwgpu_native.so` under `/usr/local/include/webgpu` and `/usr/local/lib` respectively, and refresh the library cache with `ldconfig`. Set `export BLOOD_CC="$PWD/scripts/linux-cc"` before building or testing.

## Linux build

Run these commands from the repository root with the workspace toolchain on your path.

```sh
export BLOOD_CC="$PWD/scripts/linux-cc"
blood pkg fetch
mkdir -p target
blood build grab.main -o target/cue-helper
blood build app.main -o target/blood-studio
target/blood-studio
```

Install FFmpeg, FFprobe, FFplay and Zenity for video, sound and file dialogs. The X11 desktop uses xclip and xdotool. See the separate guides for [Wayland capture](../portal/README.md), [web capture and OCR](../webcapture/README.md) and [offline speech](../speech/README.md).

## Verification

Run `blood test --all-reaching --timeout 160` with Chromium and Tesseract installed. Run `scripts/test-capture` with Xvfb and xdotool to exercise the real Linux helper, including pause, resume, import and reopening a saved project. The ordinary suite skips hardware-dependent actions without a fixture.

To measure preview rendering against an existing capture, set `CUE_BENCH_DIR` to its project folder, `CUE_BENCH_AT` to the starting time in seconds and `CUE_BENCH_SIZE` to a size such as `1280x720`. Run `BLOOD_NO_VERDICT_CACHE=1 blood test --engine native --release blood/preview --tag bench --show-output`. The output counts reused frames separately. A benchmark on an unchanged still measures the reuse path.
