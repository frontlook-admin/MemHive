# Security

- Project knowledge is isolated by stable project ID.
- Filesystem helpers reject parent-directory escape.
- Automated command execution allowlists `git` only.
- Commands run as executable plus argument arrays. Knowledge text is never executed.
- `git push`, unrestricted `git add`, and destructive `git reset` are blocked.
- Markdown that appears to contain private keys or common token prefixes is rejected on write and reported by validation.
- The MCP server exposes knowledge tools only.
- Uninstall does not delete the knowledge repository.
