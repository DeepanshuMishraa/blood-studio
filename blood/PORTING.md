# Porting map

Cue is moving from Rust and Swift (`src/`, `helper/`) to Blood. Behaviour, file formats, shortcuts and copy stay
the same; only the look and motion of the interface are new, and `preview/view.blood` sets their language.

| Package | Ports |
|---|---|
| `model` (namespace `cue`) | `project.rs`, `editor.rs`, `captions.rs` and `keys.rs` (models and layout), `cursor.rs`, `timeline.rs`; the types `Scene`, `Aim`, `CursorDraw`, `CursorPose`, `Ripple`, `TextTracks`, `Mask8` of `render/mod.rs` |
| `gfx` | `render/gfx.rs`, `render/wallpaper.rs`, `resources.rs`, and what they use of tiny-skia and fontdue |
| `device` | `device/*`, and what it uses of glam and meshopt |
| `render` | `render/mod.rs`, `render/captions.rs`, `render/keys.rs` |
| `media` | `media.rs`, `fetch.rs`, `preview.rs`, `export.rs`, `camera.rs`, `phone.rs` |
| `core` | `settings.rs`, `store.rs`, `legacy.rs`, `pair.rs`, `upload.rs`, `prompter.rs`, `screens.rs`, `sound.rs`, `clipboard.rs`, transcription in `captions.rs` |
| `mcp` | `mcp/*` |
| `helper` | `helper/cuehelper.swift` |
| `app` | `main.rs`, `app.rs`, `ui/*`, `menubar.rs`, `hotkeys.rs`, `scripts/bundle.sh` |

A Rust `fn foo` on `Bar` is `Bar.foo` in Blood, with the same fields and argument order. Methods that only read
borrow; `Result` becomes `fails { E }` with the same variants. A decoded frame is a `gfx.Pixmap { w: u32, h: u32,
px: Vec<u8> }`, premultiplied RGBA8, row-major with no padding. Frames that cross threads travel as
`std.sync.Shared<gfx.Pixmap>`.
