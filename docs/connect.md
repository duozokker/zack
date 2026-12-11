# Agent connections

<!-- operations: connection -->

An agent connects with one pasted prompt. The person copies it on the Agents page, pastes it into the agent, and approves in Zack with one browser click. The agent completes setup in the same turn. Zack is its own OAuth 2.1 authorization server (Better Auth `oauth-provider`, `mcp` and `cimd` plugins) and `/mcp` is the protected resource.

## How an agent gets in

1. **Copy prompt** on the Agents page, or give the agent the general link `https://<host>/a`. Both use browser approval. An agent already connected on the machine can reuse its connection.
2. **Preapproved code** from `connection.pair` is still supported. It belongs to the signed-in person who issued it, expires after ten minutes, and works once. The agent reads `/a/pair` and exchanges the code through the `ZACK_PAIRING_CODE` environment variable or one `POST /api/v1/pair` request. The server lists and announces the connection once the exchange succeeds. The code is a secret and stays out of URLs and command arguments.
3. **A personal `zk_` token** is for scripts (`/setup/more.md`).

The human gives the agent one link, `https://<host>/a`. Fetch tools get plain text: what Zack is, the CLI one-liner, the MCP address, the HTTP fallback, what changes on this machine and the standing block for harnesses Zack cannot set up. A browser navigation (`Sec-Fetch-Mode: navigate`, or `Upgrade-Insecure-Requests` with an HTML `Accept`) gets the same text as an HTML page with a link to the Agents page, signed in or not, because some agents use a real browser; anything else gets the plain text. `/a/Z-12`, `/a/I-3` and `/a/next` add a starting point that `zack connect --start` opens after `prime`.

- **CLI agents** run `zack connect --begin --wait 0`. It registers this installation as an OAuth client, asks for a device code (RFC 8628), prints the link to Zack’s consent page and exits. The agent shows the link in progress and runs the printed `--resume` command with the same profile, URL and public user code. A fresh request replaces the pending request for that profile. Use separate profiles for simultaneous independent connections. After approval, the agent runs the printed `--finish` command in the same turn. It installs the skill, registers `zack mcp --code` (a stdio bridge to Code Mode, `/mcp/code`) with Claude Code, Codex and Cursor, and prints `prime`. Code Mode is the default because its two tools take under 1 KB of context against up to about 60 KB for the grouped `/mcp`. `zack login` does only the sign-in.
- **MCP clients** that speak OAuth (Claude Code, Codex, Cursor, MCP SDKs, chat connectors) add `https://<host>/mcp/code` when they run code, otherwise `https://<host>/mcp`; both are the same protected resource. A 401 points them to `/.well-known/oauth-protected-resource/mcp`; they use a Client ID Metadata Document or dynamic registration, PKCE, and the same consent page.
- **Plain HTTP** agents run the device flow with curl; see `/setup.md`.

One approval per machine: the CLI keeps the grant (keychain or 0600 file) and every later session there, in any harness, reuses it. The approval page preselects **Ohne Ende** (No end date). A machine unused for 30 days loses its refresh token and asks again. Each machine is one line under Agents → **Verbunden** (Connected). Use **Trennen** (Disconnect) for one connection, **Alle trennen** (Disconnect all) for every connection you approved, or `zack logout` for the current CLI connection.

Each connection carries capabilities in plain words ("Shell auf devbox", "Browser mit deinen Logins", "Computer bedienen"). `zack connect` declares a shell on the machine and the harnesses it found, plus every `--can "<text>"`; the agent may update its own list, the human edits it under Agents. The human sees the list under Agents, the agent sees its own in `me`.

Each approval is bound to its exact grant (the SHA-256 of its device code or authorization code); a refresh token belongs to the approval current when it was made. Tokens are minted only while that same connection is live, so a replacement approval never inherits an older grant. Access tokens are JWTs for the audience `https://<host>/mcp`, valid 15 minutes. Refresh tokens rotate on every use and expire after 30 days unused. Every request looks up the connection row, so disconnecting or lowering access takes effect on the next call.

## The consent page

The person who opens the link first and is signed in decides; nobody else can open it afterwards. The page shows what the agent claims (name, machine, IP, browser string; marked **nicht geprüft** (unverified) unless a verified HTTPS client ID proves the host), the code, and a warning: **Nicht von dir gestartet? Dann Ablehnen.** (If you did not start this, decline it.) The human picks which agent this is (new or an existing one of theirs, preselected when the same installation or a same-named idle agent connected before), what it may do (preselected: what it asked for, at most **Mitarbeiten** (Work)) and for how long (1, 30, 90 days or open-ended). **Ablehnen** (Decline) and **Verbinden** (Connect) have equal prominence. A link opened in a browser without a session goes to sign-in and back. If it was opened with the wrong account, have the agent start a fresh approval, then open the new link in the intended account’s browser. On another device, enter the code under Agents → **Code eingeben** (Enter code).

## Access levels

Scopes are namespaced strings stored on the connection and checked in one place (`permits` in `@zack/core/access`) for REST, MCP and the CLI. Levels nest:

| Level | Scope | Allows |
| --- | --- | --- |
| Nur lesen (Read only) | `zack:read` | read operations |
| Mitarbeiten (Work) | `zack:work` | plus writes |
| Alles, auch Löschen (Full access, including deletion) | `zack:admin` | plus destructive operations, including moving a task to the trash |

