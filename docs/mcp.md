# Rec MCP

Rec starts a Streamable HTTP MCP server inside the app process. It binds to loopback and drives the same project model as the editor. There is no token. Add the URL and the client is connected.

## Connect

```
http://127.0.0.1:47821/mcp
```

The home screen's Agents tab copies a ready config for Claude Code, OpenCode, Cursor, Codex, VS Code, Gemini CLI, and Claude Desktop. Those snippets use the port this process actually bound.

If `47821` is taken, Rec binds an ephemeral port and the Agents tab shows that URL. The same URL is written to `~/Library/Application Support/rec/mcp.json`. Requests whose `Host` or `Origin` is not loopback are rejected.

`REC_MCP=0` (also `false`, `off`, or `no`) skips the server. The discovery file is removed when the app quits.

## How edits land

Pass `dir` (a capture folder from `captures_list`) to choose a project. Omit it only when an editor is the front window. Rec does not guess among other open editors.

- An open editor is updated live, and the change is one undo step.
- Otherwise the project is loaded, changed, validated, and saved.
- `undo`, `redo`, and `preview_seek` need a live editor. Call `capture_open` first.
- `export_video` returns a `job_id`. Poll `job_status`. `preview_frame` returns an image. `export_image` writes a file and returns its path.
- `capture_delete` requires `confirm: true`.
- `project_patch` is an RFC 7396 merge patch for any field the typed tools do not cover.

Padding is clamped to `0..40`, matching the editor.

## Zoom and keyframes

The words match the inspector:

- `animation: "global"` holds one framing. `animation: "keyframes"` glides from the start keyframe to the end keyframe.
- `side: "start"` or `"end"` chooses which keyframe a framing edit applies to. Editing the end of a global block creates the end keyframe from the start.
- `focus: "auto"` follows the recorded cursor. `"manual"` pins the centre. `[x, y]` is a manual point in `0..1` source coordinates.
- Easing: `smooth`, `linear`, `ease_in`, `ease_out`, `ease_in_out`, `spring`, `bouncy`.
- `hinge: "open" | "closed" | "rest"` on `keyframe_set` moves the MacBook lid or the iPhone Duo fold at that keyframe. `rest` keeps the mockup's resting state.
- `still_to_motion` turns a screenshot into a short motion clip with a keyframed push-in.

## iPhone and iPad

`phones_list` returns devices connected by cable. Pass `{"kind": "phone", "id": "..."}` as the `target` of `screenshot`, `recording_start` or `text_recognize`. Omit `id` to use the first connected device. Phone recordings get tap-driven auto zoom and open in the iPhone mockup, as they do from the capture bar.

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

`screenshot`, `displays_list`, `windows_list`, and `devices_list` need Screen Recording permission for the running binary.
