#!/usr/bin/env bash
# Opens the real Zack.app on a real Mac desktop, looks at it and uses it.
#
#   scripts/desktop/capture-macos.sh <Zack.app> <Zack.dmg> <out>
#
# Pictures, a recording and report.txt land in <out>. Exits with 1 if a check fails.
# Everything runs in a home folder of its own. It moves the mouse, so leave the Mac alone meanwhile.
set -uo pipefail

app=$(cd "$1" && pwd) dmg=$2 out=$3
here=$(cd "$(dirname "$0")" && pwd)
id=io.github.duozokker.zack
mkdir -p "$out"
out=$(cd "$out" && pwd)
work=$(mktemp -d)
report=$out/report.txt
: > "$report"
swiftc -O "$here/desk.swift" -o "$work/desk" || exit 2
desk() { "$work/desk" "$@"; }
note() { printf '%s\n' "$*" | tee -a "$report"; }
bad=0
check() { # check <what> <command…>
  local what=$1; shift
  if "$@" >/dev/null 2>&1; then note "ok    $what"; else note "FAIL  $what"; bad=1; fi
}
soon() { local n=$1; shift; for _ in $(seq "$n"); do ! "$@" > /dev/null 2>&1 || return 0; sleep 0.5; done; return 1; }
near() { local d=$(($1 - $2)); [ "${d#-}" -le "${3:-3}" ]; }