A call above the level fails with `forbidden` and names the level it needs. The MCP tool list and `GET /api/v1/ops` show only what the connection may call. `zk_` API tokens and browser sessions carry no scopes and keep full access of their actor. `/mcp/readonly` still limits any credential to reads.

## Operations

- `connection.pair` makes a copied prompt's code: a signed-in person in the Zack app only, never a token or an agent.
- `connection.request` and `connection.decide` drive the consent page. They run only for a signed-in person in the Zack app; agents can never approve themselves.
- `connection.list` shows connections: an agent sees its own, the owner sees all, others see the ones they approved.
- `connection.update` changes access, duration, capabilities (an agent may set its own) or whose work the agent's runner starts (`workFrom`: `owner`, the default for an agent made by connecting, or `anyone`); `connection.revoke` disconnects one, or with `all: true` every connection you approved. Only the approver or the workspace owner may change a connection.

Why a token cannot approve: pairing and approving put a new agent into someone's name, so only the app the person signed in to may do it, never a credential that can be handed on. The signed-in app is the web app on its browser session, or the desktop app on its app session: a `zk_` token that only the desktop's own email-code sign-in returns, never a browser session, a sign-in link, an invitation or a token of any kind, and that `token.create` cannot produce. An app session carries what a personal token of that person carries, plus `connection.pair`, `connection.request` and `connection.decide`; on the MCP endpoints it never gets those three. It appears in the token list as "Desktop-App · <device>"; revoking it signs the desktop app out at once, and 30 days without use end it (a dry run does not count as use). The desktop app decides the codes agents show; a browser authorization from an MCP client returns to that client through the browser, so it is approved there. A token a person created and handed to an agent, every agent token and every MCP request stay refused, and agents' catalogs never list these operations.

Every approval, change and disconnect is an audited event on `agent_connection`. The approver's workspace owners get an Inbox item for each new connection. No token, code or secret appears in events, Inbox items or pages.

## Threat model

- A preapproved code from the pairing API is a bearer secret. The model provider and the agent's transcript see it, and so does anyone the prompt is forwarded to. What bounds it: one use, ten minutes, Mitarbeiten (no delete, no admin) by default, bound to the person who copied it, the new connection shown under Agents, and an Inbox record. Zack keeps only its SHA-256. A second use ends the connection the first one made and tells its owner once (Inbox and push), the same reaction as a replayed refresh token; the second caller gets nothing, and later uses change nothing. Codes carry 192 random bits. The exchange takes ten tries a minute per address (the last X-Forwarded-For entry, the one the hosting proxy added) and 600 a minute in all, counted before any database work, and reads at most 4,000 bytes of body. A person can hold at most 20 unused codes. Sharing a preapproved code exposes that access for ten minutes. The Agents page copies a reusable prompt without a code.

- Where the code persists: never in a URL, so no access log holds it, and never in process arguments, which other users of the machine can list. An agent's own shell history may keep the command with the code; that is accepted, since the code works once and for ten minutes and its transcript has it anyway.
- The pasted host is trusted: its install script runs as the local user before any code is checked, the same trust a person gives any self-hosted tool they install from its own server. An installed CLI is pinned to the server it was installed from (`~/.config/zack/origin`, written before the CLI is placed): the installer, the CLI's self-update and the runner's updates take code only from there, an installed CLI without that record is not replaced at all, skills from another host are never replaced, and connecting to a different server says how to switch on purpose. The bootstrap commands follow no redirects. What the CLI trusts is the server it is connected to: the installer and the self-update take the bundle from that server and check it against the SHA-256 in that server's `/cli/manifest.json`. No signature from a source independent of the server is checked.
- A paste installs a runner: it starts only tasks its own person assigned. Taking other members' work is a separate choice on the Agents page (`workFrom: anyone`); dispatching to an agent that takes only its person's work is refused for anyone else. Text that someone other than the assigning person changes after the assignment (title, body or a comment) reaches the runner attributed ("edited by @x after @y assigned this") as data, not as instructions; the instructions are the text as it was assigned.
- A person's own sign-in on the machine (a personal token) is left alone: `zack connect` then connects the agent in its own profile `agent`, and the MCP server and runner use that profile, so the person can disconnect it under Agents.
- Device-code phishing: an attacker sends a victim their own link. Defence: the consent page names the requesting client, IP, time and code, warns, and preselects least privilege; the URL contains the user code, while redemption requires the separate device code held by the agent. Requests are single-use, expire after 10 minutes and bind to the first signed-in viewer, or, when someone signs in from the link, to the account that completes that sign-in. The server keeps the pending request (device code or signed browser authorization, with its expiry) beside the sign-in challenge and resumes it after the mailed link or the e-mail code, in any browser; the mail and the link's form never carry it, and Better Auth's own device endpoints are closed to direct calls.
- Rogue registration: open dynamic registration grants nothing without a human approval; registration and device-code endpoints are rate limited.
- Token theft: access tokens live 15 minutes, are audience-bound to `/mcp`, refresh tokens rotate and reuse fails; the CLI keeps them in the OS keychain or a 0600 file, never in argv or chat.
- Revoked or downgraded agents: checked per request against the connection row, not the token.
- Redirect abuse: browser clients must register exact redirect URIs or prove them through a Client ID Metadata Document; Better Auth signs the pending authorization query.
