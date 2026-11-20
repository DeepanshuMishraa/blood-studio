//! Bundled MCP server.
//!
//! The app hosts a Streamable HTTP MCP endpoint on loopback so a local agent can drive the
//! running editor. The server runs on its own tokio threads; every app touch goes through
//! [`bridge`], which marshals onto the GPUI main thread.

pub mod bridge;
pub mod clients;
pub mod discovery;
pub mod server;
pub mod tools;

use crate::app::AppState;
use axum::Router;
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use bridge::Bridge;
use futures_channel::mpsc;
use gpui_kit::*;
use rmcp::transport::streamable_http_server::StreamableHttpServerConfig;
use rmcp::transport::streamable_http_server::StreamableHttpService;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

static PORT: AtomicU16 = AtomicU16::new(0);

/// The URL the running server is bound to, once it has started.
pub fn url() -> Option<String> {
    let port = PORT.load(Ordering::Relaxed);
    (port != 0).then(|| format!("http://127.0.0.1:{port}/mcp"))
}

/// The port clients can assume when nothing has taken it.
pub const DEFAULT_PORT: u16 = 47821;

/// Start the MCP server and its GPUI command pump. Safe to call once at startup.
/// `CUE_MCP=0` (also `false`, `off`, or `no`) leaves the server off.
pub fn start(cx: &mut App) {
    if mcp_disabled() {
        println!("MCP server disabled (CUE_MCP)");
        return;
    }
    let renderer = cx.global::<AppState>().renderer.clone();
    let (tx, rx) = mpsc::unbounded();
    let bridge = Bridge::new(tx, renderer);
    bridge::pump(cx, bridge.clone(), rx);

    let listener = match bind() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("MCP server not started: {e}");
            return;
        }
    };
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(e) => {
            eprintln!("MCP server not started: {e}");
            return;
        }
    };
    // Drop the discovery file on quit so clients do not dial a dead port.
    let quit = cx.on_app_quit(|_| {
        discovery::remove();
        async {}
    });
    std::mem::forget(quit);

    let bridge = bridge.clone();
    let spawned = std::thread::Builder::new()
        .name("cue-mcp".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    eprintln!("MCP server not started: could not build the tokio runtime: {e}");
                    return;
                }
            };
            runtime.block_on(serve(listener, bridge, port));
        });
    if let Err(e) = spawned {
        eprintln!("MCP server not started: could not spawn its thread: {e}");
    }
}

fn mcp_disabled() -> bool {
    matches!(
        std::env::var("CUE_MCP")
            .ok()
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref(),
        Some("0" | "false" | "off" | "no")
    )
}

/// Prefer [`DEFAULT_PORT`]; fall back to an ephemeral port so the app always gets a server.
fn bind() -> std::io::Result<TcpListener> {
    let listener = match TcpListener::bind(("127.0.0.1", DEFAULT_PORT)) {
        Ok(listener) => listener,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => TcpListener::bind(("127.0.0.1", 0))?,
        Err(e) => return Err(e),
    };
    // tokio takes over the socket; it must not stay in blocking mode.
    listener.set_nonblocking(true)?;
    Ok(listener)
}

async fn serve(listener: TcpListener, bridge: Bridge, port: u16) {
    let listener = match tokio::net::TcpListener::from_std(listener) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("MCP server not started: {e}");
            return;
        }
    };
    // Publish only once the socket is in the runtime. A failed start leaves no URL behind.
    bridge.port.store(port, Ordering::Relaxed);
    PORT.store(port, Ordering::Relaxed);
    match discovery::write(port) {
        Ok(path) => println!(
            "MCP listening on http://127.0.0.1:{port}/mcp ({})",
            path.display()
        ),
        Err(e) => eprintln!("MCP is listening on {port} but the discovery file failed: {e}"),
    };
    let service = StreamableHttpService::new(
        {
            let bridge = bridge.clone();
            move || {
                Ok(server::RecServer {
                    bridge: bridge.clone(),
                })
            }
        },
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default(),
    );
    let app = Router::new()
        .nest_service("/mcp", service)
        .layer(middleware::from_fn(authorize));
    if let Err(e) = axum::serve(listener, app).await {
        eprintln!("MCP server stopped: {e}");
    }
    bridge.port.store(0, Ordering::Relaxed);
    PORT.store(0, Ordering::Relaxed);
    discovery::remove();
}

/// Refuse a browser page on another site. Loopback clients send no token.
async fn authorize(headers: HeaderMap, request: axum::extract::Request, next: Next) -> Response {
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok());
    if !host.is_some_and(loopback_authority) {
        return plain(StatusCode::FORBIDDEN, "MCP only accepts a loopback Host.");
    }
    if let Some(origin) = headers
        .get(axum::http::header::ORIGIN)
        .and_then(|v| v.to_str().ok())
    {
        if !loopback_authority(origin) {
            return plain(StatusCode::FORBIDDEN, "MCP rejects a non-loopback Origin.");
        }
    }
    next.run(request).await
}

fn plain(status: StatusCode, message: &'static str) -> Response {
    Response::builder()
        .status(status)
        .body(axum::body::Body::from(message))
        .unwrap_or_else(|_| status.into_response())
}

/// `127.0.0.1`, `localhost`, or `::1`, with an optional scheme and port.
fn loopback_authority(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return false;
    }
    let value = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
        .unwrap_or(value);
    let hostport = value.split(['/', '?', '#']).next().unwrap_or(value);
    let host = if let Some(rest) = hostport.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        hostport.split(':').next().unwrap_or(hostport)
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1"
    )
}

#[cfg(test)]
mod tests {
    use super::loopback_authority;

    #[test]
    fn loopback_hosts_pass_and_public_hosts_do_not() {
        for ok in [
            "127.0.0.1",
            "127.0.0.1:47821",
            "localhost",
            "localhost:47821",
            "[::1]",
            "[::1]:47821",
            "http://127.0.0.1:47821",
            "http://localhost",
            "https://[::1]:9",
        ] {
            assert!(loopback_authority(ok), "{ok}");
        }
        for bad in [
            "evil.example",
            "127.0.0.1.evil.test",
            "http://example.com",
            "",
            "0.0.0.0",
        ] {
            assert!(!loopback_authority(bad), "{bad}");
        }
    }
}
