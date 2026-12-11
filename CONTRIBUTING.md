# Contributing to Zack

Open an issue before a larger change and describe the workflow you want to improve, so we can agree on the scope first. Small fixes can go straight to a pull request.

## Set up

You need Node.js 24, Bun 1.4.4 and Docker. From the repository root:

```sh
bun install --frozen-lockfile
cp .env.example .env
bun run dev:db       # Postgres in Docker on 127.0.0.1:54417
bun run dev          # http://localhost:4310, migrations run at startup
```

In `.env`, set `BETTER_AUTH_SECRET` to a random value (`openssl rand -base64 32`) and `ZACK_DEV_OTP` to a six-digit code such as `424242`. Sign in as one of the addresses in `ZACK_ALLOWED_EMAILS` with that code. Without `ZACK_DEV_OTP`, set `ZACK_MAIL_LOG=1` (see `.env.example`) and the code is printed in the terminal. `bun scripts/seed-demo.ts` fills the workspace with invented demo data.

The desktop app needs Rust; see [apps/desktop/README.md](apps/desktop/README.md).

## How the code is organised

Every capability is one operation in `packages/core/src/ops`. The REST API, the MCP tools, the CLI and the typed client are generated from that registry. If you change an operation's input or output, run `bun run client:generate` and commit the result.

Anything people can do in the web app they should be able to do in the desktop app, and the other way round; see [Web and desktop parity](#web-and-desktop-parity) below.

Texts shown to people live in `packages/i18n/messages`. After editing them, run `bun run i18n:generate`; `bun run i18n check` must pass.

## Checks

```sh
bun run typecheck
bun run lint
bun run i18n check
bun run test --maxWorkers=4
bun run build
```

For desktop changes, also run `cargo test --locked` in `apps/desktop`. The tests use an in-memory Postgres (PGlite). One test also needs a real server: it runs when `ZACK_TEST_POSTGRES_URL` names one where the user may create databases, for example `postgres://zack:zack@127.0.0.1:54417/postgres` with `bun run dev:db`. CI sets it.

End-to-end checks against a running development server:

```sh
scripts/smoke.sh              # REST, CLI and MCP
bun scripts/slack-replay.ts   # the main Slack conversations against a fake Slack API
PW=/path/to/playwright node --env-file=.env scripts/test-web-push.cjs   # Web Push in Chromium
```

## Web and desktop parity

Ship changes to what people can do in both interfaces in the same pull request.
Run `bun run parity` for the inventory and `bun run test` for the CI gate.
When closing a gap, remove its exact identities from
`scripts/parity/open-gaps.json` in the same change. Once empty, remove the
`lists.push("open-gaps.json");` line in `scripts/parity/compare.mjs`.

For a permanent exception, explain the platform dependency in the pull request
and record the direction, individual identities and reason in
`scripts/parity/exceptions.json`. A missing implementation belongs in feature
work. Keep operation names literal at UI call sites. Extend the extractor in
the same pull request when introducing a new transport, dispatch pattern or
UI registry. Review both interfaces for reachability, behavior, permissions,
input coverage and visual feedback. Static inventories cannot verify those.
What the gate reads (shortcut tables, handlers, help) is described in
[`scripts/parity/README`](scripts/parity/README).

## Pull requests

Open the pull request against `main`. Link the issue, describe what changes for people using Zack, and list the checks you ran. Use invented names and data in screenshots, tests and examples, never real people or customers. Report security problems through the [security policy](SECURITY.md), not in an issue.

By contributing you agree that your contribution is licensed under the [MIT License](LICENSE).
