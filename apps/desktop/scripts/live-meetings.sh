#!/usr/bin/env bash
# Meetings against a running dev server, its own database and the fake Google Workspace the
# meeting tests use (scripts/fake-google.ts), every name and line made up:
#
#   1. The owner turns the area on and connects Google on the desktop's Meetings page, pasting
#      a service-account key generated for this run. The key is in no screenshot, tree or log.
#   2. A meeting of the owner and a second person arrives (meeting.sync); with no model key the
#      rehearsal extractor reads it. Its card is the owner's alone.
#   3. The second person's desktop shows nothing of it: Inbox, Meetings, Verlauf and search.
#   4. The owner opens the card's details, changes a task's title and accepts all: the server
#      has exactly that wording. The second person still sees no title, text or people.
#   5. "Mit dem Team teilen", confirmed: now the second person's list has it.
#   6. "Löschen", "Wirklich löschen": gone for both.
#
#   ZACK_URL=http://localhost:4391 ZACK_DEV_OTP=424242 ZACK_LIVE_EMAIL=toni@example.test \
#   ZACK_LIVE_OTHER=lea@example.test FAKE_GOOGLE=http://127.0.0.1:4360 \
#     apps/desktop/scripts/live-meetings.sh "$CARGO_TARGET_DIR/debug/zack-desktop"
#
# The server runs with ZACK_MEETING_REHEARSAL=1 and ZACK_GOOGLE_API_BASE=$FAKE_GOOGLE. Needs
# curl, jq, openssl and bun; on Linux headless, a Vulkan adapter as for scripts/smoke.py. The
# summary is written to $ZACK_LIVE_OUT/live-meetings.json.
set -Eeuo pipefail
trap 'echo "live-meetings.sh: failed at line $LINENO" >&2' ERR

binary="$(realpath "$1")"
url="${ZACK_URL:?Set ZACK_URL to the dev server}"
email="${ZACK_LIVE_EMAIL:?Set ZACK_LIVE_EMAIL to an allowed email}"
other="${ZACK_LIVE_OTHER:?Set ZACK_LIVE_OTHER to a second, invented email}"
otp="${ZACK_DEV_OTP:?Set ZACK_DEV_OTP to the fixed dev login code}"
fake="${FAKE_GOOGLE:?Set FAKE_GOOGLE to the fake Google Workspace}"
root="$(cd "$(dirname "$0")/../../.." && pwd)"
out="${ZACK_LIVE_OUT:-$root/apps/desktop/out}"
work="$(mktemp -d)"
chmod 700 "$work"
trap 'rm -rf "$work"' EXIT
mkdir -p "$out" "$work/home"

post() { curl -fsS -m 30 -H 'content-type: application/json' "$@"; }
# Signs in with the dev code; the server limits sign-ins per minute, so a refusal waits a little.
login() {
  local attempt
  for attempt in 1 2 3 4 5 6; do
    curl -fsS -H 'content-type: application/json' --data "$(jq -nc --arg e "$1" '{email:$e,type:"sign-in"}')" \
      "$url/api/auth/email-otp/send-verification-otp" >/dev/null 2>&1 || true
    post -c "$2" --data "$(jq -nc --arg e "$1" --arg o "$otp" '{email:$e,otp:$o}')" "$url/api/auth/sign-in/email-otp" \
      >/dev/null 2>&1 && return 0
    sleep $((attempt * 15))
  done
  echo "sign-in refused for the test address" >&2
  return 1
}
op() {
  local name="$1" data="$2" reply
  shift 2
  reply="$(curl -sS -m 60 -H 'content-type: application/json' "$@" --data "$data" "$url/api/v1/op/$name")"
  if ! jq -e '.ok' <<<"$reply" >/dev/null 2>&1; then
    echo "$name: $(jq -c '.error // .' <<<"$reply" 2>/dev/null || echo "$reply" | head -c 300)" >&2
    return 1
  fi
  echo "$reply"
}
owner() { op "$1" "$2" -b "$work/owner.cookie"; }
second() { op "$1" "$2" -b "$work/other.cookie"; }
control() { post --data "$2" "$fake/_fake/$1" >/dev/null; }
check() { "$@" || { echo "FAIL: $*" >&2; exit 1; }; }
has_key() { jq -e --arg k "$2" '[.elements[] | .key] | index($k) != null' "$1" >/dev/null; }

