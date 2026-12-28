# Blood Studio local automation

The desktop app runs a Streamable HTTP MCP server on loopback. It has no authentication token. Local clients can access the library and capture tools. Set `BLOOD_STUDIO_MCP=0` before launch to turn it off. The legacy `CUE_MCP=0` setting also works.

Open **Agents** and copy the URL or setup instructions for Claude Code, Codex, Cursor, OpenCode, Grok or Antigravity. The default endpoint is `http://127.0.0.1:47821/mcp`. When that port is in use, the app chooses a free port and updates the configuration snippets.

The app writes the URL and process ID to `mcp.json` in its configuration directory and removes its own file on shutdown. On macOS this directory is `~/Library/Application Support/cue`. Linux and Windows use the `blood-studio` directory under the system configuration directory.

## How edits land

Pass `dir` (a capture folder from `captures_list`) to choose a project. If you omit it, the focused editor receives the command.

- An open editor is updated live, and the change is one undo step.
- Otherwise the project is loaded, changed, validated, and saved.
- `undo`, `redo`, and `preview_seek` need a live editor. Call `capture_open` first.
- `export_video` returns a `job_id`. Poll `job_status`. `preview_frame` returns an image. `export_image` writes a file and returns its path.
- `capture_delete` requires `confirm: true`.
- `project_patch` is an RFC 7396 merge patch for any field the typed tools do not cover.

Padding is clamped to `0..40`, matching the editor.

## Zoom and keyframes

- `animation: "global"` holds one framing. `animation: "keyframes"` glides from the start keyframe to the end keyframe.
- `side: "start"` or `"end"` chooses which keyframe a framing edit applies to. Editing the end of a global block creates the end keyframe from the start.
- `focus: "auto"` follows the recorded cursor. `"manual"` pins the centre. `[x, y]` is a manual point in `0..1` source coordinates.
- Easing choices include `smooth`, `linear`, `ease_in`, `ease_out`, `ease_in_out`, `spring`, `bouncy`.
- `hinge: "open" | "closed" | "rest"` on `keyframe_set` moves the MacBook lid or the iPhone Duo fold at that keyframe. `rest` keeps the mockup's resting state.
- `still_to_motion` turns a screenshot into a short motion clip with a keyframed push-in.

## iPhone and iPad

On macOS, `phones_list` returns devices connected by cable. Pass `{"kind": "phone", "id": "..."}` as the `target` of `screenshot`, `recording_start` or `text_recognize`. Omit `id` to use the first connected device. Phone recordings get tap-driven auto zoom and open in the iPhone mockup, as they do from the capture bar.

## Tools

| Family | Tools |
| --- | --- |
| App | `app_status` |
| Library | `captures_list`, `capture_open`, `capture_import`, `capture_delete` |
| Capture | `displays_list`, `windows_list`, `devices_list`, `phones_list`, `screenshot`, `web_capture`, `text_recognize`, `recording_start`, `recording_status`, `recording_pause`, `recording_resume`, `recording_stop` |
| Project | `project_get`, `project_patch`, `appearance_set`, `cursor_set`, `camera_set`, `zoom_set` |
| Camera clips | `camera_clip_add`, `camera_clip_update`, `camera_clip_remove` |
| Timeline | `timeline_get`, `timeline_edit` |
| Annotations | `annotations_list`, `annotation_add`, `annotation_update`, `annotation_remove` |
| Zoom blocks | `zoom_block_add`, `zoom_block_update`, `zoom_block_remove`, `zoom_block_animation`, `zoom_block_enabled`, `keyframe_set`, `keyframe_swap`, `keyframe_easing`, `still_to_motion` |
| Preview and export | `preview_frame`, `preview_seek`, `export_image`, `export_video`, `job_status`, `job_cancel` |
| History | `undo`, `redo` |

On macOS, grant Screen Recording permission to the running binary before using screen capture.
