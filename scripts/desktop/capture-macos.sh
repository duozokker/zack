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
copies() { pgrep -f 'Zack.app/Contents/MacOS/zack-app'; } # also those that run from somewhere else
copy() { copies | head -1; }
events() { osascript -e "tell application \"System Events\" to tell (first process whose unix id is $(pid)) to $1" 2>> "$work/osa.err"; }
menu() { events "click menu item \"$2\" of menu \"$1\" of menu bar 1" > /dev/null; sleep "${3:-0.6}"; }
shot() { win; screencapture -x -l"$W" "$out/$1.png"; }
desktop() { screencapture -x "$out/$1.png"; }

"$work/desk" mode >> "$report" & display=$!
trap 'kill $display ${server:-} ${watch:-} 2>/dev/null' EXIT
sleep 4
note "$(sw_vers -productVersion) $(uname -m), $(desk screen | tr '\n' ' ')"
desk move 5 500

# Something to see through glass.
for picture in "/System/Library/Desktop Pictures"/*.heic "/System/Library/CoreServices/DefaultDesktop.heic"; do
  [ ! -f "$picture" ] || { osascript -e "tell application \"System Events\" to set picture of every desktop to \"$picture\"" > /dev/null 2>&1; break; }
done
sleep 1

said=$(desk icon "$app" "$out/icon.png" 2>&1); drew=$?
# 142: no answer in time. If the icon service of macOS itself crashes, that is about this machine and not about Zack.
if [ $drew = 142 ] && [ -n "$(find ~/Library/Logs/DiagnosticReports -name 'iconservicesagent-*.ips' -mmin -10 2>/dev/null)" ]; then
  note "skip  the icon: the icon service of macOS crashes on this machine"
else
  check "macOS shows the icon without a plate of its own" test $drew = 0
fi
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

# A link with the server's address, and a sign-in up to the browser, without a terminal ---------------
# The server is a small one on this Mac. It never approves anybody.
port=47813 origin=http://127.0.0.1:47813
link="zack://connect?url=http%3A%2F%2F127.0.0.1%3A$port"
: > "$work/server.log"
python3 "$here/signin-server.py" "$port" "$work/server.log" /connect/AB-CD 2> "$work/server.err" & server=$!
terminals() { { pgrep -xi 'terminal|iterm2?|ghostty|warp|kitty|alacritty|wezterm-gui'; desk terminals; } | sort; }
below() { # below <pid>: the names of all programs that it started, and that those started
  # ps puts the name of a program that is just ending in brackets.
  ps -axo pid=,ppid=,pgid=,comm= | awk -v top="$1" '
    { p = $1; up[p] = $2; group[p] = $3; $1 = $2 = $3 = ""; sub(/^ +/, ""); sub(/.*\//, "")
      if (/^\(.*\)$/) $0 = substr($0, 2, length($0) - 2); name[p] = $0 }
    END { for (p in name) if (p != top) {
      for (q = p; q in up && q != top && q + 0 > 1; ) q = up[q]
      if (q == top || group[p] == top) print name[p]
    } }'
}
# Looks again and again until the end of this script, because a window that comes up and closes again
# counts too.
watching() {
  local p
  while sleep 0.05; do
    for p in $(copies); do echo looked >> "$work/looked"; below "$p" >> "$work/started"; done
    terminals >> "$work/terminals"
  done
}
sees_shell() { below "$1" | grep -qx zsh; }
calm() { # calm <what>: no terminal is new since the watch began, and no shell came from Zack
  check "$1: no terminal opens" test -z "$(sort -u "$work/terminals" | comm -13 "$work/terminals.before" -)"
  check "$1: Zack starts no shell" test -z "$(grep -xE -- '-?(sh|bash|zsh|dash|fish|csh|tcsh|ksh|login)' "$work/started")"
}
terminals > "$work/terminals.before"
: > "$work/terminals"; : > "$work/started"; : > "$work/looked"
watching & watch=$!

home dark steel 160 110 1200 760; start
check "Zack asks for the address of the server" soon 20 says "Address of your Zack server"
sleep 2; desktop started; calm "a start from Applications"
open "$link"
check "a zack://connect link fills in the address, and the screen names the host" soon 20 says "Sign in only if $origin is"
shot link-connect; quit
home dark steel 160 110 1200 760
open -n -a "$app" --env HOME="$home" --env ZACK_CREDENTIAL_STORE=file --stdout "$work/app.out" --stderr "$work/app.err" "$link"
check "the same link starts Zack" soon 40 says "Sign in only if $origin is"
sleep 2; shot link-connect-start
check "and nobody signs in before the button is pressed" says "Sign in only if $origin is"
check "and no browser opened" test ! -s "$work/server.log"
check "Sign in can be pressed" desk press "$(pid)" "Sign in"
check "Zack shows the code" soon 40 says "AB-CD"
check "and the browser opens the page" soon 80 grep -qx /connect/AB-CD "$work/server.log"
sleep 3; desktop sign-in; calm "a sign-in up to the browser"
# Without these two a watch that sees nothing would pass. What Zack itself starts here is over within
# a moment, so whether the watch met it is luck and only noted.
check "the watch looked at Zack all the time" test "$(wc -l < "$work/looked")" -gt 40
zsh -c 'sleep 5; :' & shell=$!
check "and it sees a shell" soon 6 sees_shell $$
kill $shell 2> /dev/null; wait $shell 2> /dev/null
note "Zack started, as far as the watch met it: $(sort "$work/started" | uniq -c | tr -s ' \n' ' ')"
kill $server 2> /dev/null; wait $server 2> /dev/null
quit
osascript -e 'quit app "Safari"' > /dev/null 2>&1
[ ! -s "$work/server.err" ] || tail -5 "$work/server.err" | tee -a "$report"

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

# The first start of a download ----------------------------------------------------------------------
# What a person meets who takes the disk image with a browser, in the words of macOS. Only on a machine
# that is thrown away afterwards: it puts another copy in the place of the app, and may allow it.
# How far macOS lets a script go is written down and no failure.
words() { # words <process> <title> [<pattern>]: the texts and buttons that it shows
  local p; p=$(pgrep -x "$1" | head -1)
  note "$2:"
  [ -z "$p" ] || desk tree "$p" | grep -E 'AX(StaticText|Heading|Button|TextField)' | grep -E "${3:-.}" | sed 's/^ */      /' | tee -a "$report"
}
shows() { desk tree "$(pgrep -x "$1" | head -1)" | grep -qE "$2"; }
who() { note "windows belong to: $(osascript -e 'tell application "System Events" to get name of every process whose (count of windows) > 0' 2>&1)"; }
copy_runs() { [ -n "$(copy)" ]; }
if [ -n "${CI:-}" ]; then
  ditto "$app" "$work/Zack.app" # whoever uses this machine next gets it back
  gate=CoreServicesUIAgent settings="System Settings" got=$HOME/Downloads/Zack.dmg
  note "Gatekeeper: $(spctl --status 2>&1 | head -1)"
  if ! spctl --status 2>&1 | grep -q "assessments enabled"; then
    sudo -n spctl --global-enable 2>&1 | tee -a "$report"
    note "Gatekeeper, switched on: $(spctl --status 2>&1 | head -1)"
  fi

  # A copy that nobody dragged anywhere moves itself. The disk image of another download stays.
  image="/Volumes/Zack 1"; cp "$dmg" "$work/second.dmg"
  moves() { # moves <app> <name>
    home dark steel 160 110 1200 760
    open -n -a "$1" --env HOME="$home"
    check "$2: Zack offers to move to Applications" soon 40 eval 'desk tree "$(copy)" | grep -q "AXButton.*Move to Applications"'
    check "$2: and no sign-in" test -z "$(desk tree "$(copy)" | grep -E 'AXButton.*(Sign in|Try again)')"
    open -a "$1" "$link"; sleep 2; desktop "move-$2"
    check "$2: the button can be pressed" desk press "$(copy)" "Move to Applications"
    check "$2: Zack opens from Applications" soon 80 eval '[ -n "$(pid)" ]'
    check "$2: and goes on with the address" soon 40 says "Sign in only if $origin is"
    check "$2: its disk image is ejected" soon 80 eval '[ ! -d "$image" ]'
    check "$2: and no other one" test -d /Volumes/Zack/Zack.app
    check "$2: only the new copy runs" test "$(copies | wc -l | tr -d ' ')" = 1
    check "$2: it is whole" codesign --verify --deep --strict "$app"
    check "$2: nothing is left beside it" soon 40 eval '[ -z "$(find "$(dirname "$app")" -maxdepth 1 -iname ".zack*")" ]'
    sleep 2; desktop "moved-$2"; quit; calm "$2"
    note "$2: the Trash holds $(ls "$HOME/.Trash" 2>&1 | tr '\n' ' ')"
    hdiutil detach "$image" -force > /dev/null 2>&1
  }
  version() { defaults read "$app/Contents/Info" CFBundleShortVersionString; }
  now=$(version)
  /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString 0.0.1" "$app/Contents/Info.plist"
  codesign --force --deep --sign - "$app" 2> /dev/null
  hdiutil attach "$dmg" -mountpoint /Volumes/Zack > /dev/null
  hdiutil attach "$work/second.dmg" -mountpoint "$image" > /dev/null
  moves "$image/Zack.app" image
  check "image: the older Zack gave way" test "$(version)" = "$now"
  hdiutil attach "$work/second.dmg" -mountpoint "$image" > /dev/null
  aside=$(security translocate-create "$image/Zack.app" 2>&1 | grep -o '/.*Zack.app' | tail -1)
  note "macOS sets a download aside at: ${aside:-nowhere}"; mount | grep AppTranslocation | tee -a "$report"
  [ ! -d "$aside" ] || moves "$aside" aside
  hdiutil detach "$image" -force > /dev/null 2>&1; hdiutil detach /Volumes/Zack -force > /dev/null 2>&1

  mkdir -p "$HOME/Downloads"; cp "$dmg" "$got"
  mark="0083;$(printf %x "$(date +%s)");Safari;$(uuidgen)"
  xattr -w com.apple.quarantine "$mark" "$got"
  rm -rf "$app"
  # It waits for as long as macOS asks something.
  open "$got" & opening=$!
  if ! soon 60 test -d /Volumes/Zack/Zack.app; then
    desktop download-image-stopped; words "$gate" "macOS does not open the disk image by itself"; who
    # Answered, or the question about the disk image is taken for the one about the app.
    desk press "$(pgrep -x "$gate" | head -1)" Done | tee -a "$report"
    kill $opening 2> /dev/null; soon 20 eval '! shows "$gate" "Zack.dmg"'
    hdiutil attach "$got" -mountpoint /Volumes/Zack > /dev/null
  fi
  sleep 2; desktop download-image
  osascript -e 'with timeout of 60 seconds' \
    -e "tell application \"Finder\" to duplicate (POSIX file \"/Volumes/Zack/Zack.app\" as alias) to (POSIX file \"$(dirname "$app")\" as alias)" \
    -e 'end timeout' > /dev/null 2>> "$work/osa.err"
  check "Finder copies Zack from the disk image to Applications" test -x "$app/Contents/MacOS/zack-app"
  if kept=$(xattr -p com.apple.quarantine "$app" 2> /dev/null); then
    note "the copy is marked as a download: $kept"
  else
    xattr -w com.apple.quarantine "$mark" "$app"; note "the copy had no mark of a download, so the script set it"
  fi
  note "macOS judges it: $(spctl --assess --type execute -vv "$app" 2>&1 | tr '\n' ' ')"

  open "$app" 2> "$work/open.err" & opening=$!
  # First macOS looks through the whole app ("Verifying"), then it asks.
  if soon 90 shows "$gate" 'AXButton.*(Done|OK|Open|Move to)'; then
    sleep 1; desktop download-first-start; words "$gate" "macOS says at the first start"
    desk press "$(pgrep -x "$gate" | head -1)" Done | tee -a "$report"
  else
    desktop download-first-start; note "no question of macOS found at the first start"; who
  fi
  kill $opening 2> /dev/null; [ ! -s "$work/open.err" ] || note "open says: $(tr '\n' ' ' < "$work/open.err")"
  if [ -z "$(copy)" ]; then
    open "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Security"
    soon 40 shows "$settings" 'Privacy & Security'
    osascript -e "tell application \"System Events\" to tell process \"$settings\" to set size of window 1 to {820, 1000}" > /dev/null 2>> "$work/osa.err"
    soon 30 shows "$settings" 'Open Anyway'; sleep 1
    desktop download-privacy; words "$settings" "Privacy & Security says" 'Zack|Anyway|Allow|App Store|Security'
    if desk press "$(pgrep -x "$settings" | head -1)" "Open Anyway" | tee -a "$report" | grep -q pressed; then
      sleep 3; desktop download-open-anyway; words "$gate" "macOS asks after Open Anyway"
      desk press "$(pgrep -x "$gate" | head -1)" "Open Anyway" | tee -a "$report"
      if ! soon 30 copy_runs; then
        desktop download-stopped; words SecurityAgent "It stops here. macOS asks for"; words "$gate" "and"; who
      fi
    fi
  fi
  if copy_runs; then
    sleep 3; desktop download-open
    note "the download runs from $(ps -o comm= -p "$(copy)")"
    if ! soon 20 eval "desk tree $(copy) | grep -q 'Welcome to Zack'" && [ -n "$(copy)" ] && [ -z "$(desk window "$(copy)")" ]; then
      # The machine of GitHub has a user, and nobody knows its password.
      note "macOS holds it back and asks for the password of the Mac, see download-open.png"
    else check "the first screen of the download is the sign-in" eval "desk tree $(copy) | grep -q 'Welcome to Zack'"; fi
    kill "$(copy)"
  fi
  calm "the first start of a download"
  # Nothing of macOS may stay in front of what is looked at next.
  ! shows "$gate" 'AXButton.*Done' || desk press "$(pgrep -x "$gate" | head -1)" Done > /dev/null
  osascript -e "quit app \"$settings\"" -e 'tell application "Finder" to close every window' > /dev/null 2>&1
  hdiutil detach /Volumes/Zack -force > /dev/null 2>&1
  rm -rf "$app"; ditto "$work/Zack.app" "$app"
fi

[ ! -s "$work/osa.err" ] || { note "osascript said:"; sort -u "$work/osa.err" | head -20 | tee -a "$report"; }
[ ! -s "$work/app.err" ] || { note "the app said:"; tail -20 "$work/app.err" | tee -a "$report"; }
rm -rf "$work"
exit $bad
