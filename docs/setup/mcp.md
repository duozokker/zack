# Zack setup: MCP without a shell

If you can run code, add a remote MCP server named `zack` with Streamable HTTP at https://zack.example.test/mcp/code and no headers. Code Mode has two tools, `search` and `execute`, in under 1 KB of definitions; the grouped tools at https://zack.example.test/mcp cost up to about 60 KB of context (all levels; about 19 KB read-only) and are the fallback for clients that cannot run code. Your client finds the sign-in itself (OAuth: protected resource metadata, Client ID Metadata Document or dynamic registration, PKCE) and opens the approval page. Show the sign-in link immediately if your client prints one. Let the client finish OAuth after the browser confirmation without asking for a chat reply. If it cannot sign in or the approval expires, say so once and stop. For reads only, use https://zack.example.test/mcp/readonly.

- Claude Code: `claude mcp add --transport http zack https://zack.example.test/mcp/code`, then `/mcp` and choose zack to sign in.
- Codex: `codex mcp add zack --url https://zack.example.test/mcp/code`, then `codex mcp login zack`.
- Cursor `~/.cursor/mcp.json`: `{"mcpServers":{"zack":{"url":"https://zack.example.test/mcp/code"}}}`.

Then call `execute` with `{"code":"return await zack.prime({ since: 'last' })"}`; `search` with `{"query":"task"}` finds signatures, and `{"code":"return await zack.docs.get({ name: 'code-mode' })"}` reads the guide. Declarations: https://zack.example.test/api/v1/types.d.ts. On the grouped `/mcp`, call `zack_prime` with `{"action":"prime","since":"last"}` and `zack_docs` with `{"action":"get","name":"skill"}`.
