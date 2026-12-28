# macOS capture helper

Use a Mac running macOS 15 or later with Xcode command line tools, Blood
0.0.22, and a logged-in graphical session. `listen` and `transcribe` require
macOS 26 or later. The helper is a standalone executable; it does not call
the old Swift helper. Its stdout is newline-delimited JSON except for a
successful `camera-stream`, which writes binary frames.

## 1. Build and check the interface

From the workspace root:

```sh
blood check
blood lint blood/helper
blood test blood/helper --release
mkdir -p target
blood build helper.main -o target/cue-helper
H="$PWD/target/cue-helper"
D="$(mktemp -d /tmp/studio-helper.XXXXXX)"
codesign --verify "$H"
"$H" screenshot
echo "$?"
```

The last command should print `1` after an `error` event containing
`screenshot needs --target and --out`. Successful commands exit 0. Failures
in `serve` are reported per request, not as an exit status. The test suite
checks data and protocol logic on other hosts too, but running the
executable off macOS intentionally gives an error.

Use a stable signing identity for repeated TCC tests; an ad-hoc rebuild can
lose its privacy grants. The helper embeds camera, microphone, screen and
speech usage descriptions. A containing app also needs those descriptions
in its Info.plist. Grant only permissions for the checks you intend to run
to the responsible app (often Terminal when run directly). Restart that app
after changing Screen & System Audio Recording access if macOS asks.
Use only consenting participants, a dedicated test window, non-sensitive
text and media, and fresh output paths. Inspect and remove the temporary
directory when finished.

## 2. Display, window, area and OCR

```sh
"$H" list
"$H" screenshot --target display:0 --out "$D/display.png"
"$H" screenshot --target area:0:0:0:640:360 --out "$D/area.png"
"$H" screenshot --target "window:$WINDOW_ID" --out "$D/window.png"
"$H" ocr --target area:0:0:0:640:360
"$H" warm-vision
```

Check `list` for `displays`, `cameras` and `mics`. Set `CAM` and `MIC` to
the exact respective IDs for later checks. `0` selects the first display;
repeat with an actual display ID. Area coordinates are in local points.
Set `WINDOW_ID` to a visible test window's numeric Core Graphics window ID
from the app picker (not an app PID). Each `screenshot` reports its PNG
`path`, pixel `width` and `height`. Verify the crop, scale and absent cursor.
Put two lines of test text in that area: expect `ocr.text` in reading order.
`warm-vision` exits silently; recognized text must not be written to
`~/Library/Logs/Blood Studio/ocr-debug.log`.

```sh
"$H" serve <<EOF
not json
{"cmd":"warm"}
{"id":1,"cmd":"screenshot","target":"display:0","out":"$D/warm.png"}
{"id":2,"cmd":"ocr","target":"area:0:0:0:640:360"}
{"id":3,"cmd":"unknown"}
EOF
```

Expect just three responses, with the matching IDs: `screenshot`, `ocr`,
`error`. EOF exits. Repeat interactively after opening another test window
to check cache refresh; leave the process idle and request OCR again.

## 3. Recording and controls

```sh
"$H" record --target display:0 --out "$D/screen" --fps 30
"$H" record --target "window:$WINDOW_ID" --out "$D/window" --system-audio --mic "$MIC"
```

For each run wait for `started`, move the pointer and click, enter `pause`
and then `resume` on separate lines a few seconds apart, then `stop`.
Expect `stopped` with `dir` and `events`. Repeat with stdin EOF and Ctrl-C.
Check that `screen.mp4` plays, the pause is removed and `cursor.json`
contains `meta` and local point `events` on the same timeline. The second
recording should have separate system and microphone tracks. `ffprobe
-show_streams PATH` can check the HEVC video and AAC audio streams.

Only for an explicit keyboard test, repeat with a fresh output directory
and `--keys`. Check the Input Monitoring prompt and `keys_access`; an
ungranted run must not record keys. Use a test shortcut and verify one
down/up pair, no autorepeats, and no capture during secure input. Without
`--keys`, neither `keys` nor `keys_access` should exist.

## 4. Camera, preview socket and person mask

