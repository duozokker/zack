#!/usr/bin/env bash
# A full pile, made up, against a running dev server and its own database: one
# agent proposes 25 drafts and, after a pause, 20 more; a second agent three, a third one; two
# questions, a key request and the day's wiki digest wait; the first agent also puts a task on
# the person's list. Then:
#
#   1. The count: what the web counts (`waitingCards` over `inbox.list {includeAllKinds}`, the
#      header, rail and badge) and what `prime` says, against the desktop's header and rail,
#      and the desktop's pile card by card (↓ through it), against the web's cards.
#   2. A burst: three drafts ticked and taken in one step, Z takes all three back; taken again;
#      then the rest discarded with ← ←. Each step is checked on the server.
#
#   ZACK_URL=http://localhost:4391 ZACK_DEV_OTP=424242 ZACK_LIVE_EMAIL=toni@example.test \
#     apps/desktop/scripts/live-stapel.sh "$CARGO_TARGET_DIR/debug/zack-desktop"
#
# The person's open Inbox is cleared first (in the dev database only). Needs curl, jq and bun;
# on Linux headless, a Vulkan adapter as for scripts/smoke.py. The summary is written to
# $ZACK_LIVE_OUT/live-stapel.json.
set -Eeuo pipefail
trap 'echo "live-stapel.sh: failed at line $LINENO" >&2' ERR

binary="$(realpath "$1")"
url="${ZACK_URL:?Set ZACK_URL to the dev server}"
email="${ZACK_LIVE_EMAIL:?Set ZACK_LIVE_EMAIL to an allowed email}"
otp="${ZACK_DEV_OTP:?Set ZACK_DEV_OTP to the fixed dev login code}"
root="$(cd "$(dirname "$0")/../../.." && pwd)"
out="${ZACK_LIVE_OUT:-$root/apps/desktop/out}"
work="$(mktemp -d)"
chmod 700 "$work"
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

post() { curl -fsS -m 30 -H 'content-type: application/json' "$@"; }
# The dev code is fixed; a send refused by the rate limit still lets it sign in.
curl -fsS -H 'content-type: application/json' --data "$(jq -nc --arg e "$email" '{email:$e,type:"sign-in"}')" \
  "$url/api/auth/email-otp/send-verification-otp" >/dev/null || true
post -c "$work/cookie" --data "$(jq -nc --arg e "$email" --arg o "$otp" '{email:$e,otp:$o}')" \
  "$url/api/auth/sign-in/email-otp" >/dev/null
# An operation's reply; a refusal names the operation and the server's error (never a token).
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
session() { op "$1" "$2" -b "$work/cookie"; }
me="$(session me '{}' | jq -er '.data.id')"
handle="$(session me '{}' | jq -er '.data.handle')"
session token.create '{"name":"desktop-live-stapel"}' | jq -er '.data.token' >"$work/person"
db() { (cd "$root" && bun --env-file=.env apps/desktop/scripts/live-stapel.ts "$@"); }
db clear "$me"
# The key request needs the Schlüssel area; this local workspace may have it off.
session area.set '{"area":"keys","enabled":true}' >/dev/null

stamp="$(date +%s)"
zack() { ZACK_URL="$url" ZACK_TOKEN="$(cat "$work/person")" XDG_CONFIG_HOME="$work/cli" bun "$root/packages/cli/src/main.ts" "$@" </dev/null; }
planer="planer-$stamp" messer="messer-$stamp" foto="foto-$stamp"
for agent in "$planer" "$messer" "$foto"; do
  zack agent create "$agent" --json >/dev/null
  zack token create "$agent-token" --actor "$agent" --json | jq -er '.data.token' >"$work/$agent"
