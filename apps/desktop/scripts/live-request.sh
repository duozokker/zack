#!/usr/bin/env bash
# The whole way of an agent's request against a running dev server, driven through the desktop
# app's own code paths, with the agent reading the result the way an agent does (request.wait):
#
#   1. A question: the card shows it, key 2 answers it, request.wait returns that answer.
#   2. A clarification in two steps: two Enters in one turn take only the first step (the
#      second question is on screen first); Enter, Enter a moment apart answer both.
#   3. A credential handed to the person: typed, then left by the rail, Esc or a modal, it is gone
#      (Enter in the reopened field sends nothing, request.wait still waits); typed and sent,
#      it arrives.
#
#   ZACK_URL=http://localhost:4391 ZACK_DEV_OTP=424242 ZACK_LIVE_EMAIL=toni@example.test \
#     apps/desktop/scripts/live-request.sh "$CARGO_TARGET_DIR/debug/zack-desktop"
#
# The email must be allowed on the server (ZACK_ALLOWED_EMAILS) and the server needs
# ZACK_REQUEST_SECRET_KEY for part 3. Tokens and the desktop session live in a temporary
# directory that is removed at the end. Needs curl, jq and bun; on Linux headless, a Vulkan
# adapter as for scripts/smoke.py.
set -euo pipefail

binary="$(realpath "$1")"
url="${ZACK_URL:?Set ZACK_URL to the dev server}"
email="${ZACK_LIVE_EMAIL:?Set ZACK_LIVE_EMAIL to an allowed email}"
otp="${ZACK_DEV_OTP:?Set ZACK_DEV_OTP to the fixed dev login code}"
root="$(cd "$(dirname "$0")/../../.." && pwd)"
out="${ZACK_LIVE_OUT:-$root/apps/desktop/out}"
work="$(mktemp -d)"
chmod 700 "$work"
waiter=""
trap '[[ -z "$waiter" ]] || kill "$waiter" 2>/dev/null || true; rm -rf "$work"' EXIT
mkdir -p "$out"

post() { curl -fsS -m 30 -H 'content-type: application/json' "$@"; }
curl -fsS -H 'content-type: application/json' --data "$(jq -nc --arg e "$email" '{email:$e,type:"sign-in"}')" \
  "$url/api/auth/email-otp/send-verification-otp" >/dev/null
post -c "$work/cookie" --data "$(jq -nc --arg e "$email" --arg o "$otp" '{email:$e,otp:$o}')" \
  "$url/api/auth/sign-in/email-otp" >/dev/null
session() { post -b "$work/cookie" --data "$2" "$url/api/v1/op/$1"; }
me="$(session me '{}' | jq -er '.data.id')"
session token.create '{"name":"desktop-live"}' | jq -er '.data.token' >"$work/person"

agent="live-agent-$(date +%s)"
zack() { ZACK_URL="$url" ZACK_TOKEN="$(cat "$work/person")" XDG_CONFIG_HOME="$work/cli" bun "$root/packages/cli/src/main.ts" "$@" </dev/null; }
zack agent create "$agent" --json >/dev/null
zack token create "$agent-token" --actor "$agent" --json | jq -er '.data.token' >"$work/agent"
as_agent() { post -H "authorization: Bearer $(cat "$work/agent")" --data "$2" "$url/api/v1/op/$1"; }

deadline="$(date -u -d '+3 hours' +%Y-%m-%dT%H:%M:%SZ)"
id="$(as_agent request.ask "$(jq -nc --arg d "$deadline" '{
  question: "Welche Variante der Startseite soll ich bauen?",
  activity: "Ich baue die Navigation weiter.",
  blocker: "Das Raster hängt an dieser Entscheidung.",
  options: ["Schmal, eine Spalte", "Breit mit Seitenleiste", "Beide als Entwurf"],
  recommended: "Breit mit Seitenleiste",
  reason: "Die Seitenleiste zeigt Termine ohne Klick.",
  fallback: "Ich baue die breite Variante.",
  deadline: $d}')" | jq -er '.data.id')"
echo "asked $id"

# The agent waits the way an agent does: request.wait, again and again, until it is answered.
(
  for _ in $(seq 1 150); do
    reply="$(as_agent request.wait "$(jq -nc --arg id "$id" '{id:$id,seconds:12}')")"
    [[ "$(jq -r '.data.state' <<<"$reply")" == pending ]] || { jq -c '.data' <<<"$reply" >"$work/answer"; exit 0; }
  done
) &
waiter=$!

# The desktop app, signed in with the person's token, runs `events` and is captured as `name`.
mkdir -p "$work/desk/zack"
jq -nc --arg u "$url" --arg t "$(cat "$work/person")" --arg i "$me" '{file:{url:$u,token:$t,id:$i}}' \
  >"$work/desk/zack/desktop-session.json"
desk() {
  echo "{\"events\":$2}" >"$work/script.json"
  env -u ZACK_MOCK -u ZACK_TOKEN XDG_CONFIG_HOME="$work/desk" ZACK_URL="$url" "$binary" --realtime --scale 1 --size 1440x1000 \
    --settle --scene inbox --script "$work/script.json" --at 14 \
    --snap "$out/$1.png" --tree "$out/$1.json" >"$out/$1.log" 2>&1
}
shows() { jq -e --arg t "$2" '[.elements[] | .text] | index($t) != null' "$out/$1.json" >/dev/null; }
has_key() { jq -e --arg k "$2" '[.elements[] | .key] | index($k) != null' "$out/$1.json" >/dev/null; }
# A plain command, so that `set -e` stops the run when the key is there.
lacks_key() { if has_key "$1" "$2"; then echo "FAIL $1 shows $2" >&2; return 1; fi; }
state_of() { as_agent request.wait "$(jq -nc --arg id "$1" '{id:$id,seconds:0}')" | jq -r '.data.state'; }

