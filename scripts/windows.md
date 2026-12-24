# Windows x64 build

Use an **x64 Developer PowerShell** on Windows 10 or 11. The packaged app requires an
x86-64-v3 CPU (AVX2), a Direct3D 12 driver and a normal interactive Windows session.
Blood 0.0.22's Windows target is experimental.

## Build a ZIP on Windows

1. Use a Git checkout with LF line endings. Install PowerShell 7.2+, Git, Blood 0.0.22,
   Visual Studio C++ Build Tools and a current Windows SDK. Put the full LLVM 19+
   `bin` directory (`clang.exe`, `lld-link.exe`, `llvm-readobj.exe`) on `PATH`.
   Blood's UI uses `-std=c23`; Clang 18 isn't sufficient. `BLOOD_CC` can select an
   alternate `clang.exe`. See [Blood's Windows instructions](https://github.com/anomalyco/blood/blob/v0.0.22/docs/windows-bootstrap.md).
2. From the repository root, run:

   ```powershell
   pwsh -NoProfile -File scripts/windows-build.ps1
   ```

   This fetches the locked Blood packages and builds `app.main` as `blood-studio.exe`
   and `grab.main` as `cue-helper.exe`. It stages both programs beside `assets/`,
   inspects x64 PE imports, and writes `target/Blood-Studio-windows-x64.zip`.
   Use `-OutputDirectory` to choose another directory. The script doesn't install or
   run the app, modify the system PATH, or sign binaries.

3. Extract the complete ZIP before running **Start Blood Studio.cmd**. This launcher
   sets `BLOOD_STUDIO_ASSETS` and `CUE_HELPER` to absolute paths in this copy. It also
   prepends the bundled `tools` directory to this process's PATH when present. Blood
   resolves bare executable names through absolute PATH entries, not the working directory.

## Runtime dependencies

For capture, playback and export, put `ffmpeg.exe`, `ffprobe.exe` and `ffplay.exe`
on PATH or supply a trusted x64 build with `gdigrab`, `dshow`, `libx264` and AAC:

```powershell
pwsh -NoProfile -File scripts/windows-build.ps1 -FFmpegBin 'D:\ffmpeg\bin'
```

The script checks direct and transitive DLL imports beside those tools. Use a complete
FFmpeg distribution; runtime-loaded plugins and data aren't detected automatically.
Check the distribution's licensing and supply the required notices and corresponding
sources before redistributing it. No FFmpeg downloads are performed. Web capture
uses an installed Edge, Chrome or Chromium (`BLOOD_CHROMIUM`); OCR uses Tesseract
(`BLOOD_TESSERACT`).

For a helper built with the `speech` package, optional offline transcription and
voice following use a local Vosk library and language model. Set `BLOOD_VOSK_LIBRARY`
to the absolute path of `libvosk.dll`, `BLOOD_VOSK_MODEL` to the extracted model
directory and `BLOOD_VOSK_LOCALE` to its language tag, or bundle redistributable
copies explicitly:

```powershell
pwsh -NoProfile -File scripts/windows-build.ps1 -FFmpegBin 'D:\ffmpeg\bin' `
  -VoskBin 'D:\vosk\bin' -VoskModel 'D:\models\vosk-model-small-en-us-0.15' -VoskLocale en-US
```

Keep Vosk's x64 dependency DLLs beside `libvosk.dll`. Choose a model with dynamic
grammar support for script hints. These switches only stage local files and set
launcher variables; they don't download models or add speech commands to older helpers.

Direct3D, DirectWrite, UCRT and other Windows components come from the OS. The script
doesn't bundle Windows system libraries or the compiler. For imported Visual C++ runtime
DLLs it checks the x64 release CRT under `VCToolsRedistDir`. If necessary pass
`-VCRuntimeDir 'D:\...\x64\Microsoft.VC143.CRT'` pointing to licensed redistributables.
To package already-built or signed programs without invoking Blood, pass `-BinaryDir`
containing both executables under the names above and any private DLLs. Packaging only
requires PowerShell and `llvm-readobj`.

## Optional Linux cross-link check

This checks that both entry points actually link into AMD64 PE executables. It is **not**
the release build. Use a Linux x64 workspace with the pinned Blood compiler, PowerShell
7.4+, Clang and LLD 20, `llvm-readobj`, and MinGW-w64 x86-64 development headers, GCC
and binutils (`x86_64-w64-mingw32-gcc`, `x86_64-w64-mingw32-windres`) on PATH.

```sh
blood pkg fetch
pwsh -NoProfile -File scripts/windows-preflight.ps1
pwsh -NoProfile -File scripts/windows-build.ps1 -BinaryDir target/windows-preflight -OutputDirectory target/package-check
```

The first script emits Blood's `windows-x64` IR, then uses the GNU Windows target
for Clang's stack probes and CRT linkage. It compiles the native sources and resources
from each IR directory and supplies a temporary compatibility header for MinGW-w64's
Direct3D 12 debug declarations and descriptor-handle macros. It doesn't edit the
compiler or its packages. The native Windows route instead uses MSVC-compatible Clang,
the Microsoft SDK and `lld-link`; `blood build --target windows-x64` alone on Linux
does not provide those headers or import libraries.

The check doesn't run the binaries or exercise Windows graphics, device access or
helper processes. Verify the native ZIP on Windows before distribution.
