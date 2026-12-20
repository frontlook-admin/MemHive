use clap::ValueEnum;
use memhive_core::{MemHiveError, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub(crate) enum Client {
    Cursor,
    #[value(alias = "codex-cli")]
    Codex,
    #[value(aliases = ["gemini-cli", "gemini-code-assist"])]
    Gemini,
    #[value(alias = "claude")]
    ClaudeDesktop,
    #[value(alias = "claude-cli")]
    ClaudeCode,
    #[value(aliases = ["github-copilot", "vscode"])]
    VsCode,
    CopilotCli,
}

impl Client {
    pub(crate) const ALL: [Self; 7] = [
        Self::Cursor,
        Self::Codex,
        Self::Gemini,
        Self::ClaudeDesktop,
        Self::ClaudeCode,
        Self::VsCode,
        Self::CopilotCli,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Cursor => "cursor",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::ClaudeDesktop => "claude-desktop",
            Self::ClaudeCode => "claude-code",
            Self::VsCode => "vs-code",
            Self::CopilotCli => "copilot-cli",
        }
    }

    pub(crate) fn json_container(self) -> Option<&'static str> {
        match self {
            Self::Codex => None,
            Self::VsCode => Some("servers"),
            Self::Cursor
            | Self::Gemini
            | Self::ClaudeDesktop
            | Self::ClaudeCode
            | Self::CopilotCli => Some("mcpServers"),
        }
    }
}

pub(crate) struct ServerSpec {
    pub executable: PathBuf,
    pub args: Vec<String>,
}

pub(crate) fn server_spec(workspace: Option<&Path>) -> Result<ServerSpec> {
    let executable = std::env::current_exe()?;
    let mut args = vec!["mcp".to_string(), "serve".to_string()];
    if let Some(workspace) = workspace {
        let workspace = std::path::absolute(workspace)?;
        if !workspace.is_dir() {
            return Err(MemHiveError::msg("MCP workspace must be a directory"));
        }
        args.push("--workspace".to_string());
        args.push(
            workspace
                .into_os_string()
                .into_string()
                .map_err(|_| MemHiveError::msg("MCP workspace path must be valid Unicode"))?,
        );
    }
    Ok(ServerSpec { executable, args })
}

pub(crate) fn json_server(client: Client, spec: &ServerSpec) -> Value {
    let mut server = json!({ "command": spec.executable, "args": spec.args });
    match client {
        Client::VsCode | Client::ClaudeCode => {
            server["type"] = json!("stdio");
        }
        Client::CopilotCli => {
            server["type"] = json!("local");
            server["tools"] = json!(["*"]);
        }
        Client::Cursor | Client::Codex | Client::Gemini | Client::ClaudeDesktop => {}
    }
    server
}

pub(crate) fn print(client: Client, workspace: Option<&Path>) -> Result<()> {
    let spec = server_spec(workspace)?;
    if matches!(client, Client::Codex) {
        println!(
            "[mcp_servers.miv]\ncommand = {}\nargs = {}",
            serde_json::to_string(&spec.executable)?,
            serde_json::to_string(&spec.args)?
        );
        return Ok(());
    }
    let container = client
        .json_container()
        .ok_or_else(|| MemHiveError::msg("Codex uses TOML MCP configuration"))?;
    let config = json!({ container: { "miv": json_server(client, &spec) } });
    println!("{}", serde_json::to_string_pretty(&config)?);
    Ok(())
}