# Only one card waits in a fresh workspace, so the question is on top; key 2 answers it.
desk live-answered '[{"t":8,"type":"key","name":"2"}]'
shows live-answered "„Breit mit Seitenleiste“ · $agent arbeitet weiter"

wait "$waiter"
waiter=""
jq -e '.state == "answered" and .answer == "Breit mit Seitenleiste"' "$work/answer" >/dev/null
echo "PASS 1 question: the agent's request.wait returned $(cat "$work/answer")"

# 2. A clarification in two steps, on a task the agent works on.
num="$(session task.create "$(jq -nc --arg a "$agent" '{title:"Startseite neu aufbauen",assignee:$a}')" | jq -er '.data.num')"
clarify="$(as_agent request.clarify "$(jq -nc --argjson n "$num" --arg d "$deadline" '{task:$n,deadline:$d,questions:[
  {question:"Welche Breite soll die Startseite haben?",options:["Schmal","Breit"],recommended:"Breit"},
  {question:"Mit Seitenleiste?",options:["Ja","Nein"],recommended:"Nein"}]}')" | jq -er '.data.id')"
# Two Enters in the same turn: the first takes step one, the second finds step two not yet
# on screen and answers nothing.
desk live-clarify-held '[{"t":8,"type":"key","name":"Enter"},{"t":8,"type":"key","name":"Enter"}]'
shows live-clarify-held "Frage 2 von 2"
shows live-clarify-held "Mit Seitenleiste?"
lacks_key live-clarify-held inbox-receipt
[[ "$(state_of "$clarify")" == pending ]]
desk live-clarify '[{"t":8,"type":"key","name":"Enter"},{"t":9.5,"type":"key","name":"Enter"}]'
shows live-clarify "„Breit“, „Nein“ · $agent arbeitet weiter"
reply="$(as_agent request.wait "$(jq -nc --arg id "$clarify" '{id:$id,seconds:0}')" | jq -c '.data')"
jq -e '.state == "answered"' <<<"$reply" >/dev/null
grep -q Breit <<<"$reply"
grep -q Nein <<<"$reply"
echo "PASS 2 clarification: one turn's second Enter waited for step two; request.wait returned $reply"

# 3. A credential handed to the person: the agent it names has never connected, so the
# owner delivers it. A made-up value.
helper="live-helfer-$(date +%s)"
zack agent create "$helper" --json >/dev/null
handoff="$(as_agent request.handoff "$(jq -nc --arg d "$deadline" --arg h "$helper" '{need:"Zugang zur Lantern-Testumgebung",
  why:"Ohne Zugang kein Testversand.",done:"Der Testversand läuft durch.",form:"credential",
  target:$h,deadline:$d}')" | jq -er '.data.id')"
value="beispiel-wert-123"
open_and_type='{"t":8,"type":"tap","key":"request-credential-open"},{"t":8.4,"type":"type","text":"'"$value"'","every":0.01}'
send_again='{"t":10.4,"type":"tap","key":"request-credential-open"},{"t":10.9,"type":"key","name":"Enter"}'
# Typed, then away by the rail and back: the reopened field is empty, Enter sends nothing.
desk live-credential-rail "[$open_and_type,{\"t\":9.2,\"type\":\"tap\",\"key\":\"nav-today\"},{\"t\":9.8,\"type\":\"tap\",\"key\":\"nav-inbox\"},$send_again]"
has_key live-credential-rail request-credential
lacks_key live-credential-rail inbox-receipt
[[ "$(state_of "$handoff")" == pending ]]
# Typed, then Esc: the same.
desk live-credential-esc "[$open_and_type,{\"t\":9.2,\"type\":\"key\",\"name\":\"Escape\"},$send_again]"
has_key live-credential-esc request-credential
lacks_key live-credential-esc inbox-receipt
[[ "$(state_of "$handoff")" == pending ]]
# Typed, then Einstellungen opened over it and closed: the same.
desk live-credential-modal "[$open_and_type,{\"t\":9.2,\"type\":\"tap\",\"key\":\"settings-open\"},{\"t\":9.8,\"type\":\"key\",\"name\":\"Escape\"},$send_again]"
has_key live-credential-modal request-credential
lacks_key live-credential-modal inbox-receipt
[[ "$(state_of "$handoff")" == pending ]]
# Typed and sent: it arrives, so the runs above would have sent a value they still held.
desk live-credential-sent "[$open_and_type,{\"t\":9.4,\"type\":\"key\",\"name\":\"Enter\"}]"
has_key live-credential-sent inbox-receipt
if grep -q "$value" "$out"/live-credential-*.json "$out"/live-credential-*.log; then
  echo "FAIL the typed value is in a capture" >&2; exit 1
fi
[[ "$(state_of "$handoff")" != pending ]]
echo "PASS 3 credential: gone after the rail, Esc and Einstellungen (request.wait still pending), delivered when sent"
