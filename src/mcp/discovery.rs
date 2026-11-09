//! Where a local client finds the running app: a small JSON file with the URL.
//! The file is a convenience. The URL is also on the Agents tab, and it does not include a token.

use std::path::PathBuf;

pub fn path() -> PathBuf {
    dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("rec")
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
        "name": "rec",
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "url": format!("http://127.0.0.1:{port}/mcp"),
        "port": port,
    });
    let bytes = serde_json::to_vec_pretty(&body).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
    }
    std::fs::rename(tmp, path)?;
    Ok(())
}

pub fn remove() {
    let _ = std::fs::remove_file(path());
}

#[cfg(test)]
mod tests {
    use super::write_at;

    #[test]
    fn discovery_file_is_a_url_without_a_token() {
        let dir = std::env::temp_dir().join(format!("rec-mcp-discovery-{}", std::process::id()));
        let path = dir.join("mcp.json");
        let _ = std::fs::remove_dir_all(&dir);
        write_at(&path, 47821).unwrap();
        let body: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(body["port"], 47821);
        assert_eq!(body["url"], "http://127.0.0.1:47821/mcp");
        assert!(body.get("token").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
