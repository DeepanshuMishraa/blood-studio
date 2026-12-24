# Local speech helper

`speech` streams mono 16 kHz PCM from FFmpeg directly into the Vosk C API. It does not download a model, call a server or create audio files. A missing engine or model returns a `speech.Error` without opening a microphone.

## Installation

- Put `ffmpeg` on `PATH`. Install `ffprobe` alongside it for intermediate transcription progress.
- Install a trusted libvosk build for the running architecture. On Linux, use the system `libvosk.so` or set `BLOOD_VOSK_LIBRARY` to its absolute path. On Windows, set that variable to the full path of `libvosk.dll` and keep its dependency DLLs beside it. A local Vosk Python installation also contains a native library; Python itself is not invoked.
- Point `BLOOD_VOSK_MODEL` at the extracted directory of an installed Vosk language model. Set `BLOOD_VOSK_LOCALE` to the model locale, e.g. `de-DE`. Absent a locale setting or argument, transcripts are labeled `en-US`. The caller's `--locale` sets the transcript label, not the model language. An explicit language conflict with `BLOOD_VOSK_LOCALE` is rejected.
- Live input requires an FFmpeg build with PulseAudio (including PipeWire's PulseAudio interface) on Linux, or DirectShow on Windows. Script hints use Vosk's runtime grammar, which requires a model with dynamic graph support.

## Helper integration

Add `Dep { name: "speech", allow_ffi: true }` and provide `speech.Native` beside the existing capture services. Both functions need `{ std.sys.Host, speech.Native }` and fail with `speech.Error { message: str }`. The command dispatcher should report errors in the usual `error` event.

- `speech.transcribe(path: str, locale: Option<str>)` emits newline-delimited `progress` and `transcript` events. The source is an existing local audio file; the first audio stream is used. Word start and end times are seconds from the beginning of that track.
- `speech.listen(mic: Option<str>, locale: Option<str>, hint: Option<str>, stop: () -> bool)` emits `ready` once audio arrives, `level` for each 50 ms of input, and `heard` with provisional or final text. Call it only from the user-initiated, microphone-enabled listen command. It requires an explicit device ID and never chooses a default. Pass `{ => desktop.stdin_ready(0) }` to stop on stdin close or a stop request.

`blood test blood/speech --release --engine native` exercises the protocol with textual fixtures, validates command arguments, and checks cancellation and errors without microphone access. If `BLOOD_VOSK_LIBRARY` is set, the tests also open that library against an empty temporary model directory to verify the native failure path.
