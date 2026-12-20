use clap::ValueEnum;
use memhive_core::{MemHiveError, Result};
use serde_json::json;
use std::path::Path;

#[derive(Clone, Copy, ValueEnum)]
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

pub(crate) fn print(client: Client, workspace: Option<&Path>) -> Result<()> {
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
    if matches!(client, Client::Codex) {
        println!(
            "[mcp_servers.miv]\ncommand = {}\nargs = {}",
            serde_json::to_string(&executable)?,
            serde_json::to_string(&args)?
        );
        return Ok(());
    }
    let mut server = json!({ "command": executable, "args": args });
    let config = match client {
        Client::VsCode => {
            server["type"] = json!("stdio");
            json!({ "servers": { "miv": server } })
        }
        Client::CopilotCli => {
            server["type"] = json!("local");
            server["tools"] = json!(["*"]);
            json!({ "mcpServers": { "miv": server } })
        }
        Client::ClaudeCode => {
            server["type"] = json!("stdio");
            json!({ "mcpServers": { "miv": server } })
        }
        _ => json!({ "mcpServers": { "miv": server } }),
    };
    println!("{}", serde_json::to_string_pretty(&config)?);
    Ok(())
}
