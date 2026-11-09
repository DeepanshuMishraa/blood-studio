//! Copy-paste MCP config for the agents people actually use. Every snippet is just the
//! loopback URL. There is no token.

pub struct AgentConfig {
    pub id: &'static str,
    pub name: &'static str,
    /// Where the snippet goes.
    pub place: &'static str,
    pub render: fn(&str) -> String,
}

pub fn configs() -> &'static [AgentConfig] {
    &[
        AgentConfig {
            id: "claude-code",
            name: "Claude Code",
            place: "Terminal. Adds Rec for every project.",
            render: claude_code,
        },
        AgentConfig {
            id: "opencode",
            name: "OpenCode",
            place: "Terminal. Adds Rec for every project.",
            render: opencode,
        },
        AgentConfig {
            id: "cursor",
            name: "Cursor",
            place: "Paste into ~/.cursor/mcp.json",
            render: cursor,
        },
        AgentConfig {
            id: "codex",
            name: "Codex",
            place: "Paste into ~/.codex/config.toml",
            render: codex,
        },
        AgentConfig {
            id: "vscode",
            name: "VS Code",
            place: "Paste into .vscode/mcp.json",
            render: vscode,
        },
        AgentConfig {
            id: "gemini",
            name: "Gemini CLI",
            place: "Paste into ~/.gemini/settings.json",
            render: gemini,
        },
        AgentConfig {
            id: "claude-desktop",
            name: "Claude Desktop",
            place: "Settings, Connectors, Add custom connector. No sign-in.",
            render: url_only,
        },
    ]
}

fn claude_code(url: &str) -> String {
    format!("claude mcp add --transport http --scope user rec {url}")
}

fn opencode(url: &str) -> String {
    format!("opencode mcp add rec --url {url} --global")
}

fn cursor(url: &str) -> String {
    format!(
        r#"{{
  "mcpServers": {{
    "rec": {{
      "url": "{url}"
    }}
  }}
}}"#
    )
}

fn codex(url: &str) -> String {
    format!(
        r#"[mcp_servers.rec]
url = "{url}""#
    )
}

fn vscode(url: &str) -> String {
    format!(
        r#"{{
  "servers": {{
    "rec": {{
      "type": "http",
      "url": "{url}"
    }}
  }}
}}"#
    )
}

fn gemini(url: &str) -> String {
    format!(
        r#"{{
  "mcpServers": {{
    "rec": {{
      "httpUrl": "{url}"
    }}
  }}
}}"#
    )
}

fn url_only(url: &str) -> String {
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::configs;

    #[test]
    fn every_snippet_is_the_url_and_nothing_secret() {
        let url = "http://127.0.0.1:47821/mcp";
        for config in configs() {
            let snippet = (config.render)(url);
            assert!(snippet.contains(url), "{}", config.name);
            let lower = snippet.to_ascii_lowercase();
            assert!(!lower.contains("bearer"), "{}", config.name);
            assert!(!lower.contains("token"), "{}", config.name);
            assert!(!lower.contains("authorization"), "{}", config.name);
        }
    }
}
