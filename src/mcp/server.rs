//! The `rmcp` server handler. It is thin: schemas come from [`super::tools::tool_list`] and
//! every call is dispatched to [`super::tools::call`], which owns the actual behaviour.

use super::bridge::Bridge;
use super::tools;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};

const INSTRUCTIONS: &str = "\
Cue is a macOS screenshot and screen-recording studio. This server drives the running app.

Typical flow:
1. `app_status` to confirm the app is up.
2. `captures_list` to find a capture folder, then `project_get` or `capture_open`.
3. Mutate with the typed tools (`appearance_set`, `zoom_set`, `zoom_block_add`, ...). Omit
   `dir` only when an editor is the front window. Otherwise pass the capture folder. With no
   editor for that folder the project is loaded, changed and saved on disk.
4. `preview_frame` renders a single frame and returns it as an image.
5. `export_image` writes a file and returns its path. `export_video` returns a `job_id` for
   `job_status`.

Zoom vocabulary matches the UI:
- `animation: \"global\"` holds one framing; `animation: \"keyframes\"` glides from the start
  keyframe to the end keyframe.
- `side: \"start\" | \"end\"` chooses which keyframe a framing edit applies to.
- `focus: \"auto\"` follows the recorded cursor (recordings only), `\"manual\"` centres, or pass
  `[x, y]` in 0..1 source-normalised coordinates.
- `keyframe_swap` plays a zoom block backwards.
- `still_to_motion` gives a screenshot a 5 second keyframed push-in.

`project_patch` applies an RFC 7396 merge patch to the raw project JSON for anything the typed
tools do not expose.";

pub struct RecServer {
    pub bridge: Bridge,
}

impl ServerHandler for RecServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(tools::tool_list()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let name = request.name.to_string();
        let args = request
            .arguments
            .map(serde_json::Value::Object)
            .unwrap_or_default();
        match tools::call(&self.bridge, &name, args).await {
            Ok(result) => Ok(result.into()),
            Err(message) => Ok(CallToolResult::error(vec![ContentBlock::text(message)]).into()),
        }
    }
}
