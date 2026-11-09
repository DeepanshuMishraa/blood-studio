//! Copy-paste MCP config for the agents people actually use. Every snippet is just the
//! loopback URL. There is no token.

pub struct AgentConfig {
    pub name: &'static str,
    /// Logo, relative to the assets dir.
    pub icon: &'static str,
    /// Where the snippet goes.
    pub place: &'static str,
    pub render: fn(&str) -> String,
}

pub fn configs() -> &'static [AgentConfig] {
    &[
        AgentConfig {
            name: "Claude Code",
            icon: "agents/claude-code.svg",
            place: "Run in your terminal. Adds Rec for every project.",
            render: claude_code,
        },
        AgentConfig {
            name: "Codex",
            icon: "agents/codex.svg",
            place: "Run in your terminal. Saved to ~/.codex/config.toml.",
            render: codex,
        },
        AgentConfig {
            name: "Cursor",
            icon: "agents/cursor.svg",
            place: "Add to ~/.cursor/mcp.json",
            render: cursor,
        },
        AgentConfig {
            name: "OpenCode",
            icon: "agents/opencode.svg",
            place: "Add to ~/.config/opencode/opencode.json",
            render: opencode,
        },
        AgentConfig {
            name: "Grok",
            icon: "agents/grok.svg",
            place: "Run in your terminal. Saved to ~/.grok/config.toml.",
            render: grok,
        },
        AgentConfig {
            name: "Antigravity",
            icon: "agents/antigravity.svg",
            place: "Agent panel, MCP Servers, Manage MCP Servers, View raw config.",
            render: antigravity,
        },
    ]
}

fn claude_code(url: &str) -> String {
    format!("claude mcp add --transport http --scope user rec {url}")
}

fn codex(url: &str) -> String {
    format!("codex mcp add rec --url {url}")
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

fn opencode(url: &str) -> String {
    format!(
        r#"{{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {{
    "rec": {{
      "type": "remote",
      "url": "{url}",
      "enabled": true
    }}
  }}
}}"#
    )
}

fn grok(url: &str) -> String {
    format!("grok mcp add --transport http rec {url}")
}

fn antigravity(url: &str) -> String {
    format!(
        r#"{{
  "mcpServers": {{
    "rec": {{
      "serverUrl": "{url}"
    }}
  }}
}}"#
    )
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
