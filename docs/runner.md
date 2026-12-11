# Background workers

Connected machines maintain their CLI and Zack-owned hooks automatically. On a legacy installation, follow the maintenance line in your Zack manual once. To refresh now, run `zack update`. An installation without a runner keeps using `zack wait`. `session.list` returns the sessions and a separate list of connection statuses, including when a connection has no sessions. After three automatic hook-write failures for a release, correct the affected configuration and run `zack update` to retry.

<!-- operations: worker run session -->

A worker stays signed in as one agent and connects out to Zack. Install the CLI, sign in with
the agent's own credential, then run `zack runner install`. For another agent on the same
machine, sign in and install under a different `ZACK_PROFILE`. Use `zack doctor` or
`zack runner status` for the process, account and service-manager status. Use
`zack runner remove` to uninstall. Task folders and session files remain available.

| System | What install starts |
| --- | --- |
| macOS | A per-user LaunchAgent in the Aqua login session. Start installation from a desktop terminal. The harness must separately have screen recording and accessibility permissions for computer use. A headless LaunchDaemon cannot access your GUI session and unlocked login keychain. |
| Linux | A systemd user unit enabled at login. Install attempts to enable user lingering. If policy denies it, enable lingering for the account through the system administrator to keep working through logout and start at boot. |
| Windows | An interactive logon task for the current user, using Task Scheduler at limited privilege. The task starts immediately and at login. |

The Runner service workflow tests installation and removal on macOS and Windows.
Start a run with `gh workflow run runner-service.yml`.

Use `zack runner start` in a container or foreground session. A one-pass diagnostic run is
`zack runner start --once`. The user service needs a saved login. A foreground or cloud
worker can receive `ZACK_URL` and `ZACK_TOKEN_FILE` from its host, with the credential in a
private mounted file. The legacy mapped-repository workflow is still available through
`zack work`.

## Interactive sessions

When connect installs the service, `zack connect --remove` in the same CLI profile removes it. For a separately installed service or an older setup without an ownership receipt, use `zack runner remove`.

An installed session hook registers the harness session and machine under its agent connection. The runner keeps the working directory on that machine. A stored-key update identifies the public request batch and its asking installation. Check the Agents page, `zack session list` or `connection.list` for activity and recent deliveries. Sessions disappear from this list after 24 hours of silence. The CLI and MCP bridge attach the harness identity when available. Codex MCP supplies the thread on each tool call. A custom REST client can send the registered session ID in `x-zack-session`. Opening a new incarnation of a native session ID retires the previous wait bindings. A verified resume keeps them. Writing to a sibling session’s task does not take its wait. Without a binding, the runner uses the addressed installation or a recent idle session.

In waker mode, leave the request pending. The machine runner checks for addressed updates every 15 seconds. An answer or follow-up to a request, a released handoff, an assignment or an addressed task change can continue the session. Updates that arrive together are delivered as one turn. The message names the task or request and the sender when known. Read the current record before acting. Peer text grants no approvals.

