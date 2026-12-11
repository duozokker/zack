#!/usr/bin/env bash
# The Schlüssel page, day planning and dates in words against a running dev server and its own
# database, driven through the desktop app's own code paths, every value made up:
#
#   1. On the page: a new collection with two keys from a pasted .env block (key.create, then
#      key.import). The server has both names; no value is in any screenshot, tree or log.
#   2. An agent asks for the collection (key.request); the person approves it on the Inbox key
#      card; the grant shows on the key's sheet and "Beenden" ends it (key.end).
#   3. "Anzeigen" fetches the value once (key.reveal); it is hidden again after 30 seconds.
#      That capture stays in a temporary directory and is checked, not kept.
#   4. A task planned for tomorrow with D (todo.plan), then for "übermorgen" typed in words
#      (time.parse on the server).
#   5. Dictation: whether this computer offers the microphone, and what the server says to a
#      recording (source.transcribe).
#
#   ZACK_URL=http://localhost:4391 ZACK_DEV_OTP=424242 ZACK_LIVE_EMAIL=toni@example.test \
#     apps/desktop/scripts/live-schluessel.sh "$CARGO_TARGET_DIR/debug/zack-desktop"
#
# Needs curl, jq and bun; on Linux headless, a Vulkan adapter as for scripts/smoke.py. The
# summary is written to $ZACK_LIVE_OUT/live-schluessel.json.
set -Eeuo pipefail
trap 'echo "live-schluessel.sh: failed at line $LINENO" >&2' ERR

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
curl -fsS -H 'content-type: application/json' --data "$(jq -nc --arg e "$email" '{email:$e,type:"sign-in"}')" \
  "$url/api/auth/email-otp/send-verification-otp" >/dev/null || true
post -c "$work/cookie" --data "$(jq -nc --arg e "$email" --arg o "$otp" '{email:$e,otp:$o}')" \
  "$url/api/auth/sign-in/email-otp" >/dev/null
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
session token.create '{"name":"desktop-live-schluessel"}' | jq -er '.data.token' >"$work/person"
session area.set '{"area":"keys","enabled":true}' >/dev/null
(cd "$root" && bun --env-file=.env apps/desktop/scripts/live-stapel.ts clear "$me")

stamp="$(date +%s)"
bundle="lantern-$stamp"
# Made-up values; the run checks that none of them reaches a screenshot, a tree or a log.
first="lt-erfunden-$stamp" second="wh-erfunden-$stamp"
zack() { env HOME="$work/home" ZACK_URL="$url" ZACK_TOKEN="$(cat "$work/person")" XDG_CONFIG_HOME="$work/cli" \
  bun "$root/packages/cli/src/main.ts" "$@" </dev/null; }
mkdir -p "$work/home"
scout="scout-$stamp"
zack agent create "$scout" --json >/dev/null
zack token create "$scout-token" --actor "$scout" --json | jq -er '.data.token' >"$work/$scout"
as() { op "$2" "$3" -H "authorization: Bearer $(cat "$work/$1")"; }

mkdir -p "$work/desk/zack"
jq -nc --arg u "$url" --arg t "$(cat "$work/person")" --arg i "$me" '{file:{url:$u,token:$t,id:$i}}' \
  >"$work/desk/zack/desktop-session.json"
# The desktop app, signed in as the person, runs `events` from `scene` and is captured as `name`
# in `dir` (default $out).
desk() {
  local name="$1" scene="$2" events="$3" at="$4" dir="${5:-$out}"
  echo "{\"events\":$events}" >"$work/script.json"
  env -u ZACK_MOCK -u ZACK_TOKEN HOME="$work/home" XDG_CONFIG_HOME="$work/desk" ZACK_URL="$url" "$binary" \
    --realtime --scale 1 --size 1440x1000 --settle --scene "$scene" --script "$work/script.json" --at "$at" \
    --snap "$dir/$name.png" --tree "$dir/$name.json" >"$dir/$name.log" 2>&1
}
has_key() { jq -e --arg k "$2" '[.elements[] | .key] | index($k) != null' "$1" >/dev/null; }
shows() { jq -e --arg t "$2" '[.elements[] | .text] | index($t) != null' "$1" >/dev/null; }
check() { "$@" || { echo "FAIL: $*" >&2; exit 1; }; }
overview() { session key.overview '{}' | jq -c --arg b "$bundle" '.data.bundles[] | select(.name == $b)'; }

