# Zack v2 connector specification

All adapters share [the operation registry](API_CONTRACT.md) and [the same state machines](ARCHITECTURE.md). Transport endpoints handle authentication, protocol negotiation, replication, assets and signed provider messages. They add no alternate domain commands. Treat all inbound text and webhook content as untrusted data.

## Axum surface

| Method and path | Contract |
|---|---|
| POST `/api/v1/op/{name}` | One typed operation. Private variants use first-party bound CLI credentials, TLS, no-store, body logging disabled and no redirects. |
| GET `/api/v1/ops` | `ops` discovery with name, kind and pagination. Report per-channel schemas. |
| GET `/api/v1/sync?since=<seq>` | Authorized snapshot or ordered deltas. Optional limit, cursor and epoch. |
| GET `/api/v1/stream` | Accept text/event-stream or WebSocket upgrade. Same hints and cursor semantics. |
| POST, GET, DELETE `/mcp`, `/mcp/code` | Streamable HTTP JSON-RPC, protocol negotiation, initialize, tools/list, tools/call, resources/read, cancellation, optional event stream and session termination. |
| POST `/api/auth/email`, `/api/auth/verify` | Rate-limited email OTP or single-use magic-link exchange. |
| POST `/oauth/device/code`, `/oauth/token`, `/oauth/revoke` | Device initiation, poll or refresh grants, revoke family. |
| GET, POST `/connect/:code`, `/approve/:id` | Server-rendered sign-in and device consent or typed decision. GET only displays. POST checks origin, CSRF, actor, nonce, revision and expiry. |
| GET `/download`, `/setup.md`, `/install.sh` | Platform release links, concise instructions, minimal shell download bootstrap for the signed native CLI. |
| GET `/api/slack/install`, `/api/slack/callback` | Admin-bound OAuth state and verified installation. |
| POST `/api/slack/events`, `/api/slack/actions`, `/api/github/webhook`, `/api/github/hook/{workspace}` | Authenticated provider delivery, deduplication and acknowledgment. |
| GET/POST `/github`, GET `/api/github/callback`, `/api/github/setup` | Connect the GitHub App of a workspace and choose a project per repository. Browser session of an admin only, never a token. |
| GET `/api/health` | 200 ready or 503 unavailable after DB, migrations and worker checks. No sensitive diagnostics. |
| GET `/app/*` | Optional versioned static Rune-WASM artifacts, isolated from API paths. |

Require HTTPS outside loopback, trusted configured public origin, explicit allowed browser origins, secure HttpOnly SameSite session cookies, no embedded third-party scripts, no-referrer and no-store for sensitive pages. Suppress URL tokens in access logs. Render each tiny public route with Rust, under 50,000 uncompressed bytes including inline styles. No JavaScript dependency. Forms must work on phone and desktop with keyboard, clear human-readable consequences and actionable stale-state recovery. A code, link preview, redirect or provider notification alone authorizes no change. Release downloads are platform-selected, versioned and verified against a signed manifest with a pinned release key before install.

## Installation and rotation

```sh
zack connect --url https://zack.artesiana.de
```

