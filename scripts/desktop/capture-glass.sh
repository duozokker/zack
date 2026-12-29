#!/usr/bin/env bash
# Zack's glass on a real Mac: solid without transparency, see-through with it, moved by the slider.
#   scripts/desktop/capture-glass.sh <Zack.app> <out>
# Pictures and report.txt land in <out>. Exits with 1 if a check fails.
set -uo pipefail
[ -n "${CI:-}" ] || { echo "This changes a system setting. Only in CI."; exit 1; }

app=$(cd "$1" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$2"
out=$(cd "$2" && pwd)
work=$(mktemp -d)
report=$out/report.txt
: > "$report"
for t in desk backdrop; do swiftc -O "$here/$t.swift" -o "$work/$t" & done; wait
desk() { "$work/desk" "$@"; }
note() { printf '%s\n' "$*" | tee -a "$report"; }
bad=0
check() { local what=$1; shift; if "$@" > /dev/null 2>&1; then note "ok    $what"; else note "FAIL  $what"; bad=1; fi; }

desk mode >> "$report" & display=$!
trap 'kill $display 2>/dev/null; rm -rf "$work"' EXIT
sleep 4
# A window left over from another test would stand between the glass and the wall.
pkill -f 'Zack.app/Contents/MacOS/zack-app'
desk move 5 700
mkfifo "$work/wall"
"$work/backdrop" < "$work/wall" & exec 3> "$work/wall"
sips -s format png /System/Library/CoreServices/DefaultDesktop.heic --out "$work/lake.png" > /dev/null
wall() { echo "$1" >&3; sleep 1.2; }

pid() { pgrep -f "$app/Contents/MacOS/zack-app" | head -1; }
start() { # start <theme> <glass>
  home=$(mktemp -d "$work/home.XXXX")
  data="$home/Library/Application Support/zack-app"
  mkdir -p "$data"
  echo "$1 steel $2" > "$data/theme"
  printf '{"position":[160,110],"size":[1440,820],"scale":1.0,"maximized":false}' > "$data/window.json"
  open -n -a "$app" --env HOME="$home" --args --mock
  for _ in $(seq 40); do [ -z "$(pid)" ] || [ -z "$(desk window "$(pid)")" ] || break; sleep 0.25; done
  sleep 1.2
}
quit() { kill "$(pid)" 2> /dev/null; sleep 0.4; }
shot() { screencapture -x "$out/$1.png"; }
at() { desk pixel "$out/$1.png" "${2:-260}" "${3:-590}"; } # an empty place in the sidebar
far() { # far <a> <b> <least>: two colours differ
  local a b d=0 i n; read -ra a <<< "$1"; read -ra b <<< "$2"
  for i in 0 1 2; do n=$((a[i] - b[i])); n=${n#-}; [ "$n" -le "$d" ] || d=$n; done; [ "$d" -ge "$3" ]
}

# The Macs of GitHub run without transparency, a person's Mac does not.
if [ "$(desk reduced)" = true ]; then
  start glass 100
  for c in ffffff 000000; do wall "#$c"; shot "reduced-$c"; done
  quit
  check "without transparency the window is solid" test "$(at reduced-ffffff)" = "$(at reduced-000000)"
  defaults write com.apple.universalaccess reduceTransparency -bool false; sleep 2
fi
check "this Mac shows transparency" test "$(desk reduced)" = false

for t in glass light; do
  start "$t" 100
  for c in ffffff 000000; do wall "#$c"; shot "$t-$c"; done
  wall "$work/lake.png"; shot "$t-lake"
  quit
  note "$t at 100, sidebar over white $(at "$t-ffffff"), over black $(at "$t-000000")"
  check "the desktop shines through $t" far "$(at "$t-ffffff")" "$(at "$t-000000")" 12
done

# Only a look made of glass has the slider.
start glass 0
key() { osascript -e "tell application \"System Events\" to $1" > /dev/null 2>&1; }
key 'keystroke "V"'; sleep 0.8; shot slider-0
for _ in 1 2 3 4 5 6; do key 'key code 126'; done; sleep 0.8; shot slider-60
check "the slider turns a solid window into glass" far "$(at slider-0 164)" "$(at slider-60 164)" 4
check "and it is saved" grep -qx "glass steel 60" "$data/theme"
quit
exit $bad
