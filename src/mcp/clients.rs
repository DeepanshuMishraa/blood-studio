//! Copy-paste MCP config for the agents people actually use. Every snippet is just the
//! loopback URL. There is no token.

pub struct AgentConfig {
    pub name: &'static str,
    /// Logo, relative to the assets dir. Drawn white on a tile of `tint`.
    pub icon: &'static str,
    /// The logo tile's colour, top to bottom, after the agent's own brand.
    pub tint: [u32; 2],
    /// How it's added, in a word or two.
    pub via: &'static str,
    /// Where the snippet goes.
    pub place: &'static str,
    pub render: fn(&str) -> String,
}

pub fn configs() -> &'static [AgentConfig] {
    &[
        AgentConfig {
            name: "Claude Code",
            icon: "agents/claude-code.svg",
            tint: [0xe48c6a, 0xc8603c],
            via: "Terminal",
            place: "Run once in your terminal. Cue is added for every project.",
            render: claude_code,
        },
        AgentConfig {
            name: "Codex",
            icon: "agents/codex.svg",
            tint: [0x7b8dff, 0x4a3fd6],
            via: "Terminal",
            place: "Run once in your terminal. Codex saves it to ~/.codex/config.toml.",
            render: codex,
        },
        AgentConfig {
            name: "Cursor",
            icon: "agents/cursor.svg",
            tint: [0x3d3c36, 0x15150f],
            via: "mcp.json",
            place: "Add to ~/.cursor/mcp.json.",
            render: cursor,
        },
        AgentConfig {
            name: "OpenCode",
            icon: "agents/opencode.svg",
            tint: [0x4a4c55, 0x17181c],
            via: "opencode.json",
            place: "Add to ~/.config/opencode/opencode.json.",
            render: opencode,
        },
        AgentConfig {
            name: "Grok",
            icon: "agents/grok.svg",
            tint: [0x333333, 0x050505],
            via: "Terminal",
            place: "Run once in your terminal. Grok saves it to ~/.grok/config.toml.",
            render: grok,
        },
        AgentConfig {
            name: "Antigravity",
            icon: "agents/antigravity.svg",
            tint: [0x46c8c0, 0x3a6ff0],
            via: "mcp_config.json",
            place: "In the agent panel, open MCP Servers, then Manage MCP Servers, then View raw config.",
            render: antigravity,
        },
    ]
}

fn claude_code(url: &str) -> String {
    format!("claude mcp add --transport http --scope user cue {url}")
}

fn codex(url: &str) -> String {
    format!("codex mcp add cue --url {url}")
}

fn cursor(url: &str) -> String {
    format!(
        r#"{{
  "mcpServers": {{
    "cue": {{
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
    "cue": {{
      "type": "remote",
      "url": "{url}",
      "enabled": true
    }}
  }}
}}"#
    )
}

fn grok(url: &str) -> String {
    format!("grok mcp add --transport http cue {url}")
}

fn antigravity(url: &str) -> String {
    format!(
        r#"{{
  "mcpServers": {{
    "cue": {{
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
