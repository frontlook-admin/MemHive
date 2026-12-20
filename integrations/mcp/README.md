# Connect MemHive to your agent

Install MemHive, then run `memhive setup` and register the workspace with `memhive register <workspace>`. Setup installs the `miv` skill and merges the `miv` MCP server into detected local agents.

```powershell
memhive setup
memhive install
memhive install --only cursor --mcp --skill
memhive mcp config codex
```

`memhive install` writes the skill once to the shared roots that agents already read:

- `~/.agents/skills/miv` for Cursor, Codex, Gemini CLI, VS Code, and similar hosts
- `~/.claude/skills/miv` for Claude Code

MCP cannot share one file. The installer merges only the `miv` entry into each detected client and leaves unrelated servers in place. `memhive mcp config <client>` still prints a snippet for a manual merge. Reload the client after install.

| Local agent | Install target |
| --- | --- |
| Cursor | User `~/.cursor/mcp.json` |
| Codex desktop and Codex CLI | `~/.codex/config.toml` |
| Gemini CLI and Gemini Code Assist agent mode | `~/.gemini/settings.json` |
| Claude Desktop | `%APPDATA%\Claude\claude_desktop_config.json` when that file exists, plus detected Local Claude configs |
| Claude Code CLI | User `~/.claude.json` |
| GitHub Copilot in VS Code | User MCP file opened by **MCP: Open User Configuration** |
| GitHub Copilot CLI | `~/.copilot/mcp-config.json` |
| Caveman and ultracave | Same host skill roots and MCP config as the host agent |

Shared user MCP configs omit `--workspace`. Pass the current absolute `workspace` or a registered `project_id` on each tool call. For a one-off snippet aimed at a single project, generate `memhive mcp config <client> --workspace <absolute-path>`.

For another local MCP client, set the server name to `miv`, choose **stdio**, set the command to the absolute path to `memhive.exe` or `memhive`, and pass `["mcp", "serve"]` as arguments. The server uses newline-delimited JSON-RPC, supports discovery and older initialization-based MCP versions, and accepts the previous Content-Length framing. [MCP stdio transport](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio)

## Project selection

Without `workspace` or `project_id`, MemHive uses the server's working directory and reports unknown projects rather than guessing.

Ask the agent to run `knowledge_resolve_project` and `knowledge_resume`. The server also accepts previous dotted tool names, including `knowledge.resolve_project` and `knowledge.resume`.

Hosted agents such as browser-only Claude or Gemini and GitHub's hosted coding agent cannot launch a process on your PC. Use a local client for your existing knowledge root. A hosted runner would need its own MemHive installation and authorized access to a knowledge root.