home() { # a fresh home: theme, accent, x, y, width, height
  home=$(mktemp -d "$work/home.XXXX")
  data="$home/Library/Application Support/zack-app"
  mkdir -p "$data"
  printf '%s %s\n' "$1" "$2" > "$data/theme"
  [ $# -lt 6 ] || printf '{"position":[%s,%s],"size":[%s,%s],"scale":1.0,"maximized":false}' "$3" "$4" "$5" "$6" > "$data/window.json"
}
pid() { pgrep -f "$app/Contents/MacOS/zack-app" | head -1; }
start() { # start [--env K=V]… [-- args]
  local extra=(); while [ $# -gt 0 ] && [ "$1" != -- ]; do extra+=("$1"); shift; done
  [ $# -eq 0 ] || shift
  open -n -a "$app" --env HOME="$home" --stdout "$work/app.out" --stderr "$work/app.err" ${extra[@]+"${extra[@]}"} --args "$@"
  for _ in $(seq 40); do win; [ -z "$W" ] || break; sleep 0.25; done
  sleep "${SETTLE:-1.5}"
  win
}
win() { P=$(pid); W= X=0 Y=0 WW=0 H=0; [ -z "$P" ] || read -r W X Y WW H <<< "$(desk window "$P")"; }
quit() { local p; p=$(pid); [ -z "$p" ] || { osascript -e "tell application id \"$id\" to quit" >/dev/null 2>&1; sleep 1; kill "$p" 2>/dev/null; sleep 0.3; }; }
says() { desk tree "$(pid)" | grep -q "$1"; } # what a screen reader finds in our window
gone() { [ -z "$(pid)" ]; }
events() { osascript -e "tell application \"System Events\" to tell (first process whose unix id is $(pid)) to $1" 2>> "$work/osa.err"; }
menu() { events "click menu item \"$2\" of menu \"$1\" of menu bar 1" > /dev/null; sleep "${3:-0.6}"; }
shot() { win; screencapture -x -l"$W" "$out/$1.png"; }
desktop() { screencapture -x "$out/$1.png"; }

"$work/desk" mode >> "$report" & display=$!
trap 'kill $display 2>/dev/null' EXIT
sleep 4
note "$(sw_vers -productVersion) $(uname -m), $(desk screen | tr '\n' ' ')"
desk move 5 500

# Something to see through glass.
for picture in "/System/Library/Desktop Pictures"/*.heic "/System/Library/CoreServices/DefaultDesktop.heic"; do
  [ ! -f "$picture" ] || { osascript -e "tell application \"System Events\" to set picture of every desktop to \"$picture\"" > /dev/null 2>&1; break; }
done
sleep 1

said=$(desk icon "$app" "$out/icon.png" 2>&1)
check "macOS shows the icon without a plate of its own" test $? = 0
[ -z "$said" ] || note "$said"

# Looks -----------------------------------------------------------------------------------------
for look in "dark steel" "light steel" "black steel" "glass steel"; do
  read -r theme accent <<< "$look"
  home "$theme" "$accent" 120 90 1440 860; start -- --mock
  desktop "desktop-$theme"; shot "$theme"
  menu View "Collapse or Expand Sidebar"; shot "$theme-collapsed"
  osascript -e 'tell application "Finder" to activate' > /dev/null 2>&1; sleep 0.6; shot "$theme-inactive"
  quit
  home "$theme" "$accent" 200 120 960 600; start -- --mock
  shot "$theme-small"
  [ "$theme" != glass ] || desktop desktop-glass-small
  quit
done
home dark steel 120 90 1440 860; start -- --mock
events 'set value of attribute "AXFullScreen" of window 1 to true' > /dev/null; sleep 2.5
desktop full-screen
check "full screen covers the screen" test "$(win; echo "$X")" = 0
menu View "Collapse or Expand Sidebar"; desktop full-screen-collapsed
menu View "Collapse or Expand Sidebar"
events 'set value of attribute "AXFullScreen" of window 1 to false' > /dev/null; sleep 2.5
shot after-full-screen
largest() { # every answer of the open question can be pressed without scrolling, at the largest zoom
  local answer
  for i in 1 2 3 4; do menu View "Zoom In" 0.3; done
  sleep 0.8; shot "$1"
  for answer in "Release with key" "Release without key" "Keep it with"; do
    note "$(desk inside "$(pid)" "$answer")"
    check "$1: \"$answer\" is in the window" soon 10 desk inside "$(pid)" "$answer"
  done
}
largest zoom-largest
menu View "Actual Size" 0.3
for i in 1 2; do menu View "Zoom Out" 0.3; done; shot zoom-smallest
menu View "Actual Size"

# The header band ---------------------------------------------------------------------------------
win; before="$X $Y"; w=$WW h=$H
desk drag $((X + 150)) $((Y + 12)) $((X + 210)) $((Y + 52)); sleep 0.6; win
check "the band beside the lights moves the window ($before to $X $Y)" test "$before" != "$X $Y"
menu Go "All Issues"
before="$X $Y"
desk drag $((X + WW * 7 / 10)) $((Y + 30)) $((X + WW * 7 / 10 - 50)) $((Y + 10)); sleep 0.6; win
check "the panel's header moves the window ($before to $X $Y)" test "$before" != "$X $Y"
before="$X $Y"
desk drag $((X + 100)) $((Y + 300)) $((X + 140)) $((Y + 320)); sleep 0.6; win
check "the sidebar does not" test "$before" = "$X $Y"
desk click $((X + 150)) $((Y + 12)) 2; sleep 1.2; win
check "a double click zooms the window ($w x $h to $WW x $H)" test "$w $h" != "$WW $H"
desktop zoomed
desk click $((X + 150)) $((Y + 12)) 2; sleep 1.2; win
check "and another one brings it back" near "$WW" "$w"

# The menu bar ------------------------------------------------------------------------------------
note "menus: $(events 'get name of every menu bar item of menu bar 1')"
for m in File View Go Help; do
  events "click menu bar item \"$m\" of menu bar 1" > /dev/null &
  sleep 1.2; desktop "menu-$m"
  osascript -e 'tell application "System Events" to key code 53' > /dev/null 2>&1; wait $!; sleep 0.3
done
quit
home dark steel 120 90 960 600; start -- --mock; largest zoom-largest-small; quit

# Window and Dock ---------------------------------------------------------------------------------
home dark steel 160 110 1200 760; start
first=$(pid)
desk click $((X + 23)) $((Y + 23)); sleep 1; win
check "the red button hides the window" test -z "$W"
check "Zack keeps running" test "$(pid)" = "$first"
open -a "$app"; sleep 1.5; win
check "the Dock brings the window back" test -n "$W"
open -a "$app"; sleep 1; open "zack://inbox"; sleep 1.5
check "starting it again stays one app" test "$(pgrep -f "$app/Contents/MacOS/zack-app" | wc -l | tr -d ' ')" = 1
open "zack://wiki"
check "a zack:// link reaches the app, and waits for the sign-in" soon 10 says "The link opens once you are signed in"
shot link-waits
check "it stays the same app" test "$(pid)" = "$first"
desk drag $((X + 150)) $((Y + 12)) $((X + 190)) $((Y + 42)); sleep 1; win; place="$X $Y $WW $H"
quit; check "quit ends it" gone
start
check "the window comes back where it was ($place, now $X $Y $WW $H)" test "$place" = "$X $Y $WW $H"
quit
home dark steel 160 110 1200 760; start -- --mock
open "zack://wiki"
check "with a workspace a link opens the page it names" soon 10 says "New page"
shot link-wiki; quit

# Needs you ---------------------------------------------------------------------------------------
# A Mac in a data centre runs without Notification Center. A person's Mac always has it.
center=com.apple.notificationcenterui
if ! pgrep -x NotificationCenter > /dev/null; then
  launchctl enable "gui/$UID/$center.agent"
  launchctl bootstrap "gui/$UID" "/System/Library/LaunchAgents/$center.plist" 2> /dev/null
  launchctl kickstart "gui/$UID/$center.agent"
  sleep 15
fi
nc=$(pgrep -x NotificationCenter | head -1)
badge() { osascript -e 'tell application "System Events" to tell process "Dock" to get value of attribute "AXStatusLabel" of (first UI element of list 1 whose name is "Zack")' 2>> "$work/osa.err"; }
banner() { desk tree "$nc" | grep -q "Ship the importer today"; }
front() { [ "$(osascript -e 'tell application "System Events" to get unix id of first process whose frontmost is true')" = "$(pid)" ]; }
for _ in 1 2 3 4; do desk press "$nc" Close > /dev/null || break; sleep 0.7; done

home dark steel 120 90 1280 800; start --env ZACK_DEMO_ASK=25 -- --mock
soon 20 eval "desk tree $nc | grep -q Notifications"; desktop notification-question
check "macOS asks whether Zack may notify, and takes a yes" soon 12 desk press "$nc" Allow
sleep 1; note "Dock badge: $(badge)"
check "the Dock counts what needs you" test "$(badge)" = 4
# The hard case: the window is closed and somebody works in another app.
win; desk click $((X + 23)) $((Y + 23)); sleep 1; win
osascript -e 'tell application "Finder" to activate' > /dev/null 2>&1
check "the window is closed" test -z "$W"
check "a new question shows a notification" soon 70 banner
desktop notification
check "and counts in the Dock" test "$(badge)" = 5
check "a click on it is taken" desk press "$nc" "*Ship the importer today"
sleep 2; win; desktop notification-clicked
check "and brings the window back, in front" test -n "$W"
check "Zack is the app in front" front
check "the question it was about is open" soon 10 says "AXHeading.*Ship the importer today"
sleep 4; note "app says: $(tr '\n' ' ' < "$work/app.out")"
quit

# A short film --------------------------------------------------------------------------------------
home dark steel 120 90 1440 860; start -- --mock
screencapture -x -v -V 16 "$out/zack.mov" & film=$!
sleep 1.5
for page in "All Issues" Projects "Wiki & Memory" Inbox; do menu Go "$page" 1.2; done
menu View "Collapse or Expand Sidebar" 1.2; menu View "Collapse or Expand Sidebar" 1.2
win; desk drag $((X + 150)) $((Y + 12)) $((X + 260)) $((Y + 90))
wait $film
quit

# The disk image ------------------------------------------------------------------------------------
hdiutil attach "$dmg" -nobrowse -mountpoint /Volumes/Zack > /dev/null && open /Volumes/Zack && sleep 3 && desktop dmg
check "the disk image holds the app and Applications" test -d /Volumes/Zack/Zack.app -a -L /Volumes/Zack/Applications
osascript -e 'tell application "Finder" to close every window' > /dev/null 2>&1
hdiutil detach /Volumes/Zack -force > /dev/null

[ ! -s "$work/osa.err" ] || { note "osascript said:"; sort -u "$work/osa.err" | head -20 | tee -a "$report"; }
[ ! -s "$work/app.err" ] || { note "the app said:"; tail -20 "$work/app.err" | tee -a "$report"; }
rm -rf "$work"
exit $bad