login "$email" "$work/owner.cookie"
me="$(owner me '{}' | jq -er '.data.id')"
# The transcript names speakers as Zack knows them, so the owner's own line is theirs.
speaker="$(owner me '{}' | jq -er '.data.name')"
owner area.set '{"area":"meetings","enabled":true}' >/dev/null
# The second person: invited once by the owner (invented address), then signed in.
owner invite.create "$(jq -nc --arg e "$other" '{email:$e,name:"Lea Sommer"}')" >/dev/null 2>&1 || true
login "$other" "$work/other.cookie"
lea="$(second me '{}' | jq -er '.data.id')"
lea_handle="$(second me '{}' | jq -er '.data.handle')"
(cd "$root" && bun --env-file=.env apps/desktop/scripts/live-stapel.ts clear "$me")
# Earlier runs' meetings go, so this run's row is on screen.
for old in $(owner meeting.list '{"limit":12}' | jq -r '.data[] | select(.yours and ((.title // "") | test("^Pilotplanung Hafenblick [0-9]+$"))) | .id'); do
  owner meeting.delete "$(jq -nc --arg i "$old" '{id:$i}')" >/dev/null
done

# A desktop session per person.
for who in owner other; do
  cookie="$work/$who.cookie"
  token="$(op token.create "{\"name\":\"desktop-live-meetings-$who\"}" -b "$cookie" | jq -er '.data.token')"
  id="$(op me '{}' -b "$cookie" | jq -er '.data.id')"
  mkdir -p "$work/desk-$who/zack"
  jq -nc --arg u "$url" --arg t "$token" --arg i "$id" '{file:{url:$u,token:$t,id:$i}}' >"$work/desk-$who/zack/desktop-session.json"
done
# The desktop app, signed in as `who`, runs `events` from `scene` and is captured as `name`.
desk() {
  local who="$1" name="$2" scene="$3" events="$4" at="$5"
  echo "{\"events\":$events}" >"$work/script.json"
  env -u ZACK_MOCK -u ZACK_TOKEN HOME="$work/home" XDG_CONFIG_HOME="$work/desk-$who" ZACK_URL="$url" "$binary" \
    --realtime --scale 1 --size 1440x1000 --settle --scene "$scene" --script "$work/script.json" --at "$at" \
    --snap "$out/$name.png" --tree "$out/$name.json" >"$out/$name.log" 2>&1
}

stamp="$(date +%s)"
title="Pilotplanung Hafenblick $stamp"
code="live-$stamp"
# Every checked phrase carries this run's stamp, so what earlier runs left behind cannot match.
own_task="den Messplan $stamp für hafenblick bis Freitag"
ask_task="die Prüfliste $stamp für den Pilot ergänzen"
decided="Wir bleiben bei zwölf Messpunkten $stamp, das ist entschieden."
quiet="Der Raum im dritten Stock ist für den Pilot zu klein $stamp."

# 1. Connect Google on the desktop with a key made for this run.
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$work/key.pem" 2>/dev/null
control trust "$(jq -nc --rawfile p "$work/key.pem" '{pem:$p}')"
control user "$(jq -nc --arg e "$email" '{email:$e,name:"Toni Hartwig"}')"
control user "$(jq -nc --arg e "$other" '{email:$e,name:"Lea Sommer"}')"
key="$(jq -nc --rawfile p "$work/key.pem" '{type:"service_account",client_email:"zack@example.iam.gserviceaccount.com",
  client_id:"1234567890",private_key:$p,token_uri:"https://oauth2.googleapis.com/token"}')"
desk owner live-meetings-verbinden meetings "$(jq -nc --arg e "$email" --arg k "$key" '[
  {t: 8, type: "tap", key: "meetings-google-connect"},
  {t: 8.6, type: "tap", key: "meetings-admin"},
  {t: 8.8, type: "type", text: $e, every: 0.01},
  {t: 9.6, type: "tap", key: "meetings-key"},
  {t: 9.9, type: "paste", text: $k},
  {t: 10.5, type: "tap", key: "meetings-connect-save"}]')" 16
connected="$(owner meeting.status '{}' | jq -c '.data.platforms[] | select(.provider == "google") | {connected, account, problem}')"
check test "$(jq -r '.connected' <<<"$connected")" = true
for file in "$out"/live-meetings-verbinden.*; do
  check test -z "$(grep -l 'PRIVATE KEY' "$file" || true)"
