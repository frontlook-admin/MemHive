# Connect MemHive to your agent

Install MemHive, then run `memhive setup` and register the workspace with `memhive register <workspace>`. Generate a snippet from the installed binary:

```powershell
memhive mcp config codex
memhive mcp config cursor --workspace 'G:\Repos\Example Project'
```

The snippet uses the absolute path to the executable. Merge its `miv` entry into your client configuration and restart or reload the client.

| Local agent | Generator | Where to add the entry |
| --- | --- | --- |
| Cursor | `memhive mcp config cursor` | Workspace `.cursor/mcp.json` or user `~/.cursor/mcp.json` |
| Codex desktop and Codex CLI | `memhive mcp config codex` | `~/.codex/config.toml`. The CLI also accepts `codex mcp add miv -- memhive mcp serve`. [Codex MCP](https://developers.openai.com/codex/mcp) |
| Gemini CLI and Gemini Code Assist agent mode | `memhive mcp config gemini` | `~/.gemini/settings.json`. Gemini CLI also reads `.gemini/settings.json` in the workspace. [Gemini CLI](https://geminicli.com/docs/tools/mcp-server/), [Gemini Code Assist](https://docs.cloud.google.com/gemini/docs/codeassist/use-agentic-chat-pair-programmer) |
| Claude Desktop | `memhive mcp config claude-desktop` | On Windows, `%APPDATA%\Claude\claude_desktop_config.json`. [Claude Desktop local servers](https://modelcontextprotocol.io/docs/develop/connect-local-servers) |
| Claude Code CLI | `memhive mcp config claude-code` | Workspace `.mcp.json`. For user-wide registration, run `claude mcp add --scope user --transport stdio miv -- memhive mcp serve`. [Claude Code MCP](https://code.claude.com/docs/en/mcp) |
| GitHub Copilot in VS Code | `memhive mcp config vs-code` | Workspace `.vscode/mcp.json` or the user file opened by **MCP: Open User Configuration**. [VS Code MCP](https://code.visualstudio.com/docs/agent-customization/mcp-servers) |
| GitHub Copilot CLI | `memhive mcp config copilot-cli` | `~/.copilot/mcp-config.json`. The CLI also accepts `copilot mcp add miv -- memhive mcp serve`. [Copilot CLI MCP](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers) |
| Caveman and ultracave | Use the generator for the host agent | Keep the Caveman skill enabled and add the optional [miv skill](../skills/miv/SKILL.md) in the same host. |

For another local MCP client, set the server name to `miv`, choose **stdio**, set the command to the absolute path to `memhive.exe` or `memhive`, and pass `["mcp", "serve"]` as arguments. The server uses newline-delimited JSON-RPC, supports discovery and older initialization-based MCP versions, and accepts the previous Content-Length framing. [MCP stdio transport](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio)

## Project selection

For a single-project setup or a desktop agent that starts in a different directory, generate the snippet with `--workspace <absolute-path>`. For a shared client config, leave that argument out and have the agent pass the current absolute `workspace` or a registered `project_id` on each tool call. Without either, MemHive uses the server's working directory and reports unknown projects rather than guessing.

Ask the agent to run `knowledge_resolve_project` and `knowledge_resume`. The server also accepts previous dotted tool names, including `knowledge.resolve_project` and `knowledge.resume`.

Hosted agents such as browser-only Claude or Gemini and GitHub's hosted coding agent cannot launch a process on your PC. Use a local client for your existing knowledge root. A hosted runner would need its own MemHive installation and authorized access to a knowledge root.
