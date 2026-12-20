# Deployment

Build on Windows:

```powershell
cargo build --release --workspace
```

Install from the repository, then run:

```powershell
cargo install --path .\crates\memhive-cli --locked
memhive setup
```

Non-interactive:

```powershell
memhive setup --root "D:\Knowledge Root" --non-interactive
```

The knowledge root is user-selected. Paths may contain spaces or Unicode. Administrator rights are not required.

Generate the `miv` entry for your MCP client:

```powershell
memhive mcp config codex
```

See [agent setup](../../integrations/mcp/README.md) for client names, config locations, and project selection. The optional [miv skill](../../integrations/skills/miv/SKILL.md) works alongside Caveman in hosts that support skills.
