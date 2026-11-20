//! Where a local client finds the running app: a small JSON file with the URL.
//! The file is a convenience. The URL is also on the Agents tab, and it does not include a token.

use std::path::PathBuf;

pub fn path() -> PathBuf {
    dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("cue")
        .join("mcp.json")
}

/// Write the discovery file atomically.
pub fn write(port: u16) -> std::io::Result<PathBuf> {
    let path = path();
    write_at(&path, port)?;
    Ok(path)
}

fn write_at(path: &std::path::Path, port: u16) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = serde_json::json!({
        "name": "cue",
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "url": format!("http://127.0.0.1:{port}/mcp"),
        "port": port,
    });
    let bytes = serde_json::to_vec_pretty(&body).map_err(std::io::Error::other)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("mcp.json");
    let tmp = path.with_file_name(format!(
        "{name}.{}.{}.tmp",
        std::process::id(),
        unique_tmp()
    ));
    std::fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
    }
    std::fs::rename(tmp, path)?;
    Ok(())
}

fn unique_tmp() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

pub fn remove() {
    remove_if_ours(&path());
}

/// Delete the discovery file only when this process wrote it.
fn remove_if_ours(path: &std::path::Path) {
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let Ok(body) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    let pid = body.get("pid").and_then(|p| p.as_u64()).unwrap_or(0);
    if pid == u64::from(std::process::id()) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::write_at;

    #[test]
    fn discovery_file_is_a_url_without_a_token() {
        let dir = std::env::temp_dir().join(format!("cue-mcp-discovery-{}", std::process::id()));
        let path = dir.join("mcp.json");
        let _ = std::fs::remove_dir_all(&dir);
        write_at(&path, 47821).unwrap();
        let body: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(body["port"], 47821);
        assert_eq!(body["url"], "http://127.0.0.1:47821/mcp");
        assert!(body.get("token").is_none());
        assert_eq!(body["pid"].as_u64(), Some(u64::from(std::process::id())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_keeps_another_process_discovery_file() {
        let dir = std::env::temp_dir().join(format!("cue-mcp-remove-{}", std::process::id()));
        let path = dir.join("mcp.json");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            br#"{"pid": 1, "url": "http://127.0.0.1:9/mcp", "port": 9}"#,
        )
        .unwrap();
        super::remove_if_ours(&path);
        assert!(path.exists());
        std::fs::write(
            &path,
            format!(
                r#"{{"pid": {}, "url": "http://127.0.0.1:9/mcp", "port": 9}}"#,
                std::process::id()
            ),
        )
        .unwrap();
        super::remove_if_ours(&path);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
