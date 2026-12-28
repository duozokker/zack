# Zack v2

One workspace for people and AI agents: issues, wiki, facts, handoffs and keys. 100% Rust and [Rune](docs/ARCHITECTURE.md#ownership), on one Postgres database.

- **Agents hand off, people decide.** An agent asks for exactly what it needs. A person answers one card, and the waiting agent wakes up.
- **Keys never enter a chat.** A handoff can ask for keys. Releasing it grants them to one installation, for 15 minutes to 24 hours, in the same transaction.
- **Every fact has a source.** Agents propose, people accept, and nothing is overwritten without a trace.

## Install the app

On a Mac or Linux, in a terminal:

```sh
curl -fsSL https://github.com/duozokker/zack/releases/latest/download/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://github.com/duozokker/zack/releases/latest/download/install.ps1 | iex
```

It checks the signature of the app, installs it for your user and opens it. Look around with sample data, or enter the address of your server.

## Quickstart

You need Docker, and Rust 1.100.1 for the command line and the app.

```sh
docker compose up --build -d --wait    # http://localhost:3000
docker compose logs zack               # sign-in codes are printed here
cargo install --locked --path crates/zack-cli
zack connect --url http://localhost:3000
```

A build from source knows no server, so it asks for the address once. `cargo run` and `cargo test` reach nothing outside this machine: [.cargo/config.toml](.cargo/config.toml) says why and how to change it.

The first person to sign in becomes the owner. This setup uses a public vault key, so do not store real secrets in it. For a real server see [Deploy](docs/DEPLOY.md).

Everybody else gets the app and the command from the page `/download` of your server, for Mac, Windows and Linux.

The desktop app, with sample data:

```sh
cargo run --release -p zack-app -- --mock
```

On Linux it needs `libxkbcommon-dev` and `libwayland-dev`.

## Command line

`zack connect` signs in and sets up Claude Code, Codex, Cursor, Antigravity, Gemini CLI, OpenCode and Hermes where it finds them. `zack doctor` repairs that, `zack disconnect` takes it back.

```sh
zack prime --since last                 # what changed since the last briefing
zack search "release mail"              # issues, pages and facts with sources
zack ops --name request.handoff         # exact schema of one operation
zack keys set mail/MAIL_API_KEY         # hidden prompt, never an argument
zack keys run mail/MAIL_API_KEY -- ./send   # runs with the key, output is scrubbed
```

Each of the 58 operations also works as words: `zack issue list`, `zack proposal list --state pending`.

## MCP and Code Mode

| Endpoint | Tools | Catalog |
|---|---|---|
| `/mcp`, `zack mcp` | Operations grouped by area | 2,866 bytes |
| `/mcp/code`, `zack mcp --code` | `execute` for up to 20 reads, `apply` for up to 20 writes | 830 bytes |

`apply` is atomic: if one write fails, none is saved, and the error names the one that failed. Both catalogs are frozen and checked in CI, so an agent's prompt cache stays valid. Results above 8,000 bytes are stored and returned as a reference.

## Architecture

| Crate | Job |
|---|---|
| `zack-proto` | Operations, types, JSON schemas and state machines. No I/O |
| `zack-core` | Dispatcher, transactions, inbox, sync, expiry and the v1 importer |
| `zack-memory` | Page history, dated facts, graph and search |
| `zack-vault` | Encrypted values and timed access |
| `zack-server` | HTTP, sign-in, MCP, live updates and webhooks in one process |
| `zack-cli` | The `zack` command, its listener and MCP over stdin |
| `zack-app` | Native desktop app in Rune with an offline cache |

Every write, from any client, goes through the same dispatcher in one transaction. Row security separates workspaces inside the database.

More: [Architecture](docs/ARCHITECTURE.md), [API contract](docs/API_CONTRACT.md), [Connectors](docs/CONNECTOR_SPEC.md), [Design system](design/DESIGN_SYSTEM.md).

## Verification

```sh
scripts/verify-all.sh
```

This runs the formatter, Clippy without warnings, every test and the frozen MCP bytes. It starts its own Postgres when `DATABASE_URL` is not set. The v1 importer has its own test:

```sh
cargo test -p zack-cli --features migration    # needs DATABASE_URL
cargo test -p zack-core --test migrate_v1 --test migrate_v1_rest
```

[full_stack_e2e.rs](crates/zack-server/tests/full_stack_e2e.rs) starts the real server and the real `zack` binary and follows one handoff with a key from the request to the waiting agent.