```sh
"$H" camera-preview --camera "$CAM" --out "$D/still.png"
"$H" camera-stream --camera "$CAM" --size 160 > "$D/stream.rcam"
```

Expect `camera-still` and a readable PNG. End the second command with
Ctrl-D after a few seconds. The stream must start with ASCII `RCAM`, then
a little-endian `u32` side length (160), then `160*160*4` mirrored,
center-cropped BGRA bytes. Each subsequent frame starts with the same
8-byte header. For example, `od -An -tx1 -N8 "$D/stream.rcam"` should
print `52 43 41 4d a0 00 00 00`.

In a second terminal, set `D` to the same temporary directory and start
`nc -lU "$D/camera.sock" > "$D/live.rcam"`. Once the socket exists, run:

```sh
"$H" record --target area:0:0:0:640:360 --camera "$CAM" \
  --camera-preview "$D/camera.sock" --camera-preview-size 160 --out "$D/cam"
"$H" segment --in "$D/cam/camera.mp4" --out "$D/cam/camera.mask"
```

Use the recording controls from step 3. Verify the live preview continues
during pause, has the same framing as `camera-stream`, and closes on stop.
Check H.264 `camera.mp4` against `meta.camera_offset` and `meta.has_camera`.
On a clip longer than 15 frames, expect `progress` and then `segmented`.
The mask header is four little-endian `u32`s: width (256), proportional
height, frame count and rounded FPS. Check the file is exactly
`16 + width*height*count` bytes long; each frame is an 8-bit grayscale mask.
`--temporary` writes directly to a new caller-owned staging path.

## 5. USB phone

```sh
"$H" phone-watch
"$H" screenshot --target "phone:$PHONE" --out "$D/phone.png"
"$H" record --target "phone:$PHONE" --out "$D/mobile" --system-audio --mic "$MIC"
```

Use a trusted, unlocked iPhone on a cable. Check `phones.devices` on
connect and disconnect. Close stdin and set `PHONE` to its ID before the
other commands. Grant Camera access for phone capture. Confirm a readable
PNG, then rotate the device and scroll during recording. After `stop`,
check the video stays within its first frame dimensions, audio tracks
match the available sources, and `cursor.json` contains `activity` plus
an empty `events` array. Activity measures image changes, not touch input.

## 6. WebKit

Set `URL` to a controlled page taller than two viewports with a fixed
header, lazy images, and test consent/chat elements:

```sh
"$H" webshot --url "$URL" --width 1280 --height 720 --out "$D/page.png"
"$H" webshot --url "$URL" --width 1280 --height 720 --out "$D/full.png" \
  --full --dark --hide-cookies --hide-chat
```

Verify each `webshot` reports the actual PNG dimensions. Check viewport
layout, dark styling, removed overlays, no repeated fixed header and no gap
before the final tile. Full-page height is capped at 15,000 CSS pixels.
Use `CUE_TRACE=1` for WebKit diagnostics on stderr.

## 7. Speech

Set `AUDIO` to a local speech recording and use an installed on-device
dictation language. Grant Speech Recognition and, for `listen`, Microphone
access. Check the version error on older macOS releases.

```sh
"$H" transcribe --in "$AUDIO" --locale en-US
"$H" listen --mic "$MIC" --locale en-US --hint "Blood Studio"
```

Verify `progress` (`stage: transcribe`, fractional completion) and a final
`transcript` with `locale` and timed `words` (`text`, `start`, `end` in
seconds). Check `listen` for `ready`, `level` in 0–1 at roughly 20 Hz, and
`heard` with `text` and a Boolean `final`. Speak for over a minute to test
request rollover. Stop with `stop`, EOF or Ctrl-C.

The Objective-C Speech interface is `SFSpeechRecognizer`, not the Swift-only
SpeechAnalyzer, SpeechTranscriber and DictationTranscriber. It requires
local recognition and never falls back to network recognition. It does
not install models or report `download` progress. Requests rotate at 50
seconds to stay under Apple's task limit; word boundaries, timing, locale
coverage, accuracy and live finalization latency can differ from Swift.