# Earlier runs' test collections go to the archive, so this run's collection is on screen.
for old in $(session key.overview '{}' | jq -r '.data.bundles[] | select(.mine and (.name | test("^lantern-[0-9]+$"))) | .name'); do
  session key.archive "$(jq -nc --arg b "$old" '{bundle:$b}')" >/dev/null
done

# 1. A new collection with two keys from a pasted .env block.
mine="$(session key.overview '{}' | jq '[.data.bundles[] | select(.mine and (.personal | not))] | length')"
empty="$(session key.overview '{}' | jq '[.data.bundles[] | select((.keys | length) > 0)] | length')"
add="keys-add"; [[ "$empty" == 0 ]] && add="keys-add-first"
fresh="key-add-target-$((mine + 1))"
block="$(printf '# Testumgebung\nLANTERN_TEST_TOKEN=%s\nLANTERN_WEBHOOK_SECRET=%s\n' "$first" "$second")"
desk live-schluessel-import schluessel "$(jq -nc --arg add "$add" --arg fresh "$fresh" --arg b "$bundle" --arg block "$block" '[
  {t: 8, type: "tap", key: $add},
  {t: 9, type: "tap", key: $fresh},
  {t: 9.5, type: "tap", key: "key-add-fresh"},
  {t: 9.7, type: "type", text: $b, every: 0.01},
  {t: 10.4, type: "tap", key: "key-add-fresh-purpose"},
  {t: 10.6, type: "type", text: "Testumgebung von Lantern Chat", every: 0.01},
  {t: 11.6, type: "tap", key: "key-add-name"},
  {t: 11.9, type: "paste", text: $block},
  {t: 12.6, type: "tap", key: "key-add-save"}]')" 17
created="$(overview)"
check test "$(jq -c '[.keys[].name] | sort' <<<"$created")" = '["LANTERN_TEST_TOKEN","LANTERN_WEBHOOK_SECRET"]'
check test "$(jq -c '[.keys[].version] | sort' <<<"$created")" = '[1,1]'
echo "PASS 1 collection $bundle with both keys, version 1 each"

# 2. The agent asks for the collection; the person approves it on the key card.
as "$scout" key.request "$(jq -nc --arg b "$bundle" '{name:$b,reason:"Testnachrichten an das Testkonto schicken",minutes:30}')" >/dev/null
desk live-schluessel-karte inbox '[]' 10
# The arrow arms on the first press ("Nochmal →") and decides on the second.
desk live-schluessel-freigabe inbox '[{"t":8,"type":"key","name":"Right"},{"t":8.8,"type":"key","name":"Right"}]' 12
grant="$(overview | jq -c '.grants[0] // empty')"
check test -n "$grant"
grant_id="$(jq -r '.id' <<<"$grant")"
echo "PASS 2a approved on the card: $(jq -c '{to: .to.handle, names, until}' <<<"$grant")"
row="key-row-$bundle-LANTERN_TEST_TOKEN"
desk live-schluessel-freigaben schluessel "$(jq -nc --arg r "$row" '[{t: 8, type: "tap", key: $r}]')" 10
check has_key "$out/live-schluessel-freigaben.json" "key-grant-$grant_id"
desk live-schluessel-beendet schluessel "$(jq -nc --arg r "$row" --arg e "key-end-$grant_id" '[
  {t: 8, type: "tap", key: $r}, {t: 9, type: "tap", key: $e}]')" 12
check test -z "$(overview | jq -c '.grants[]?')"
check shows "$out/live-schluessel-beendet.json" "Gerade hat niemand eine Freigabe."
echo "PASS 2b the grant showed on the sheet and Beenden ended it on the server"

