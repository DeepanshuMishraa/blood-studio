# Wayland capture

Add `Dep { name: "portal", allow_ffi: true }` to the caller's workspace package.
The executable needs an `ffi: Ffi {}` declaration and must provide
`std.Unsafe` around `provide { portal.Native }`. Functions using capture
declare `needs { portal.Native } fails { portal.Error }`; `error.message` is
displayable.

- `portal.screenshot(target, png_path)` returns the saved `Size` in pixels.
- `portal.start(target, mp4_path, fps)` starts video only. Use
  `portal.start_with(target, mp4_path, fps, mic, system, camera)` to opt
  into other tracks. `mic` is an optional `pactl` source name or `"default"`;
  `system` records the default sink's monitor. If enabled, system audio is
  the first AAC track, followed by the mic. `camera` is an optional
  `/dev/videoN` path. It records `camera.mp4` beside the screen file.
- `recording.size` reports actual negotiated pixels. Call `recording.pause()`
  and `recording.resume()` on the same recording. Always consume it with
  `portal.Recording.stop(move recording)` to drain the encoders, publish
  the staged files, and release the desktop grant.

Run capture on a helper thread or process, not the UI loop. Each request
opens a nonpersistent ScreenCast chooser. `display:0` asks for one monitor;
`area:0:x:y:w:h` crops the chosen stream in **source pixels**, not compositor
coordinates. `window:ID` asks for one window; Wayland does not allow the
caller to force a specific window by ID. The chooser is authoritative. No
X11 fallback is attempted on denial or failure.

The native completion callback receives a generation-checked `std.hot` token,
not a pointer to the request. Timeout retires that token, so a late callback
cannot retain a result or reach another request's slot. Teardown drains
queued GLib work before releasing the private context. GLib tasks hold their
own context references; `RTLD_NODELETE` keeps native code mapped even after
the caller releases its library handle.

Linux runtime requirements: a desktop session bus, `xdg-desktop-portal`
with a ScreenCast backend for the compositor, libportal with
`xdp_portal_initable_new`, PipeWire, and GStreamer 1.x. On Ubuntu 24.04 the
capture libraries and plugins are `libportal1`, `gstreamer1.0-pipewire`,
`gstreamer1.0-plugins-base`, `gstreamer1.0-plugins-good`,
`gstreamer1.0-plugins-ugly` (x264), and `gstreamer1.0-libav` (AAC). Audio
needs a PulseAudio-compatible server such as `pipewire-pulse`. The optional
camera needs permission to open the selected V4L2 device.
