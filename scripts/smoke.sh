#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
if [[ -f .env ]]; then
  set -a
  source .env
  set +a
fi
root="$PWD"
database="${ZACK_SMOKE_DB:-zack}"
url="${ZACK_URL:-${BETTER_AUTH_URL:-http://localhost:4310}}"
email="${ZACK_SMOKE_EMAIL:-${ZACK_ALLOWED_EMAILS%%,*}}"
: "${email:?Set ZACK_SMOKE_EMAIL or ZACK_ALLOWED_EMAILS}"
: "${ZACK_DEV_OTP:?Start the dev server with ZACK_DEV_OTP and pass the same code here}"
tmp="$(mktemp -d)"
export XDG_CONFIG_HOME="$tmp/config"
export ZACK_URL="$url"
unset ZACK_TOKEN
stream_pid=""
step="startup"
trap '[[ -z "$stream_pid" ]] || kill "$stream_pid" 2>/dev/null || true; rm -rf "$tmp"' EXIT
trap 'printf "FAIL %s\n" "$step" >&2' ERR

pass() { printf 'PASS %s\n' "$step"; }
zack() { bun "$root/packages/cli/src/main.ts" "$@" </dev/null; }
session_op() {
  curl -fsS -b "$tmp/cookie" -H 'content-type: application/json' --data "$2" "$url/api/v1/op/$1"
}
suffix="$(date +%s)-$$"
step="health"
curl -fsS "$url/api/health" | jq -e '.data.status == "ok"' >/dev/null
pass

step="passwordless owner sign-in"
curl -fsS -H 'content-type: application/json' --data "$(jq -nc --arg email "$email" '{email:$email,type:"sign-in"}')" \
  "$url/api/auth/email-otp/send-verification-otp" >/dev/null
curl -fsS -c "$tmp/cookie" -H 'content-type: application/json' \
  --data "$(jq -nc --arg email "$email" --arg otp "$ZACK_DEV_OTP" '{email:$email,otp:$otp}')" \
  "$url/api/auth/sign-in/email-otp" >/dev/null
session_op me '{}' | jq -e '.data.role == "owner"' >/dev/null
if [[ "${ZACK_SMOKE_API_ONLY:-0}" != 1 ]]; then
  curl -fsS -b "$tmp/cookie" "$url/" -o "$tmp/home.html"
  grep -Eq 'Heute|Today' "$tmp/home.html"
fi
pass

step="personal token and CLI login"
token="$(session_op token.create '{"name":"smoke"}' | jq -er '.data.token')"
ZACK_TOKEN="$token" zack login --url "$url" --token >/dev/null
zack whoami --json | jq -e '.data | .role == "owner"' >/dev/null
pass

step="agent and agent token"
handle="smoke-agent-$suffix"
zack agent create "$handle" --json | jq -e '.data | .kind == "agent"' >/dev/null
agent_token="$(zack token create smoke-agent --actor "$handle" --json | jq -er '.data | .token')"
agent() { ZACK_TOKEN="$agent_token" zack "$@"; }
agent_stand() {
  agent task stand "$1" --goal "Verify the smoke case" --done "Checked the task" \
    --next "Review the outcome" --where "Task history" --open "None" --json >/dev/null
}

pass

step="task create, list, start and comment"
n="$(zack add "Smoke $suffix" --tags smoke --tags test --json | jq -er '.data | .num')"
zack ls --json | jq -e --argjson n "$n" '.data | any(.[]; .num == $n)' >/dev/null
zack start "Z-$n" --json | jq -e '.data | .status == "doing"' >/dev/null
zack comment "$n" "Started." --json | jq -e '.data | .body == "Started."' >/dev/null
pass

step="assignee returns a task to its creator"
returned="$(zack add "Return $suffix" --assignee "$handle" --json | jq -er '.data.num')"
owner_id="$(zack whoami --json | jq -er '.data.id')"
agent claim "$returned" --json >/dev/null
agent_stand "$returned"
agent task decline "$returned" --reason 'Please take over.' --json |
  jq -e --arg owner "$owner_id" '.data | .status == "todo" and .assigneeId == $owner' >/dev/null
zack inbox --json | jq -e --argjson n "$returned" '.data | any(.[]; .kind == "assigned" and .task == $n)' >/dev/null
zack comment list "$returned" --json | jq -e '.data | any(.[]; .body == "Zurückgegeben: Please take over." or .body == "Handed back: Please take over.")' >/dev/null
pass

step="agent text limit and validation hint"
long="$(printf '%0501d' 0)"
rc=0
agent comment "$n" "$long" >"$tmp/stdout" 2>"$tmp/stderr" || rc=$?
[[ "$rc" == 2 ]]
grep -q '501/500 characters' "$tmp/stderr"
[[ ! -s "$tmp/stdout" ]]
pass

step="agent draft and human approval"
draft="$(agent add "Draft $suffix" --json | jq -er '.data | select(.status=="draft").num')"
zack inbox --json | jq -e --argjson n "$draft" '.data | any(.[]; .kind == "draft" and .task == $n)' >/dev/null
zack task approve "$draft" --json | jq -e '.data | .status == "todo"' >/dev/null
pass