done
as() { op "$2" "$3" -H "authorization: Bearer $(cat "$work/$1")"; }
draft() { as "$1" task.create "$(jq -nc --arg t "$2" --arg h "$handle" '{title:$t,assignee:$h}')" >/dev/null; }
for n in $(seq -w 1 25); do draft "$planer" "Workshop-Punkt $n"; done
for n in $(seq -w 1 20); do draft "$planer" "Angebotsdetail $n"; done
for title in "Messplan für den Pilot" "Sensoren bestellen" "Termin mit der Werkstatt"; do draft "$messer" "$title"; done
draft "$foto" "Fotos vom Workshop sortieren"
# The person's own agent puts a task on their list: a Notiert row, not a card.
as "$planer" task.create "$(jq -nc --arg h "$handle" '{title:"Belege vom Workshop ablegen",assignee:$h,confirmed:true}')" >/dev/null
deadline="$(date -u -d '+3 hours' +%Y-%m-%dT%H:%M:%SZ)"
ask() {
  as "$1" request.ask "$(jq -nc --arg q "$2" --arg d "$deadline" '{question:$q, activity:"Ich bereite den Versand vor.",
    blocker:"Der Versand wartet auf deine Antwort.", options:["Ja","Nein"], recommended:"Ja",
    reason:"So stört der Test niemanden.", fallback:"Ich nehme Ja.", deadline:$d}')" >/dev/null
}
ask "$planer" "Soll ich die Einladung heute verschicken?"
ask "$messer" "Soll ich die Testnachrichten nur an dich schicken?"
session key.create "$(jq -nc --arg b "lantern-$stamp" '{bundle:$b, purpose:"Testumgebung von Lantern Chat", variables:["LANTERN_TEST_TOKEN"]}')" >/dev/null
# By the service's name: earlier runs left services with the same variable.
as "$messer" key.request "$(jq -nc --arg b "lantern-$stamp" '{name:$b,reason:"Testnachrichten an das Testkonto schicken",minutes:30}')" >/dev/null
db shift "$me"
db digest "$me"

# 1. The count.
web() { session inbox.list '{"includeAllKinds":true}' | db count; }
web >"$work/web.json"
prime="$(session prime '{}' | jq '[.data.inbox[]] | add // 0')"
waiting="$(jq .waiting "$work/web.json")"
echo "web: $waiting cards from $(jq .rows "$work/web.json") rows; prime: $prime"

mkdir -p "$work/desk/zack"
jq -nc --arg u "$url" --arg t "$(cat "$work/person")" --arg i "$me" '{file:{url:$u,token:$t,id:$i}}' \
  >"$work/desk/zack/desktop-session.json"
desk() {
  echo "{\"events\":$2}" >"$work/script.json"
  env -u ZACK_MOCK -u ZACK_TOKEN XDG_CONFIG_HOME="$work/desk" ZACK_URL="$url" "$binary" --realtime --scale 1 --size 1440x1000 \
    --settle --scene inbox --script "$work/script.json" --at "${3:-12}" \
    --snap "$out/$1.png" --tree "$out/$1.json" >"$out/$1.log" 2>&1
}
texts() { jq -r '.elements[] | .text // empty' "$out/$1.json"; }
top() { jq -r '[.elements[] | .key // empty | select(startswith("card-") and . != "card-sender" and . != "card-opened" and . != "card-stand")][0] // "" | ltrimstr("card-")' "$out/$1.json"; }
downs() { jq -nc --argjson n "$1" --argjson at "${2:-8}" '[range($n) | {t: ($at + . * 0.4), type: "key", name: "Down"}]'; }
check() { if ! "$@"; then echo "FAIL: $*" >&2; exit 1; fi; }
# grep without -q reads all of jq's output; -q would stop early and pipefail would fail the match.
shows() { texts "$1" | grep -Fx -- "$2" >/dev/null; }

desk live-stapel '[]'
header="$(texts live-stapel | grep -E '^[0-9]+ Karten? warten? auf dich$|^Nichts wartet auf dich\.$' | head -1)"
desktop="$(grep -oE '^[0-9]+' <<<"$header" || echo 0)"
echo "desktop: $header"
check test "$desktop" = "$waiting"
check test "$prime" = "$waiting"
check shows live-stapel "Für dich · $waiting"
# The pile, card by card: each desktop card is one of the web's cards, none twice.
: >"$work/pile"
for n in $(seq 0 $((waiting - 1))); do
  desk "live-pile-$n" "$(downs "$n")"
  card="$(top "live-pile-$n")"
  title="$(texts "live-pile-$n" | grep -E 'Entwürfe von @|Punkte im Wiki|möchte|\?$' | head -1 || true)"
  echo "  $n: $card  $title"
  echo "$card" >>"$work/pile"
done
check test "$(sort -u "$work/pile" | wc -l)" = "$waiting"
while read -r card; do
  check jq -e --arg c "$card" '[.cards[] | select(.key == $c or (.ids | index($c)))] | length == 1' "$work/web.json" >/dev/null
