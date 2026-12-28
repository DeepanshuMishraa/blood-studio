# Blood Studio desktop

The native interface uses [Allo 1.2.5](https://allo.joshpuckett.me/) by Josh Puckett for sans-serif text. Regular, Medium, SemiBold and Bold are bundled unmodified from the [official release](https://allo.joshpuckett.me/downloads/Allo-1.2.5.zip) under the [SIL Open Font License](../../assets/fonts/allo/OFL.txt). No system font installation is needed. Geist Mono is bundled for timecodes, values and code. Typography saved inside capture projects is independent of the interface.

## Local preview

Run `./setup.sh` from the repository root. To try a particular window or keep test captures separate, pass the app's usual arguments.

```sh
./setup.sh --settings
./setup.sh --capture-bar
mkdir -p "$PWD/target/test library"
./setup.sh --library "$PWD/target/test library"
```

You can also pass a saved project folder. `BLOOD_STUDIO_LIBRARY` overrides the default library directory and `CUE_LIBRARY` is also accepted. `CUE_HELPER` overrides the capture helper beside the executable.

Setup looks for the exact compiler version in [workspace.blood](../../workspace.blood). If necessary, it verifies the official archive and unpacks it under `target/toolchains/`. It leaves your default compiler and shell configuration unchanged. Delete the generated preview in `dist/` to force a fresh build.

## macOS

Use macOS 15 or later on Apple Silicon with Xcode Command Line Tools 16.3 or newer. If the tools are absent, setup opens Apple's installer. Finish that installation and rerun `./setup.sh`.

The preview is signed locally and launched from `dist/Blood Studio.app`. No Apple developer certificate is required. macOS may ask for capture permissions again after an ad-hoc rebuild. Set `BLOOD_STUDIO_SIGN_IDENTITY` to a Keychain signing identity for more stable permissions. The separate `scripts/bundle-blood.sh` command still produces a signed build under `target/` without launching it.

Setup checks for both `ffmpeg` and `ffprobe` and uses Homebrew to install FFmpeg if either is missing. Without Homebrew, setup still opens the app. Video preview and export need those tools. See [capture permissions and hardware checks](../helper/TESTING.md) to test recording.

## Linux build

On Linux, use Clang 19+, a Vulkan driver, wgpu-native v29 and development packages for Wayland, XCB, XCB RandR, xkbcommon, Fontconfig, FreeType and HarfBuzz. Install the wgpu-native release's `include/webgpu/*.h` and `lib/libwgpu_native.so` under `/usr/local/include/webgpu` and `/usr/local/lib` respectively, and refresh the library cache with `ldconfig`. Set `export BLOOD_CC="$PWD/scripts/linux-cc"` before building or testing.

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