1. Normalize and pin the trusted origin. Reuse an eligible profile. Otherwise generate an installation proof key and PKCE verifier locally, protect both under the OS account, and submit the client ID, display label, public key and S256 challenge. The device reply has device_code, user_code, verification_uri_complete, interval and expires_in. Print the clickable `/connect/:code` URL immediately. Keep device_code and verifier private. Start polling automatically.
2. The browser shows the requesting installation, agent, workspace and scopes. Authenticate by single-use OTP or magic link. Bind challenges to purpose, identity, code and expiry. Limit guesses and issuance per identity and IP, return uniform issuance responses, consume on verified POST and expire in ten minutes. In explicit loopback development mode only, show the OTP on the dedicated local development console. Production logs exclude OTP, link, verifier, cookies and tokens.
3. Poll at the issued interval. On authorization_pending continue. On slow_down add five seconds to the interval. Use capped exponential backoff with jitter on network errors and honor Retry-After. Stop on denial, cancellation or expiry and print the reconnect command. The device grant must verify PKCE, client and installation proof. No typing a completion word or copying a token.
4. Sign bound requests with the installation key over method, canonical target, body digest, token binding, timestamp and fresh nonce. Reject replay and time skew beyond 60 s. Store short-lived replay digests in auth_challenges. Require proof on device redemption, refresh and private vault access. Use a distinct proof key for every installation. Use one profile per origin, workspace, actor and installation. Private directory mode 0700, credential file 0600 or corresponding OS ACL. Reject symlinks. Write temporary sibling, fsync, atomic rename, fsync directory. Use a separate stable lock file shared by daemon, CLI and stdio processes.
5. For refresh share one in-process future and one interprocess lock. Re-read generation under lock. If another process already installed a usable successor, use it. Otherwise refresh once, atomically persist and release. A lost response retries the same generation with fresh proof during the 30 s grace window. The server returns the same sealed successor. After a second auth failure stop, report reconnect once and suspend reconnection loops. Revocation clears credentials and the corresponding profile only.
6. Install the exact base skill from [API contract](API_CONTRACT.md#installed-base-skillmd). Merge only the managed `zack` entry in each detected client, preserving unowned values and comments. Use the absolute CLI path, argv `["mcp","--profile",profile_id]` and no token in config. Prefer stdio with the local profile. `--code` selects the two-tool surface. Validate, save a private rollback copy, replace atomically and verify with a fresh initialize/tools/list. Detect unmanaged collisions and report the exact entry left unchanged. No interactive overwrite.
7. Install and start one user-scoped `zack daemon` per profile via systemd user, launchd or the Windows user task service. Verify readiness through authenticated local IPC. On unsupported hosts start a foreground listener when requested and disclose next-session recovery. Print connected identity, installed clients, live listener status and first compact briefing. Reconnecting repairs missing managed entries without rotating a healthy profile.

| Client | Adapter target and fields |
|---|---|
| Claude Code | User-scope MCP config, `mcpServers.zack` with command and args. Use the native user config path or its supported config adapter. |
| Codex | `$CODEX_HOME/config.toml` or `~/.codex/config.toml`, `mcp_servers.zack` with command and args |
| Cursor | `~/.cursor/mcp.json`, `mcpServers.zack` with command and args |
| Antigravity | Active user profile MCP config, including `~/.gemini/antigravity/mcp_config.json` where present, `mcpServers.zack` |
| OpenCode | Active XDG `opencode/opencode.json[c]`, `mcp.zack` with type local, enabled true and command argv array |

Resolve client-specific config overrides and supported skill roots before editing. Install `zack/SKILL.md` once per distinct supported root. Unsupported skill hosts retain MCP discovery. Use Rust JSONC and TOML editing with round-trip tests. No package manager, JavaScript runtime or project-file edits. Surface each unsupported platform or incompatible format explicitly. Help and invalid flags are side-effect free. `zack --help` opens with the connect command.

## Delta pagination

`Seq` is the workspace commit cursor encoded as a decimal string. A profile stores separate replica, briefing and addressed-signal cursors. Acknowledging a signal cannot advance replication or another session. DTOs are defined in zack-proto.

```text
SyncPage = {mode:snapshot|delta,epoch:Seq,through:Seq,high_water:Seq,more:bool,
            cursor?:str,objects?:ReplicaRow[],frames?:Frame[]}
ReplicaRow = {kind:str,id:Id,rev:Rev,data:PublicDto}
Frame = {seq:Seq,event_ids:Id[],origin_keys?:str[],changes:Delta[],signals:Signal[]}
Delta = upsert(row:ReplicaRow) | remove(kind:str,id:Id,rev:Rev)
Hint = {through:Seq,epoch:Seq}
```

- Since zero without a page cursor starts a snapshot. Freeze the authorized non-secret view and high_water under one repeatable-read snapshot. Materialize paged results privately with a short TTL. Return an opaque actor-, connection- and epoch-bound cursor for continuation. Default 100 objects or frames, max 500. Validate epoch on each page. Stage locally, then atomically replace the replica and set through to high_water only on the last page. Earlier pages report through zero. Resume deltas strictly above that boundary.
- A delta page scans complete commits in ascending order after since up to the pinned high_water. Through is the last scanned sequence even if every row is hidden. More indicates unscanned commits. Resume from through and the supplied page cursor while present. Emit removals for tombstones. Only the originating connection sees its own operation keys. A future cursor, expired snapshot, retention gap or epoch mismatch returns cursor_expired. Replica reset is mandatory even if the client lost the stream. Require the previous epoch on nonzero sync. Keep at least 30 days of frames. Reconcile longer absences via snapshot, prime and outstanding addressed outcomes.
- The stream carries authorized hints only. SSE uses event `change`, id equal to through and JSON Hint data. WS sends the same object. Honor Last-Event-ID or since to trigger catch-up. Subscribe before checking the head to avoid a lost wake. Send keepalive every 20 s, close revoked or expired sessions and reconnect with the saved durable cursor. Hints may coalesce, repeat or disappear. Always drain sync on startup and reconnect. Backpressure drops hints and requests resync. Keep slow clients off the commit path.
- `zack prime --since last` resolves the profile's briefing cursor and fetches `prime`. Fit complete JSON under 1,500 UTF-8 bytes by shortening the page at complete records, setting more and advancing through only what was represented. Open items and unread outcomes are a bounded preview independent of the change cursor. Advance the briefing cursor after successful output. Calling prime never acknowledges work.

## Addressed delivery and local wake

`zack daemon` owns the stream. Register a local agent session through an owner-only Unix socket or an ACL-bound named pipe with peer identity checks. Registration supplies session_id, actor-bound profile, a fixed local hook executable and argv or an already-open IPC channel, and capability tags from its authorized actor profile. Persist registration and last processed sequence privately. A remote event cannot supply executable, arguments, script or a file path. Pass only a typed notification on stdin and let the adapter retrieve authorized evidence.

- Send `session.beat` on registration, state changes and every 30 s. Use working, waiting_for_human, handing_off or idle. Mark presence stale at 90 s, retaining the durable cursor. Registration and heartbeat do not imply execution permission.
- On startup read prime and drain `request.wait` from the last acknowledged cursor. On a committed approval, answer, lease or handoff promptly notify the exact registered local session without awaiting the next heartbeat. Use session binding when specified, otherwise address eligible actor sessions. Deliver a lease only to its target installation, and status to its requester. Hints contain no protected values.
- `zack wait --cursor <n>` calls `request.wait` with since=n. Subscribe before reading. Use an 8 s default, maximum 12 s and a monotonic sleep budget of `min(requested, max(0, remaining_deadline - 1 s))`. The 10 s Code Mode deadline therefore leaves at least one second for final revalidation and serialization when available. Cancel DB work, timers and subscription on disconnect. Re-read once at timeout within the deadline. Return the last safely scanned cursor on empty pages. Do not hold a DB transaction while sleeping.
- A wait returns complete commit groups, with an optional current outcome for one request or batch. A filtered wait uses a distinct cursor. No filtered read acknowledges unrelated signals. An unfiltered session wait returns an authenticated receipt binding profile, session, start, end and epoch. Reject acknowledgments that skip the durable start or exceed the receipt. Duplicate acknowledged ranges are harmless. After a retention gap, reconcile prime and request.list, then call unfiltered request.wait with since zero and session_id. For a session behind retention, return a paged recovery set of still-unacknowledged outcomes and open needs from requests and request_messages, ordered by original seq. The last page supplies a signed recovery receipt covering the gap. Repeating recovery after a crash is safe.
- For each item use (session_id,seq,ordinal) as the durable dedup key. Deliver in sequence. A successful hook must durably accept or process the event before it replies. After all items through a page succeed, persist local completion, call `request.ack` with the receipt, then persist the confirmed cursor. Keep the receipt until acknowledgment succeeds. On restart compare server acked_seq with the journal, retry unconfirmed ranges and suppress completed effects. At-least-once delivery requires an idempotent hook across process crashes. Never acknowledge a failed page. Back off with full jitter from 250 ms to 30 s and reconnect immediately on network recovery.
- Hosts without an active adapter display “Resumes next session”. Prime plus the persisted cursor recover on restart. An open MCP connection alone cannot launch a sleeping client. No second signal queue or embedded model is involved.

## Private key path and handoff example

A coding agent sees no current key in `key.list`. Open a text handoff with the existing issue, exact browser capability, domain, reason, success evidence and deadline. The browser agent claims once, awaits any release, sends progress and opens a linked takeover for human sign-in if needed. The human answers from the same card. The browser agent stores the value through hidden input.

```sh
zack keys set mail/MAIL_API_KEY
```

Deliver text, source evidence and the returned structured `key_ref`, for example `{"ref":"mail/MAIL_API_KEY","version":"1"}`. The recipient checks metadata with `key.get`, requests the exact version for the selected agent and connection, and waits on the batch ID. One approval or a one-click extension wakes that installation. Then run the verifier.

```sh
zack keys run mail/MAIL_API_KEY -- ./verify
```

The CLI resolves all refs to active leases for this installation, rejects missing, stale or colliding env names, and redeems all or none over the private channel. Set accepts up to 8,192 UTF-8 bytes without NUL from hidden TTY or private stdin. Run takes multiple refs before `--`, executes an argv vector directly, and injects values into that child environment only. Keep the parent environment unchanged. Remove inherited Zack credentials and reject dangerous runtime injection names by fixed OS policy. No plaintext in arguments, temporary files, telemetry, hooks, shell expansion or MCP. Scrub exact byte matches across stdout/stderr chunk boundaries, forward termination and preserve the exit code. Clear client buffers promptly. A deliberately untrusted child can still disclose its environment. A one-use credential uses the isolated receive path instead.

## MCP storage and budgets

Bind HTTP MCP session IDs to principal, origin and negotiated protocol. Recheck permissions per call. Enforce [the static catalogs](API_CONTRACT.md#frozen-mcp-wire-fixtures) over stdio and HTTP. Keep the stable catalog first, freeze initial workspace context and append dynamic results at the tail. Grouped and Code Mode never share a mutable tool list.

Store offloads under a random server-generated ID in a private profile directory with exclusive creation, no symlink following and mode 0600. For HTTP bind the private result to every source permission, including the scope of any listed items. The HTTP file field is `zack://results/<id>`. Authorize resources/read against original actor, connection, session, epoch and current source permissions. Serve bounded chunks via a cursor in the resource URI. For stdio return the absolute local path. Cap offloads at 16 MiB per result, expire after 15 min and purge on logout or scope change. Over limit, return too_large with a smaller pagination suggestion. Private responses bypass all offload and preview code. A client can save exported skill files only inside its selected directory, using generated relative paths.

## GitHub and Slack

An administrator associates a verified installation with a project through connector.save. Provider credentials and signing secrets are deployment vault handles, never Config fields. Validate provider account ownership, channel or repository binding and scope at setup and on each action. Only metadata appears in connector.list. Disable immediately on revocation.

**GitHub.** Verify the raw-body HMAC-SHA256 with constant-time verification before parsing. Match installation and repository IDs. Persist the unique delivery ID and safe PR fields before acknowledging. Repeated ID with changed body digest is an error. Create links only from a reviewed explicit issue-to-PR binding, recorded by the optional `link_pr` field of `issue.comment`. Verify connector, repository, PR number, project and user rights before recording the link. Ignore URLs in prose. Keep provider IDs immutable. Re-read current PR state on out-of-order deliveries. Upsert state, head SHA and URL for open, synchronize, reopen, close and merge. Ignore unknown deliveries without changing work. Apply optional configured on_open and on_merge transitions via the same issue reducer with PR evidence. Honor review, visibility and revision guards. Record a skipped transition for inspection on conflict. Branch names and titles are not read on this path.

**GitHub App of a workspace.** An admin creates it on `/github` through GitHub's manifest flow with a single-use `state` bound to their session. It reads pull requests and metadata, never code, and writes nothing. Its key and webhook secret are sealed per workspace. The client secret is not stored. Installations and repositories are always read back from GitHub: an address or an event only says that something changed. If GitHub cannot be reached, a signed event may take access away but not add any.

For a repository that an admin has bound to a project, `Z-12` in a branch name or title links that issue. All of this must hold, otherwise nothing changes and the answer to GitHub is the same: the issue belongs to that project and is not private, the branch is not from a fork, and the author is a member or collaborator. The words are data. They are never stored, never shown to an agent as an instruction, and only the numbers in them count.

| Rule | Result |
|---|---|
| Number | Any case, whole word. `z-120`, `xyz-12` and `z-12.5` are not `Z-12`. |
| `Z-12`, `closes Z-12` | Opened: `on_open`. Merged: `on_merge`, or In review where a review is required. |
| `part of Z-12`, `ref Z-12`, a revert | Link only. The title wins over the branch. |
| Direction | Forward only. A status that anybody set after the pull request opened stays. |
| Closed without merging | Back to Todo if GitHub had moved the issue and no other pull request is open for it. |
| Number removed from the title | The link comes off and counts as closed. After a merge nothing changes any more. |
| Same delivery again, or an older one | No effect. The same ID with another body is an error. |
| Repository renamed | The binding stays. IDs count, names are display. |
| Repository transferred or removed, app uninstalled | The binding ends. If it comes back, an admin chooses again. |
| App suspended | Nothing moves. The binding is kept. |

Changes run with the rights of the admin who chose the project and end with them. The history entry carries the pull request as evidence and can be undone.

**Slack.** Verify timestamp within five minutes and the provider signature over the raw body before accepting challenges, events or interactive payloads. Match team and verified user mapping. Deduplicate event ID or signed action nonce. Acknowledge promptly after durable intake. Render compact links back to authenticated cards. Buttons require the original authorized human, matching digest and live version. No secret values, private issue text or direct execution of free text. Allow explicit events `issue.assigned`, `issue.review`, `issue.done`, `request.opened`, `request.answered`. Restrict requests to a verified recipient DM. Only publish workspace-safe issue metadata to an approved project channel.

**Delivery.** Insert notification_outbox rows with the domain commit. Claim work with SKIP LOCKED and bounded claim leases. Revalidate audience and connector before sending. Use a stable event and destination reference. Persist provider receipt before marking sent. Honor 429 Retry-After and back off with jitter for transient failures. Reconcile uncertain sends by provider receipt when available. Park ambiguous outcomes for review when delivery cannot be determined. Do not promise exactly-once provider delivery. Disable invalid credentials and surface a reconnect action to the admin.

## Acceptance probes

Run with synthetic credentials and two isolated profiles, then separately verify supported installed clients and live integrations. Measure cold setup to first useful brief, returning setup, phone approval and reconnect. Target under 60 s with an available mailbox. Record clicks, typed fields, retry count, elapsed time and which provider steps were simulated.

1. With no prior profile, connect through a phone-sized browser and desktop. Exercise denial, expired code, slow_down, crash after rotation and rerun. No extra prompt, duplicate config entry, duplicate daemon or leaked credential. Test all five adapters against preexisting user config.
2. With a 10 s Code Mode deadline request a 12 s wait. Confirm bounded empty response, valid cursor, cancellation cleanup and immediate event delivery during the subscribe/read race.
3. Use a new mail key, one text handoff, one takeover and one approval. Race identical requests through REST and MCP. Confirm one card, same batch, changed-input conflict, wrong-installation denial, targeted extension, version invalidation and no canary in history, logs, sync, search or files. Repeat with a one-use credential and two concurrent consumers.
4. Interrupt a listener before processing, after hook success and after server ack. Resume on the registered destination. Confirm one durable hook effect, no lost next event and truthful next-session recovery without a listener.
5. Drop a delta, reorder webhooks, replay a Slack action, revoke access during an offload and disconnect during an optimistic edit. Verify convergence, audience isolation and provider deduplication. Capture tools/list bytes before/after compaction, real request/error traces and before/after skill results per [crutch register](crutch-register.md).