done <"$work/pile"
desk live-notiert '[{"t":8,"type":"key","name":"n"}]'
check shows live-notiert "Belege vom Workshop ablegen"

# 2. The first go: 25 drafts, one card.
at="$(grep -n "^burst:$planer:" "$work/pile" | while IFS=: read -r line _; do
  n=$((line - 1)); if shows "live-pile-$n" "25 Entwürfe von @$planer"; then echo "$n"; fi; done | head -1)"
check test -n "$at"
desk live-burst-open "$(downs "$at" | jq -c '. + [{t: 10, type: "key", name: "Enter"}]')" 13
mapfile -t ticks < <(jq -r '.elements[] | .key // empty | select(startswith("burst-tick-") and . != "burst-tick-all")' "$out/live-burst-open.json" | head -3)
check test "${#ticks[@]}" = 3
taps="$(printf '%s\n' "${ticks[@]}" | jq -R . | jq -sc 'to_entries | map({t: (11 + .key * 0.4), type: "tap", key: .value})')"
ids="$(printf '%s\n' "${ticks[@]}" | sed 's/^burst-tick-//' | jq -R . | jq -sc .)"
status() { # the status of the ticked drafts' tasks on the server
  session inbox.list '{"includeAllKinds":true}' >"$work/rows.json"
  jq -c --argjson ids "$ids" '[.data[] | select(.id as $i | $ids | index($i))] | length' "$work/rows.json"
}
# Taken and undone in one sitting: one write, one undo.
desk live-burst-undo "$(downs "$at" | jq -c --argjson taps "$taps" '. + [{t: 10, type: "key", name: "Enter"}] + $taps + [{t: 13, type: "key", name: "1"}, {t: 17, type: "key", name: "z"}]')" 22
check shows live-burst-undo "25 Entwürfe von @$planer"
check test "$(status)" = 3
# Taken: the card stays with the other 22.
desk live-burst-taken "$(downs "$at" | jq -c --argjson taps "$taps" '. + [{t: 10, type: "key", name: "Enter"}] + $taps + [{t: 13, type: "key", name: "1"}]')" 18
check shows live-burst-taken "22 Entwürfe von @$planer"
check test "$(status)" = 0
check shows live-burst-taken "Für dich · $waiting"
web >"$work/web-taken.json"
check test "$(jq .waiting "$work/web-taken.json")" = "$waiting"
# The rest discarded: ← arms "Alle verwerfen", a second ← does it.
desk live-pile-again '[]'
for n in $(seq 0 $((waiting - 1))); do
  desk "live-find-$n" "$(downs "$n")"
  if shows "live-find-$n" "22 Entwürfe von @$planer"; then at="$n"; break; fi
done
desk live-burst-discarded "$(downs "$at" | jq -c '. + [{t: 10, type: "key", name: "Left"}, {t: 10.8, type: "key", name: "Left"}]')" 16
web >"$work/web-after.json"
after="$(jq .waiting "$work/web-after.json")"
check test "$after" = $((waiting - 1))
check shows live-burst-discarded "Für dich · $after"
approved="$(session task.list '{"status":"todo","mine":true,"limit":200}' | jq --arg p "Workshop-Punkt" '[.data[] | select(.title | startswith($p))] | length')"
# Earlier runs' tasks are in the bin already, so what is left open counts this run alone.
left="$(session task.list '{"status":"draft","mine":true,"limit":200}' | jq --arg p "Workshop-Punkt" '[.data[] | select(.title | startswith($p))] | length')"
check test "$approved" = 3
check test "$left" = 0
echo "burst: 3 taken ($approved on the plan), the other 22 discarded ($left drafts left); pile $waiting -> $after"
jq -n --slurpfile web "$work/web.json" --argjson prime "$prime" --argjson desktop "$desktop" \
  --arg header "$header" --rawfile pile "$work/pile" --argjson after "$after" \
  --argjson approved "$approved" --argjson left "$left" \
  '{web: $web[0].waiting, prime: $prime, desktop: $desktop, header: $header,
    rows: $web[0].rows, cards: $web[0].cards | map({key, kind, rows, title}),
    desktop_pile: ($pile | split("\n") | map(select(length > 0))),
    after_burst: $after, approved: $approved, drafts_left: $left}' >"$out/live-stapel.json"
echo "ok"