step="agent suggestion and human apply"
suggestion="$(agent task update "$n" --title "Edited $suffix" --json | jq -er '.data | .suggestion.id')"
zack task get "$n" --json | jq -e --arg guid "$suffix" '.data | .title == ("Smoke " + $guid)' >/dev/null
zack suggestion apply "$suggestion" --json | jq -e '.data | .resolvedAt != null' >/dev/null
zack task get "$n" --json | jq -e --arg guid "$suffix" '.data | .title == ("Edited " + $guid)' >/dev/null
pass

step="history and revert"
history="$(zack history list --task "$n" --json | jq -er '.data | [.[] | select(.op=="suggestion.apply")][0].id')"
zack history revert "$history" --json | jq -e --arg id "$history" '.data | .revertsId == $id' >/dev/null
zack task get "$n" --json | jq -e --arg guid "$suffix" '.data | .title == ("Smoke " + $guid)' >/dev/null
pass

step="backlog expiry and extension"
backlog="$(zack add "Expiry $suffix" --status backlog --json | jq -er '.data | .num')"
if [[ "$url" =~ ^http://(localhost|127\.0\.0\.1):[0-9]+$ ]]; then
  [[ "$backlog" =~ ^[0-9]+$ ]]
  docker compose -f docker-compose.dev.yml exec -T db psql -q -v ON_ERROR_STOP=1 -U zack -d "$database" \
    -c "UPDATE task SET expires_at = now() - interval '1 minute' WHERE num = $backlog AND title = 'Expiry $suffix'"
else
  printf 'Backlog fixture requires the local Compose database.\n' >&2
  false
fi
zack sweep --json | jq -e '.data | .notified > 0' >/dev/null
zack inbox --json | jq -e --argjson n "$backlog" '.data | any(.[]; .kind == "expiry" and .task == $n)' >/dev/null
zack task extend "$backlog" --json | jq -e '.data | .status == "backlog"' >/dev/null
pass

mcp() {
  curl -fsS -H "authorization: Bearer $token" -H 'accept: application/json, text/event-stream' \
    -H 'content-type: application/json' -H 'mcp-protocol-version: 2025-11-25' --data "$1" "$url${2:-/mcp}" |
    sed -n 's/^data: //p; t; /^\s*{/p'
}
step="MCP tools/list and tools/call"
mcp '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | jq -e 'any(.result.tools[]; .name == "zack_task")' >/dev/null
mcp '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"zack_people","arguments":{"action":"me"}}}' |
  jq -e '.result.structuredContent.data.role == "owner"' >/dev/null
pass

step="read-only MCP refuses writes"
mcp '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"zack_task","arguments":{"action":"create","title":"Forbidden write"}}}' /mcp/readonly |
  jq -e '.result.isError and (.result.content[0].text | startswith("action: Choose"))' >/dev/null
pass

step="doctor and hosted setup"
zack doctor --json | jq -e '.ok and .data.actor.role == "owner" and (.next | length > 0)' >/dev/null
curl -fsS "$url/setup.md" >"$tmp/setup.md"
grep -Fq "$url/mcp/readonly" "$tmp/setup.md"
grep -Fq 'zack doctor' "$tmp/setup.md"
curl -fsS "$url/llms.txt" >"$tmp/llms.txt"
grep -Fq "$url/setup.md" "$tmp/llms.txt"
curl -fsS "$url/api/v1/onboarding.prompt" |
  jq -e --arg setup "$url/setup.md" '.data.prompt | contains($setup) and (split("\n") | length == 3)' >/dev/null
pass

step="atomic claim and completion evidence"
claim="$(zack add "Claim $suffix" --assignee null --json | jq -er '.data.num')"
agent claim "$claim" --json | jq -e '.ok and .data.status == "doing"' >/dev/null
rc=0
zack claim "$claim" --json >"$tmp/claim.json" || rc=$?
[[ "$rc" == 5 ]]
jq -e '.ok == false and .data.code == "conflict"' "$tmp/claim.json" >/dev/null
rc=0
agent done "$claim" --json >"$tmp/done.json" || rc=$?
[[ "$rc" == 2 ]]
jq -e '.ok == false and (.summary | contains("note"))' "$tmp/done.json" >/dev/null
agent_stand "$claim"
agent done "$claim" --note 'Smoke checks passed.' --json | jq -e '.ok and .data.status == "done"' >/dev/null
zack comment list "$claim" --json | jq -e 'any(.data[]; .body == "Smoke checks passed.")' >/dev/null
pass

step="wiki patch and version"
doc="smoke-$suffix"
printf '# Check

Before
' >"$tmp/doc.md"
zack doc create "$doc" "Smoke doc" -F "$tmp/doc.md" --json >/dev/null
agent doc edit "$doc" --old Before --new After --json | jq -e '.data.bodyMd | contains("After")' >/dev/null
zack doc history "$doc" --json | jq -e '.data | length == 2' >/dev/null
pass

step="SSE event after committed write"
curl -fsSN --max-time 10 -H "authorization: Bearer $token" "$url/api/v1/stream" >"$tmp/events" 2>/dev/null &
stream_pid=$!
for _ in {1..60}; do grep -q '^: connected' "$tmp/events" && break; sleep .1; done
grep -q '^: connected' "$tmp/events"
id="$(zack add "SSE $suffix" --json | jq -er '.data | .id')"
for _ in {1..60}; do grep -q "$id" "$tmp/events" && break; sleep .1; done
sed -n 's/^data: //p' "$tmp/events" | jq -es --arg id "$id" 'any(.[]; .id == $id and .op == "task.create")' >/dev/null
pass
