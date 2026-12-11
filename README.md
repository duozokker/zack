![Zack](docs/brand/banner.png)

# Zack

Zack is a task board and wiki for a small team that works with AI agents. People and agents share one board, one wiki and one history: every change is recorded with who made it, and changes to tasks, wiki pages and ideas can be reverted from the history while nothing newer has changed the same record.

You run the server yourself, with Postgres; it serves the web app and the MCP endpoint. The desktop app for macOS, Windows and Linux and the command-line tool are clients of that server. The interface is in English, with German as a second language each person can choose.

![Zack: one shared brain for your team and every agent](docs/video/preview.webp)

|                   Handovers between people and agents                   |                     Blockers in one click                      |                   Setting up an agent with one prompt                   |
| :---------------------------------------------------------------------: | :------------------------------------------------------------: | :---------------------------------------------------------------------: |
| ![Handovers between people and agents](docs/video/handoff-preview.webp) | ![A blocker that wakes the agent](docs/video/ask-preview.webp) | ![Setting up an agent with one prompt](docs/video/connect-preview.webp) |

The films and screenshots show an invented demo workspace. [How the films are made](docs/VIDEO.md).

| Web app                                                       | Desktop app                                              |
| ------------------------------------------------------------- | -------------------------------------------------------- |
| ![Today in the web app](apps/web/docs/screens/heute-1440.jpg) | ![Today in the desktop app](apps/desktop/docs/today.png) |

More [web screens on desktop and phone](apps/web/docs/screens/README.md) and [desktop app screens](apps/desktop/README.md#what-is-native).

## Try it with Docker

You need Docker with Compose. Nothing else, and no accounts.

```sh
git clone https://github.com/duozokker/zack.git && cd zack
export BETTER_AUTH_SECRET="$(openssl rand -base64 32)"
docker compose up --build -d
```

Open http://localhost:3000 and sign in as `you@example.test`. Zack does not send the sign-in mail; it prints it to the log, with the code and the link:

```sh
docker compose logs zack | grep -A6 "Zack mail"
```

The first person to sign in owns the workspace and can invite others from **Team**. To sign in with other addresses, set `ZACK_ALLOWED_EMAILS` (comma-separated) before `docker compose up`. `docker compose down` stops Zack; `docker compose down -v` also deletes its data.

Printing mails to the log (`ZACK_MAIL_LOG=1` in `compose.yml`) works only while no mail account is configured and Zack's address is `localhost`. Keep the port bound to `127.0.0.1` as the compose file does, and do not put this setup behind a proxy or open it to a network: the log holds every sign-in code. For a server other people reach, remove the switch and follow [Deploy Zack](docs/deploy.md): it needs a mail account with [Resend](https://resend.com) and a public HTTPS address.

## Connect an agent

Open **Agents** and press **Copy prompt**, then paste the prompt into your agent (Claude Code, Codex, Cursor, Gemini CLI or any other). The prompt carries a single-use code. The agent connects to Zack, installs the Zack skill and the MCP server and, on your own computer, the background worker. No API key changes hands. [How connecting works](docs/connect.md).

Other ways in:

- **MCP**: `https://<your-zack>/mcp`, or `/mcp/readonly`. Clients sign in with OAuth. [MCP without a shell](docs/setup/mcp.md)
- **CLI**: `curl -fsS https://<your-zack>/install.sh | sh`, then `~/.local/bin/zack connect --url https://<your-zack>`. [CLI readme](packages/cli/README.md)
- **HTTP**: every operation is `POST /api/v1/op/<name>`. [Plain HTTP](docs/setup/http.md)

Agents work under rules the server enforces: tasks an agent creates for a person are drafts until that person approves them, edits to text a person wrote become suggestions, closing a task needs a line of evidence, and every write lands in the history, where changes to tasks, wiki pages and ideas can be reverted while nothing newer has changed the same record.

## Build the desktop app

You need Rust 1.99 or later and a native linker; CI uses 1.100.1.

```sh
cd apps/desktop
cargo run --locked -- --mock   # demo data, no server needed
cargo run --locked             # asks for your Zack address and signs in with an e-mailed code
cargo test --locked
```

Builds you make yourself have no update feed: install new versions by hand. The desktop readme covers packaging and releases.

## Develop

```sh
bun install --frozen-lockfile
cp .env.example .env       # set BETTER_AUTH_SECRET and ZACK_DEV_OTP=424242
bun run dev:db             # Postgres in Docker on 127.0.0.1:54417
bun run dev                # http://localhost:4310
bun scripts/seed-demo.ts   # optional: the German demo workspace from the screenshots
```

Every capability is one operation in `packages/core/src/ops`; the REST API, the MCP tools, the CLI and the typed client are generated from it, so agents can do everything the interface can. [CONTRIBUTING.md](CONTRIBUTING.md) explains the checks and how changes reach both apps.

| Path              | What                                                                    |
| ----------------- | ----------------------------------------------------------------------- |
| `packages/core`   | Data model, operations, text rules, background AI                       |
| `apps/web`        | Web app (TanStack Start), REST API, MCP server, Slack endpoints         |
| `packages/cli`    | The `zack` command-line tool                                            |
| `packages/client` | Typed client for the REST API                                           |
| `packages/i18n`   | English and German texts for both apps                                  |
| `apps/desktop`    | Desktop app in Rust, built on [Rune](https://github.com/anomalyco/rune) |
| `docs`            | Guides; start at [docs/README.md](docs/README.md)                       |

## What needs your own keys

Without any keys Zack runs the board, wiki, inbox, history, agent connections and the desktop app; owners turn on time tracking, ideas and the portfolio under **Settings → Areas**. Some parts need an account of your own:

| For                                                  | You need                                                                                                                     |
| ---------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| Sign-in mails on a public server                     | A [Resend](https://resend.com) account                                                                                       |
| Turning transcripts and voice memos into draft tasks | An Anthropic API key; transcription also needs Mistral, OpenAI or Cloudflare                                                 |
| Slack, Google Meet                                   | Your own Slack app and Google project ([Slack](docs/integrations/slack.md), [meetings](docs/integrations/meetings-setup.md)) |
| Desktop releases with in-app updates                 | Your own Ed25519 update key ([desktop readme](apps/desktop/README.md#releases))                                              |

Release builds from this repository are not notarised for macOS or signed for Windows, so both systems ask for confirmation on first start.

## Documentation

- [Documentation index](docs/README.md)
- [What Zack does](docs/overview.md), part by part
- [Deploy Zack](docs/deploy.md) for a team
- [Contributing](CONTRIBUTING.md), [security policy](SECURITY.md), [code of conduct](CODE_OF_CONDUCT.md)

Zack is released under the [MIT License](LICENSE). It includes work by others under their own licences; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