done
echo "PASS 1 Google connected from the desktop: $connected; the key is in no kept file"

# 2. A meeting of both arrives and is read by the rehearsal extractor.
start="$(date -u -d '-50 minutes' +%Y-%m-%dT%H:%M:%SZ)" end="$(date -u -d '-10 minutes' +%Y-%m-%dT%H:%M:%SZ)"
control event "$(jq -nc --arg o "$email" --arg t "$title" --arg s "$start" --arg c "$code" --arg a "$email" --arg b "$other" '{
  owner: $o, event: {id: ("evt-" + $c), summary: $t, start: {dateTime: $s}, organizer: {email: $o, self: true},
  attendees: [{email: $a}, {email: $b}], conferenceData: {conferenceId: $c}}}')"
control meeting "$(jq -nc --arg o "$email" --arg c "$code" --arg s "$start" --arg e "$end" --arg a "$email" --arg b "$other" \
  --arg own "Ich schreibe $own_task." --arg q "$quiet" --arg r "$speaker" --arg ask "Lea, kannst du $ask_task?" \
  --arg d "$decided" '{organizer: $o, code: $c, start: $s, end: $e, people: [$a, $b],
  lines: [[$r, $own], [$r, $ask], ["Lea Sommer", $d], ["Lea Sommer", $q]]}')"
meeting=""
for _ in $(seq 1 30); do
  owner meeting.sync '{}' >/dev/null
  sleep 2
  meeting="$(owner meeting.list '{"limit":12}' | jq -r --arg t "$title" '[.data[] | select(.title == $t)][0].id // empty')"
  [[ -n "$meeting" ]] && [[ "$(owner meeting.get "{\"id\":\"$meeting\"}" | jq -r '.data.state')" == ready ]] && break
done
check test -n "$meeting"
got="$(owner meeting.get "$(jq -nc --arg i "$meeting" '{id:$i}')" | jq -c '.data')"
check test "$(jq -r '.state' <<<"$got")" = ready
open="$(jq -c '[.proposals[] | select(.state == "open") | {id, kind, title: .proposed.title}]' <<<"$got")"
check test "$(jq 'length' <<<"$open")" -ge 2
echo "PASS 2 the meeting arrived and was read: $(jq -c '{state, shared, proposals: [.proposals[] | .kind]}' <<<"$got")"

# 3. The second person's desktop shows nothing of it.
secret_bits=("$title" "$quiet" "Prüfliste $stamp" "zwölf Messpunkten $stamp" "Messplan $stamp")
nothing() {
  local label="$1"; shift
  for file in "$@"; do
    for bit in "${secret_bits[@]}"; do
      if grep -qF -- "$bit" "$file"; then echo "FAIL $label: \"$bit\" in $(basename "$file")" >&2; exit 1; fi
    done
  done
}
desk other live-meetings-lea-inbox inbox '[]' 10
desk other live-meetings-lea-liste meetings '[]' 10
desk other live-meetings-lea-verlauf verlauf '[]' 10
desk other live-meetings-lea-suche today '[{"t":8,"type":"key","name":"/"},{"t":8.6,"type":"type","text":"Pilotplanung","every":0.02}]' 12
# The search field holds what Lea typed herself (exactly the query); everything else in the tree
# is what she was shown, and the title is longer than the query.
jq 'walk(if . == "Pilotplanung" then null else . end)' "$out/live-meetings-lea-suche.json" >"$work/suche.json"
nothing "before accepting" "$out"/live-meetings-lea-{inbox,liste,verlauf}.json "$work/suche.json" "$out"/live-meetings-lea-*.log
searched="$(second search '{"query":"Pilotplanung"}' | jq -c '.data')"
nothing "server search" <(echo "$searched")
# Refused for the second person (the refusal is the point, so it is not an error here).
check test -z "$({ second meeting.get "$(jq -nc --arg i "$meeting" '{id:$i}')" 2>/dev/null || true; } | jq -r '.data.title // empty')"
echo "PASS 3 nothing of the private meeting in the second person's Inbox, Meetings, Verlauf or search"

# 4. The owner opens the card's details, changes a title, accepts all.
first_task="$(jq -r '[.[] | select(.kind == "task")][0].id' <<<"$open")"
desk owner live-meetings-karte inbox '[]' 10
row="$(owner inbox.list '{"includeAllKinds":true}' | jq -r --arg m "$meeting" '[.data[] | select(.meetingId == $m)][0].id')"
check has_key "$out/live-meetings-karte.json" "card-$row"
desk owner live-meetings-details inbox "$(jq -nc --arg f "proposal-title-$first_task" '[
  {t: 8, type: "key", name: "Enter"},
  {t: 9, type: "tap", key: $f}, {t: 9.3, type: "key", name: "End"},
  {t: 9.5, type: "type", text: " (mit Raumplan)", every: 0.02}]')" 11.5
# "Alle annehmen" is offered only where the whole list is in view at once; otherwise each
# proposal is accepted under its own quote, the edited one first.
if has_key "$out/live-meetings-details.json" "proposals-accept-all"; then
  accepts='[{"t":11,"type":"tap","key":"proposals-accept-all"}]'
else
  accepts="$(jq -c --arg f "$first_task" '[$f] + ([.[].id] - [$f]) | to_entries
    | map({t: (11 + 1.5 * .key), type: "tap", key: ("proposal-accept-" + .value)})' <<<"$open")"
fi
desk owner live-meetings-angenommen inbox "$(jq -nc --arg f "proposal-title-$first_task" --argjson a "$accepts" '[
  {t: 8, type: "key", name: "Enter"},
  {t: 9, type: "tap", key: $f}, {t: 9.3, type: "key", name: "End"},
  {t: 9.5, type: "type", text: " (mit Raumplan)", every: 0.02}] + $a')" 16
