# Zack setup · v5

<!-- operations: docs -->

Connect to https://zack.example.test. The person approves in their browser. Keep passwords, tokens and codes out of chat. If your prompt includes `zp_…`, follow https://zack.example.test/a/pair instead. That prompt already carries approval.

## Shell (Node.js 24+)

```sh
curl -fsS https://zack.example.test/install.sh | sh && ~/.local/bin/zack connect --url https://zack.example.test --begin --wait 0
```

PowerShell: `irm -MaximumRedirection 0 https://zack.example.test/install.ps1 | iex`, then `& "$HOME\.local\bin\zack.cmd" connect --url https://zack.example.test --begin --wait 0`.

The first call exits with the approval link so buffered shell tools can show it. Share it immediately in progress and keep working in the same turn. The person opens it in their signed-in browser and clicks approve.

Run each continuation Zack prints using `~/.local/bin/zack` (PowerShell uses `& "$HOME\.local\bin\zack.cmd"`). Keep its profile, URL and code. Exit 10 means follow the next command in the same turn. Each wait is about 20 seconds. For a shorter tool timeout, add `--wait 0` to the approval check and leave five seconds between checks. If Zack asks for a fresh link or the person declines, report it once and stop. If someone opened the link with the wrong account, start a fresh request with `--new --wait 0` when asked. Use different `--profile` names for independent connections on one machine.

After approval, the printed `--finish` command installs standing instructions, hooks, the skill and the Code Mode MCP bridge, then prints the manual. It installs the runner on a personal machine. If setup is interrupted, rerun that command. Keep `--no-runner` on continuations if you used it when starting. New sessions get the tools. Use the CLI in this one.

Options: `--access read|work|admin` (the person decides), `--name "<text>"`, `--new` for fresh approval. `zack logout` ends the connection. `zack connect --remove` undoes harness setup. See [Persistent harness setup](setup/more.md#persistent-harness-setup).

## Other paths

- Remote MCP: https://zack.example.test/setup/mcp.md
- Chat app: https://zack.example.test/setup/chat.md
- Only HTTP: https://zack.example.test/setup/http.md
- Tokens for scripts and skill files: https://zack.example.test/setup/more.md

If you cannot connect, tell the person why in one sentence.