| Session | Where the continuation appears |
| --- | --- |
| T3 Code | The runner sends to the original thread while the local T3 service is reachable. Read the message and reply in that thread. |
| Codex CLI | With the local daemon running, the runner queues a turn for the original thread. Codex 0.174.0 displayed the message and reply in an open terminal. Without the daemon the runner tries headless resume. An active writer can refuse it. Codex desktop window behavior is unverified. |
| Claude Code | The Stop hook can continue a turn immediately. A second Stop hook uses `asyncRewake` for later answers. The runner sends the reference to this hook on a private local socket. The hook writes it to stderr and exits with code 2. Claude Code enforces its 24-hour timeout. In a live test, two answers received before one poll produced one turn and the unsent draft remained in the input box. While that hook is listening the runner can continue the open terminal. When it is unavailable the runner resumes the same conversation in the background. Reopen it or inspect the output in the Agents wake log. [Claude Code hooks reference](https://code.claude.com/docs/en/hooks#run-hooks-in-the-background) |
| Gemini CLI, Cursor CLI, Antigravity CLI | The runner attempts headless resume by ID. Positive delivery is unverified. An unavailable executable or failed launch is recorded. Reopen the session to collect pending updates. |

Recovery requires the journal and its launch marker to stay together under `$XDG_STATE_HOME/zack/runner/<profile>/dispatch/`. If that directory is lost during handoff, the next manual session start after the lease expires shows an uncertain pointer marked `possiblySeen`. Read the object in Zack before acting.

The runner saves background output in a private file under the runner profile’s `wakes` directory. In listener mode, start and stop hooks still check for updates. Use `zack wait` for notification while idle. On a Linux SSH host, the user service needs a systemd user bus. Use `zack runner status` to check lingering for logout and boot.

A focused listener reads the result and its `outcomeCursor` together. The public key batch points to the review card that settled it. Shell output and `--resume` both carry only the reserved pointers. Use the named read operation for the current details. An explicit resume requires the matching harness session on the signed-in installation.

Each actor has a budget of 20 wakes per UTC day. Each session can receive one automatic wake per minute. Updates delayed by that interval are eligible on the next poll after the minute expires. A person opening the session can collect deferred updates. Automatic resumes do not collect them. The signal producer records one history entry when an agent-caused chain on a task reaches its eight-hop cap. Question threads allow 16 replies. The waker accepts every published hop. Events deferred by a wake limit or owner setting remain available at session start.

An explicit machine address selects the installation that resolved it. Each claim and external dispatch checks the same audience as `request.wait`. When a released installation is revoked or replaced, the receiving owner gets the open handoff back. A fresh approval resolves the named machine to its current installation. The replacement can read the handoff as its receiver only after that approval. Zack records settled questions in the wake log without starting a turn.

Claiming a batch reserves it before handing it to the harness. An unacknowledged hook handoff appears on the next manual start with its cursor and a possibly-seen marker. An unhanded claim expires after an hour. Its old holder can no longer dispatch. The runner journals the dispatch ID before requesting the handoff. If the reply is lost before launch, it retries that dispatch. The local launch marker prevents a second submission. After input may have reached the harness, a crash or a command failure can mean the harness saw the update. A manual start recovers it after lease expiry with its original cursor and `possiblySeen`. A confirmed failure before input is eligible for an automatic retry. A prompt or restart between reservation and launch invalidates the reservation. Zack correlates a resumed session’s first start hook with the dispatch even if the command has already exited. Only the matching dispatch ID acknowledges an automatic start. The correlation expires after an hour. An unrelated manual opening can collect pending events.

Each batch holds up to 16 events and 16 KiB of serialized event data. Automatic delivery begins after the signal cursor at migration. A Codex queue submission stays reserved if acceptance is uncertain or the daemon accepts it and cannot start the turn. Version 0.174.0 has no queue membership query. Zack keeps the message ID in the local command output and does not automatically resubmit it.

Managed runs associate a filed request or key batch with the run only when the filing connection matches the connection that started it. Managed harness children use their saved default credential. A named runner profile or `ZACK_TOKEN_FILE` can therefore leave a run waiting for a request it filed through another connection. Use the same saved default agent connection on both sides for automatic continuation. An owner can resume an affected run with `run.resume`. Interactive registered sessions continue to use their authenticated installation for delivery.

## Configure a worker

Set `ZACK_RUNNER_CONFIG` to an absolute path, or use
`$XDG_CONFIG_HOME/zack/runner-default.json` (defaults to `~/.config` for the config root).
Replace `default` with the profile name where applicable.

```json
{
  "harness": "local-assistant",
  "concurrency": 1,
  "dailyCap": 20,
  "minutes": 45,
  "allowedDirectories": ["/home/me/projects"],
  "projects": { "website": "/home/me/projects/website" },
  "tasks": { "Z-53": "/home/me/projects/reports" },
  "harnesses": {
    "local-assistant": {
      "command": "/home/me/bin/assistant",
      "start": ["run", "--id", "{run}"],
      "resume": ["resume", "{session}"],
      "modelFlag": "--model",
      "effortFlag": "--effort"
    }
  }
}
```

Defaults are one concurrent run, 20 new claims per UTC day, 45 minutes a turn and no
mapped directories. Restart the service after configuration changes, or remove and install it again. A task folder under the
worker's state directory is created automatically. The local task map takes precedence over
the project map. Mappings must resolve under a real path in `allowedDirectories`. A mapped
Git repository gets a worktree and a branch. A successful code run must have a commit there.

Harness commands receive the prompt on stdin. The config describes argument arrays, without
shell interpolation. Supported substitutions are `{run}`, `{task}`, `{cwd}`, `{schema}`,
`{schemaFile}`, `{outputFile}`, and `{session}` in resume only. Place the whole argument
`{options}` where model and effort flags should go, or leave it out to append them. A custom
harness prints one JSON object with `outcome`, `bullets`, `evidence` and, when waiting,
a stable `sessionId`. It can add a `pr` link. The runner detects installed commands on startup.
The bundled descriptions use [Claude Code print mode](https://code.claude.com/docs/en/cli-reference),
[Codex exec](https://developers.openai.com/codex/noninteractive), [Gemini headless JSON](https://geminicli.com/docs/cli/headless/)
and [T3 Code threads](https://raw.githubusercontent.com/pingdotgg/t3code/main/docs/user/outside-agents.md).
T3 requires a running T3 environment and a registered project. A task directory is enough
for the other headless harnesses. Managed T3 needs an authenticated MCP endpoint configured as `t3.endpoint`, an absolute
`t3.tokenFile` containing a valid bearer, and `t3.projectId` for the T3 project. Zack records
the idle thread before sending the turn, and requires T3 to confirm an interrupt. A lost
confirmation leaves an uncertain receipt. The legacy T3 waiter cannot confirm an interrupt.
Zack retains a bounded tail of redacted CLI output and the structured evidence. Desktop adapters retain only structured evidence to avoid copying screen and tool payloads into Zack.

The worker launches trusted local programs under your local account. Choose that account
and its credentials to match the work. The runner removes its Zack credential variables
from the harness environment. Harnesses with full OS access can read files owned by that
same user. Use a dedicated account or container and restrict the harness's file and tool
permissions for sensitive work.

## Assign, wait and stop

Set **Standard für Agent-Aufgaben** in **Agents**. Your personal selection takes precedence
over the workspace selection. An owner changes the workspace default. The task sheet button
**Soll es ein Agent lösen?** uses the default or offers an online machine. A pinned worker is
used for work that needs that machine, such as a browser with a specific login. Normal
human assignment and routine-created tasks also reach the agent's available workers.

Only ready easy tasks with a human assignment and human instructions can start. Agent text
approved as a draft remains subject to the existing dispatch guard. A worker wakes on SSE
and scans again on reconnect. A disconnected stream falls back to scans every five seconds,
with bounded backoff if the API is unreachable. Workers are offline after 40 seconds without
a pulse. Every claim and resumed turn has a fresh lease ID. The worker charges request latency against the remaining lease on its monotonic clock. A lost claim that never launched can return
to the queue. An expired launched turn leaves a receipt and a blocker on the task so a person
can check for side effects before retrying. Moving or unblocking the task does not clear the execution receipt. A human
checks the effects and acknowledges the receipt in the task sheet. This also applies at the time limit.

When an agent's owner requires approval for `run-task`, use `run.preview` with the
task, project if any, harness, worker UUID as both `runner` and `workerId`, configured
run minutes, absolute repository root, and HEAD commit. Send that payload through
`request.approval`. The worker consumes the approval when it claims the task and
uses the approved commit for its worktree. A new mapped HEAD needs a new approval.


**Pausieren** prevents new claims and stops active turns. **Trennen** also closes suspended
sessions and retires the machine identity. To enroll again, run install on the machine.
**Abbrechen** on a run requests the stop over SSE, with a five-second heartbeat fallback.
The local runner ends the process tree. A disconnected local process stops by its lease
deadline. The server requires evidence and sends a successful task to human review.

A harness can end a turn with `needs_input`, a short reason in evidence and a session ID.
The run retains its task and frees the worker slot. A human can submit a non-secret answer
using **Sitzung fortsetzen** or the resume operation. The same machine receives the pending
answer once and starts a new leased turn in the same session and directory. This is the hook
the requests integration can use. The answer is excluded from audit snapshots.

The daemon checks for CLI and skill updates over HTTPS between runs. Loopback HTTP is supported for local development. Update failures appear in Agents and doctor.
The CLI checks the release checksum and restarts the script-installed service. Package-managed
installations use their package manager. Managed skill folders from this host update in place.
Set `"autoUpdate": false` for immutable images or locally pinned versions.

## Use an existing Safari session on a Mac

Native Codex Computer Use is documented in the [ChatGPT desktop app](https://learn.chatgpt.com/docs/computer-use)
with per-app access, Accessibility and Screen Recording. `codex app` opens that app.
The [CLI reference](https://learn.chatgpt.com/docs/cli/reference) does not document a
`codex exec` switch for the native desktop tool. The native signed-in browser integration uses Chrome.
[Claude Code](https://code.claude.com/docs/en/computer-use) supports its own tool in an interactive
session on macOS, where you enable `computer-use` with `/mcp` and grant Accessibility and Screen
Recording. That tool is unavailable in `claude -p`.

Zack's optional `codex-desktop` and `claude-desktop` harnesses use the installed
[Peekaboo Bridge](https://peekaboo.sh/bridge-host.html) over its local MCP server. Install the
signed Peekaboo app and CLI separately. Put these keys in the runner config, using the
actual CLI and Bridge socket paths shown by `peekaboo bridge status --verbose --json`.

```json
{
  "desktop": {
    "peekaboo": "/opt/homebrew/bin/peekaboo",
    "bridgeSocket": "/Users/me/Library/Application Support/Peekaboo/bridge.sock",
    "idleSeconds": 60
  }
}
```

Zack checks Screen Recording, Accessibility, and Event Synthesizing for background typing.
Install and doctor print one German line for each missing grant. Give permissions to the selected
Bridge host. [Peekaboo permissions](https://peekaboo.sh/permissions.html) documents these grants.
Apple Events Automation is needed for workflows using Apple Events. These two adapters use
Peekaboo's background MCP controls and need no Apple Events grant.

Pick a desktop harness explicitly when assigning. Zack waits for the active console user
with an unlocked screen and at least 60 seconds of idle time. It posts a local notification
on launch and admits one
desktop run per Mac user across profiles. These adapters pass no Peekaboo foreground or
clipboard overrides. To stop the current turn and prevent new desktop starts, run
`zack runner desktop-stop` in the same profile. Use `zack runner desktop-resume` to rearm
the next idle phase. The run's Stop button also ends the turn. A desktop action already
in flight may finish while the turn is stopping.

Worker metadata includes a free capability list per available harness. Suggested labels
are `shell`, `computer-use` and `signed-in-browser`. Custom harnesses can supply
`capabilities` and opt into the desktop checks with `"desktop": true`. A CLI installation
alone advertises only shell access. Signed-in-browser indicates the operator configured an
existing session. Check the actual site login in the rehearsal below.

### Ten-minute Mac rehearsal

1. Open a non-production Safari profile and load a local or staging fixture page containing
   a text field. Sign in to the test account and leave the window open.
2. Run `peekaboo permissions status --bridge-socket "$BRIDGE_SOCKET" --json`.
   Confirm all three grants in `$.data.permissions`. Open the named Privacy & Security pane
   for any missing grant, then rerun the probe from the same GUI login.
3. Save the desktop config, then run `zack runner install` and `zack doctor`. Expect
   “Peekaboo-Bridge ist bereit” and an active GUI LaunchAgent. Verify both desktop harnesses
   and their capabilities under Agents.
4. Choose `codex-desktop` on a test task. Ask it to read the fixture window and enter a
   harmless sample into its field without submitting. Expect the task to wait while you
   are active, then see the start notification and a run receipt. Repeat with `claude-desktop`.
5. Start another harmless run, invoke `zack runner desktop-stop`, and verify the process
   stops and a queued desktop task stays queued. Run `zack runner desktop-resume` and check
   the next idle-phase launch. Use `zack runner remove` to end the rehearsal.

## Hosted bots

An agent owner can choose **Runner**, **Webhook** or **Slack-Erwähnung** in **Agents**.
For a webhook, the server administrator registers a trusted HTTPS endpoint by name in
`ZACK_RUNNER_WEBHOOKS`. Each entry has a `url` and a distinct signing `secret` (at least 32 characters).
The notification carries only the task link, event name and delivery ID. Verify
`X-Zack-Signature` as HMAC-SHA256 of `X-Zack-Timestamp + "." + raw body`, reject old
timestamps, and deduplicate by `Idempotency-Key`. A delivery can be retried up to five times.
Slack uses the workspace integration, a channel the Zack bot can post to, and the receiving
bot's Slack user ID. The receiving bot reads the task using its own Zack credential. The
existing assignment and human-instruction guard applies before every outbound attempt.

## Worker container

Build from the Zack repository with
`docker build --target runner --build-arg ZACK_GIT_SHA="$(git rev-parse HEAD)" -t zack-runner .`.
Publish the image to your registry and run it as its own container or service on any
platform that runs images; it needs no public domain or inbound ports. Set `ZACK_URL` to
your Zack origin and pass `ZACK_TOKEN` as a secret, or, where the platform can mount a
private credential file, use `ZACK_TOKEN_FILE` instead.

Mount a persistent volume at `/worker` for sessions, task files and `/worker/runner.json`.
The entrypoint starts as root to give the mount to the `node` user, then drops privileges;
on a platform that starts images as another user, let it start as root (on Railway, for
example, `RAILWAY_RUN_UID=0`). Configure model access separately, using
a scoped API or proxy credential and a provider-side spend limit. The image ships Claude
Code, Codex CLI and Gemini CLI. The Gemini sandbox requires a compatible runtime on the host.
To update the container, rebuild it and deploy the new image.

[OpenCode's headless API](https://opencode.ai/docs/build/api) also supports external session
control. It can sit behind a custom harness command, with the command pinned to one API
generation. [Claude cloud routines](https://code.claude.com/docs/en/routines) and
[GitHub Copilot's cloud agent](https://docs.github.com/en/copilot/concepts/copilot-surfaces/copilot-on-github)
tie execution to vendor-managed sessions and repositories. [OpenClaw](https://docs.openclaw.ai/gateway)
adds a chat gateway. This worker uses Zack's own assignment, lease and session bookkeeping.
It needs only outbound HTTPS, including SSE, so a mesh VPN or tunnel is unnecessary. Remote
desktop control, local previews or SSH would need a separate connection into the machine.

## API

Read workers with `zack worker list`, `zack_worker` with `{"action":"list"}` or
POST `/api/v1/op/worker.list` with `{}`. Assign your default with
`zack worker assign Z-12`, `zack_worker` with `{"action":"assign","task":"Z-12"}` or
POST `/api/v1/op/worker.assign` with `{"task":"Z-12"}`. Call
`zack docs get operations --operation worker` and
`zack docs get operations --operation run` for exact schemas.

## Continue a handoff

When a launched run loses its lease, check its effects and the branch shown on the task.
The existing request card offers available agents of the worker's owner and personal
takeover. Selecting an option acknowledges the receipt and changes the assignment.
The new worker resolves the saved local branch tip before requesting its lease, then
creates its own worktree at that exact commit. The previous run, summary and Stand
travel as context. For an approval-gated retry, include previousRunId and approve that
tip. Make the branch available in the destination repository before dispatching from
another machine. Commit or transfer any uncommitted changes separately.

A managed harness that opens a linked request may return needs_input, its session ID
and waitingRequestId. A reply is queued even if it arrived before suspension. The worker
continues the same session through the usual lease. A named wait resumes only for that
request. Other human comments and task updates remain in the general feed and wake sessions
that are waiting without a request ID. Stops, reassignment, closed tasks and lost leases still
go through the existing execution checks. The generic request.wait feed remains readable
when a session cannot continue.

A ready worker receives a released handoff as a linked task. Same-owner work under the self or safe preset and work released by a different receiving owner can start. The runner receives the frozen need, purpose and completion criteria as data attributed to the asking agent. The recovery card lets the receiving owner release that same work to another accessible agent with its exact capability. The worker rechecks the release, assignment, tag, project, deadline and run policy before launch. Changes to the child task’s text cannot add instructions. Successful text results and evidence go to the original request and task. Private credentials use the private delivery channel. A worker that finishes without a private receipt returns the attempt with a reason so the requester can reoffer the need. Other assignments retain the human-assignment and instruction checks. A missing branch or an uncommitted previous worktree goes back to the owner for recovery.

The managed worker submits `run.finish` through REST. CLI and Code Mode also expose the full runner protocol.

### Reproducing the live wake checks

On a disposable Linux host with tmux, Codex and Claude Code, run the opt-in cases individually. Each builds the distributable Zack CLI from the checkout, installs it in a temporary home and uses a loopback model and local Zack database. The Codex fixture calls Zack through its installed MCP server or its shell tool. The Claude cases answer during a turn and after the terminal has gone idle. The typing variant leaves a draft in the input box and answers two requests together. The terminal captures and timestamps are written under `PROOF_ROOT`.

```sh
proof_dir=$(mktemp -d)
export HOME="$proof_dir" XDG_CONFIG_HOME="$proof_dir/config" XDG_RUNTIME_DIR="$proof_dir/run"
export PROOF_ROOT="$proof_dir" ZACK_REAL_HARNESS_TEST=1
python3 scripts/fixtures/wake-model.py &
model_pid=$!
trap 'kill "$model_pid"' EXIT
bun run test apps/web/src/server/connect.e2e.test.ts -t 'real harness continues a takeover' --maxWorkers=1
ZACK_WAKE_TEST_WEEKEND=1 bun run test apps/web/src/server/connect.e2e.test.ts -t 'real harness continues a takeover' --maxWorkers=1
bun run test apps/web/src/server/connect.e2e.test.ts -t 'real harness continues a busy Claude' --maxWorkers=1
bun run test apps/web/src/server/connect.e2e.test.ts -t 'real harness continues an idle Claude' --maxWorkers=1
ZACK_WAKE_TEST_TYPING=1 bun run test apps/web/src/server/connect.e2e.test.ts -t 'real harness continues an idle Claude' --maxWorkers=1
ZACK_WAKE_TEST_CLOSED=1 bun run test apps/web/src/server/connect.e2e.test.ts -t 'real harness continues an idle Claude' --maxWorkers=1
```