after="$(owner meeting.get "$(jq -nc --arg i "$meeting" '{id:$i}')" | jq -c '.data')"
check test "$(jq '[.proposals[] | select(.state == "open")] | length' <<<"$after")" = 0
edited="$(jq -r --arg p "$first_task" '.tasks[]? | .title' <<<"$after" | grep -F '(mit Raumplan)' || true)"
check test -n "$edited"
echo "PASS 4 accepted from the card's details; the task is called \"$edited\""
desk other live-meetings-lea-danach meetings '[]' 10
secret_bits=("$title" "$quiet")
nothing "after accepting" "$out"/live-meetings-lea-danach.*
echo "PASS 4b the second person still sees no title, line or people of the meeting"

# 5. Shared, confirmed: now the second person has it.
desk owner live-meetings-geteilt meetings "$(jq -nc --arg r "meeting-row-$meeting" '[
  {t: 8, type: "scroll", x: 720, y: 600, dy: -3000},
  {t: 8.6, type: "tap", key: $r},
  {t: 9.6, type: "scroll", x: 720, y: 600, dy: -4000},
  {t: 10.2, type: "tap", key: "meeting-share"},
  {t: 10.8, type: "tap", key: "meeting-share-confirm"}]')" 13.5
check test "$(owner meeting.get "$(jq -nc --arg i "$meeting" '{id:$i}')" | jq -r '.data.shared')" = true
desk other live-meetings-lea-geteilt meetings '[]' 10
check has_key "$out/live-meetings-lea-geteilt.json" "meeting-row-$meeting"
echo "PASS 5 shared after the confirmation; the second person's list has it"

# 6. Deleted in two steps: gone for both.
desk owner live-meetings-geloescht meetings "$(jq -nc --arg d "meeting-delete-$meeting" '[
  {t: 8, type: "scroll", x: 720, y: 600, dy: -3000},
  {t: 8.6, type: "tap", key: $d}, {t: 9.2, type: "tap", key: $d}]')" 12
check test -z "$({ owner meeting.get "$(jq -nc --arg i "$meeting" '{id:$i}')" 2>/dev/null || true; } | jq -r '.data.id // empty')"
desk other live-meetings-lea-weg meetings '[]' 10
check test -z "$(has_key "$out/live-meetings-lea-weg.json" "meeting-row-$meeting" && echo there)"
echo "PASS 6 deleted with Löschen, Wirklich löschen; gone for both"

# No meeting text in any log, for either person.
secret_bits=("$quiet" "zwölf Messpunkten $stamp" "Prüfliste $stamp" "Messplan $stamp" "$title")
nothing "logs" "$out"/live-meetings-*.log
echo "PASS 7 no meeting text in any log"

jq -n --arg m "$meeting" --argjson c "$connected" --arg e "$edited" --arg h "$lea_handle" --argjson p "$open" \
  '{meeting: $m, google: $c, proposals: [$p[] | .kind], accepted_title: $e, second_person: $h}' >"$out/live-meetings.json"
echo ok