# 3. "Anzeigen" fetches the value; this capture stays in $work and is deleted with it.
mkdir -p "$work/shown"
desk shown schluessel "$(jq -nc --arg r "$row" '[{t: 8, type: "tap", key: $r}, {t: 9, type: "tap", key: "key-reveal"}]')" 11 "$work/shown"
check shows "$work/shown/shown.json" "Verbergen"
check shows "$work/shown/shown.json" "Verschwindet nach 30 Sekunden wieder."
desk live-schluessel-verborgen schluessel "$(jq -nc --arg r "$row" '[{t: 8, type: "tap", key: $r}, {t: 9, type: "tap", key: "key-reveal"}]')" 41
check shows "$out/live-schluessel-verborgen.json" "Anzeigen"
reveals="$(session history.list "$(jq -nc '{limit:50}')" | jq --arg b "$bundle" '[.data[]? | select(.op == "key.reveal")] | length' 2>/dev/null || echo "?")"
echo "PASS 3 Anzeigen showed the value (kept out of every kept file), hidden again after 30 s; reveals in history: $reveals"
for value in "$first" "$second"; do
  if grep -rlF -- "$value" "$out"/live-schluessel-* "$work/shown" >/dev/null 2>&1; then
    echo "FAIL a made-up value is in $(grep -rlF -- "$value" "$out"/live-schluessel-* "$work/shown" | head -3)" >&2
    exit 1
  fi
done
echo "PASS 3b no value in any screenshot tree or log"

# 4. A task planned for tomorrow with D, then for "übermorgen" in words.
title="Planungstest $stamp"
num="$(session task.create "$(jq -nc --arg t "$title" '{title:$t}')" | jq -er '.data.num')"
planned() { session task.get "$(jq -nc --argjson n "$num" '{id:$n}')" | jq -r '.data.plannedOn // empty' | cut -c1-10; }
open_task='[{"t":8,"type":"key","name":"/"},{"t":8.6,"type":"type","text":"Planungstest '"$stamp"'","every":0.01},{"t":11,"type":"key","name":"Enter"}]'
desk live-plan-morgen today "$(jq -c '. + [{t: 12.5, type: "key", name: "d"}, {t: 13.3, type: "tap", key: "pick-1"}]' <<<"$open_task")" 15
check test "$(planned)" = "$(date -d tomorrow +%Y-%m-%d)"
echo "PASS 4a planned for tomorrow with D: $(planned)"
days="$(python3 -c '
import datetime
t = datetime.date.today(); w = t.weekday()
d = [t, t + datetime.timedelta(1), t + datetime.timedelta((11 - w) % 7 or 7), t + datetime.timedelta(7 - w)]
print(len(dict.fromkeys(d)) + 1)')"
desk live-plan-worte today "$(jq -c --arg p "pick-$days" '. + [{t: 12.5, type: "key", name: "d"}, {t: 13.3, type: "tap", key: $p},
  {t: 14, type: "type", text: "übermorgen", every: 0.02}, {t: 15, type: "key", name: "Enter"}]' <<<"$open_task")" 18
check test "$(planned)" = "$(date -d '+2 days' +%Y-%m-%d)"
check has_key "$out/live-plan-worte.json" "field-plan"
echo "PASS 4b \"übermorgen\" read by the server's time.parse: $(planned)"

# 5. Dictation on this computer, and the server's answer to a recording.
desk live-diktat today "$(jq -c '. + [{t: 12.5, type: "tap", key: "comment-input"}]' <<<"$open_task")" 14
if has_key "$out/live-diktat.json" "dictate-comment"; then mic=offered; else mic=absent; fi
python3 -c '
import struct, sys
rate, n = 16000, 16000
data = b"".join(struct.pack("<h", 0) for _ in range(n))
sys.stdout.buffer.write(b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, rate, rate * 2, 2, 16) + b"data" + struct.pack("<I", len(data)) + data)' >"$work/stille.wav"
file="$(curl -sS -m 60 -b "$work/cookie" -F "file=@$work/stille.wav;type=audio/wav;filename=Diktat.wav" "$url/api/v1/files" | jq -er '.data.id')"
transcribed="$(curl -sS -m 90 -b "$work/cookie" -H 'content-type: application/json' --data "$(jq -nc --arg f "$file" '{fileId:$f}')" \
  "$url/api/v1/op/source.transcribe" | jq -c '{ok, text: .data.text, error: .error.message}')"
echo "INFO 5 microphone on this computer: $mic; source.transcribe on a second of silence: $transcribed"

jq -n --arg bundle "$bundle" --argjson created "$created" --argjson grant "$grant" --arg plan "$(planned)" \
  --arg mic "$mic" --argjson transcribed "$transcribed" --arg reveals "$reveals" \
  '{bundle: $bundle, keys: [$created.keys[] | {name, version}], grant: {to: $grant.to.handle, names: $grant.names},
    planned: $plan, reveals: $reveals, dictation: {microphone: $mic, transcribe: $transcribed}}' >"$out/live-schluessel.json"
echo ok
