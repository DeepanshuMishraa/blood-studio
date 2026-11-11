# Cue

Screenshot and screen-recording app with an editor. GPUI Kit UI, ScreenCaptureKit capture, CPU compositor shared by preview and export.

- `cargo run` opens the library. `cargo run -- <capture folder>` opens one capture in the editor.
- `scripts/bundle.sh` builds `target/Cue.app`.
- Needs `ffmpeg` (`brew install ffmpeg`) for preview, export and GIF. Needs Screen Recording permission; camera and microphone are optional.
- Captures live in `~/Movies/Cue` (override with `CUE_LIBRARY`).
- The app hosts an MCP server on loopback while it runs. The default URL is `http://127.0.0.1:47821/mcp`. If that port is taken, Cue binds another and the Agents tab shows the URL that is actually listening. No token. `CUE_MCP=0` turns it off. The tab has a copy-paste config for Claude Code, OpenCode, Cursor, Codex, and the others. See [docs/mcp.md](docs/mcp.md).

## Shortcuts (global)

| Keys | Action |
| --- | --- |
| ⌃⇧Space | Show capture bar |
| ⌃⇧A | Screenshot area |
| ⌃⇧F | Screenshot full screen |
| ⌃⇧W | Screenshot window (pick on screen) |
| ⌃⇧D / ⌃⇧R | Record full screen / area |
| ⌃⇧S | Stop recording |

In the editor: Space play/pause, C split at playhead, ⌘Z / ⇧⌘Z undo/redo, Delete removes the selection.

## Tests

`cargo test` runs unit tests. `cargo test e2e -- --ignored --nocapture` records the screen and exports it end to end (needs permission and ffmpeg).
