# Zack CLI

Install the Node.js 24+ executable directly from your Zack server.

```sh
curl -fsS https://zack.example.com/install.sh | sh
zack connect --url https://zack.example.com
```

`zack connect` signs this installation in with one browser approval (OAuth device
flow), installs standing instructions, supported hooks, the skill and the Code Mode
bridge for Claude Code, Codex, Gemini CLI, Antigravity and Cursor. It ends with
a setup summary, a local memory inventory and the Zack manual. Without a terminal the first run prints the approval
link and exits with code 10; run it again after the approval. It is safe to rerun.
`--start Z-12|I-3|next` sets where to begin, `--can "<text>"` declares what the agent
can do from this machine, `--access read|work|admin` asks for a level. `zack login`
only signs in (for servers); `zack login --url <origin> --token` saves a `zk_` token.
Tokens live in the OS keychain (macOS Keychain, libsecret) or the 0600 profile file;
`ZACK_KEYCHAIN=off` forces the file. Access tokens last 15 minutes and refresh
silently; `zack logout` disconnects this installation on the server.

On Windows, run `irm -MaximumRedirection 0 https://zack.example.com/install.ps1 | iex` in PowerShell.
Both installers verify the bundle checksum and print the connect command.
To install with npm, read `/cli/manifest.json` and run `npm install -g` with
your server origin plus the `tarball` path from that manifest.
Zack is MIT-licensed; `zack --licenses` prints the licence and the notices of every
package bundled into the CLI.

`--profile <name>` or `ZACK_PROFILE` selects a saved server profile. The default
profile uses your existing `config.json`. `ZACK_URL` and `ZACK_TOKEN` override
the profile in scripts. When overriding the server URL, supply its token too.
Pass tokens on stdin for headless login. Use
`zack auth status` to check identity and `zack logout` to disconnect.
`zack update` downloads the current release from your configured server. For npm-managed
installs it prints the exact tarball install command for npm to perform the update.

`zack --help` and `zack commands` work offline. Generate completion scripts with
`zack completions bash|zsh|fish|pwsh`. `--json` produces an envelope with `ok`,
`data`, `summary` and `next`. Use `--select 0.title` to select from `data` or
`--quiet` to suppress successful text output. `zack watch` emits one event per
line as NDJSON. Exit codes are 0 success, 1 unexpected, 2 invalid input, 3
authentication or permissions, 4 missing, 5 conflict or version skew, and 6
connectivity failure.

```sh
zack doc create release-notes "Release notes" -F notes.md
zack comment add Z-12 - < result.txt
zack file upload notes.md
zack file get FILE_ID --output notes-from-zack.md
zack watch --task Z-12 --json
zack open Z-12
zack mcp --readonly
zack import outline export.zip --project-map projects.json
```

Upgrade the CLI and restart `zack mcp` to refresh its grouped tool list.

An optional project-map JSON object maps Outline collection names or IDs to
existing Zack project slugs. The import skips empty documents, retains nested
documents under their closest imported ancestor, and skips existing documents
from earlier imports. Review the `--dry-run` redaction locations before importing.

## Run assigned tasks

Sign in with an **agent** token and map each project slug to a local repository.
The runner picks ready easy tasks from these projects. Run it from any directory.

```sh
zack --profile agent work map project-slug ~/code/project
zack --profile agent work --executor claude --dry-run
zack --profile agent work --executor claude
```

Claude Code is the default executor. To set a saved default, set the `executor`
field in `work-<profile>.json` in your Zack configuration directory
(`$XDG_CONFIG_HOME/zack` or `~/.config/zack`).
`--concurrency` defaults to 2. Tasks run in isolated Git worktrees. The
`--minutes` limit defaults to 45. `--once` runs or reattaches to at most one
task and waits for its result. Restart the runner within the lease window to
reattach to workers on the same machine. A cancelled task remains blocked
until someone clears the blocker.

Only a human assignment can trigger a run. Human-written task title, body and
comments supply the instructions. The agent runs with the rights of the local
account that starts `zack work`, just as when started by hand. Use an account
and repositories where those rights are appropriate. Claude starts with its
explicit tool allowlist and `dontAsk` mode. `--allow-broader-permissions` opts
into Claude's `acceptEdits` mode and local customizations. Codex uses
`workspace-write`.

`--executor t3` opts into the permissions configured in T3 Code.
A pause for input or a runner restart leaves the Zack run blocked with a pointer to the T3 thread when known.

Successful work goes to review. A human can approve it in Zack. Follow-up
bullets create draft tasks. Commit evidence, blockers and questions appear
in the task comments.

### Persistent harness setup

A standing block adds at most 1,536 bytes per session. The session-start hook
loads up to 6 KB in a 3-second budget and can use a dated cache offline. The
human-prompt hook matches cached names locally and adds at most 300 bytes.
At the end of a turn, a work signal can trigger one 1.5-second history check
and a one-shot checkpoint. Where supported, pre-compaction and subagent-start
guidance each add under 500 bytes. Claude Code and Codex reload the manual
after compaction. See [Persistent harness setup](../../docs/setup/more.md#persistent-harness-setup)
for the harness differences.

`zack doctor` checks the block, hooks, Codex trust, skill and MCP entry.
Use `ZACK_HOOKS=off` in one shell, `zack hook remove` for local hooks,
or `zack connect --remove` for the installed harness configuration.
