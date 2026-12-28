#!/bin/bash
# Never merged. What macOS says when somebody opens a downloaded Zack.dmg, step by step.
dmg=$1 out=$2 app=/Applications/Zack.app
here=$(cd "$(dirname "$0")" && pwd); mkdir -p "$out"; work=$(mktemp -d)
exec > >(tee -a "$out/report.txt") 2>&1
swiftc -O "$here/desk.swift" -o "$work/desk" & swiftc -O "$here/windows.swift" -o "$work/windows" & wait %1 %2 2>/dev/null; wait $(jobs -p | tail -2) 2>/dev/null
for _ in $(seq 60); do [ -x "$work/desk" ] && [ -x "$work/windows" ] && break; sleep 1; done
lim() { local n=$1; shift; perl -e 'alarm shift; exec @ARGV' "$n" "$@"; }
desk() { lim 15 "$work/desk" "$@"; }
say() { printf '\n== %s  (%s)\n' "$*" "$(date +%T)"; }
look() { # look <picture>: who has a window, and what it says
  lim 10 screencapture -x "$out/$1.png"
  lim 10 "$work/windows" > "$work/w"; cat "$work/w"
  for p in $(awk '$3 !~ /^Finder$/ {print $1}' "$work/w" | sort -u); do
    echo "-- $(ps -o comm= -p "$p")"
    desk tree "$p" | grep -E 'AX(StaticText|Heading|Button|TextField|Sheet|CheckBox|Link)' | grep -vE 'AX(Close|Minimize|FullScreen)Button' | sed 's/ \["AX.*//' | head -70
  done
}
press() { # press <words>: in whatever window has it, dialogs first
  local p
  for p in $(pgrep -x CoreServicesUIAgent; pgrep -x DiskImageMounter; pgrep -x SecurityAgent; awk '$3 !~ /^Finder$/ {print $1}' "$work/w" | sort -u); do
    if desk press "$p" "$1" | grep pressed; then ps -o comm= -p "$p"; return 0; fi
  done
  echo "nobody has the button $1"; return 1
}
settings() {
  lim 10 open "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Security"; sleep 8
  lim 10 osascript -e 'tell application "System Events" to tell process "System Settings" to set size of window 1 to {820, 1000}' > /dev/null
  sleep 2
}
quarantine() { xattr -w com.apple.quarantine "0083;$(printf %x "$(date +%s)");Safari;$(uuidgen)" "$1"; }

sw_vers; spctl --status
say "commands for a copy set aside"; security help 2>&1 | grep -i transloc
hdiutil attach "$dmg" -nobrowse -mountpoint "$work/m" > /dev/null
lim 20 security translocate-create "$work/m/Zack.app"; mount | grep -i transloc
hdiutil detach "$work/m" -force > /dev/null

say "1. double click on the downloaded Zack.dmg"
got=$HOME/Downloads/Zack.dmg; mkdir -p "$HOME/Downloads"; cp "$dmg" "$got"; quarantine "$got"
lim 20 spctl --assess --type open --context context:primary-signature -vv "$got"
open "$got" & sleep 6; look 1-image; ls -d /Volumes/Zack*
if [ ! -d /Volumes/Zack ]; then
  sleep 10; look 1-image-later
  if press Open; then sleep 6; look 1-image-opened
  elif press Done; then
    say "1b. Privacy & Security for the disk image"; settings; look 1-privacy
    press "Open Anyway" && { sleep 4; look 1-open-anyway; press "Open Anyway" && { sleep 5; look 1-after; }; }
  fi
  ls -d /Volumes/Zack*
fi
if [ ! -d /Volumes/Zack ]; then
  echo "the image does not open that way, so the script attaches it"
  pkill DiskImageMounter; lim 60 hdiutil attach "$got" -mountpoint /Volumes/Zack | tail -1
fi

say "2. copy to Applications"
rm -rf "$app"
lim 70 osascript -e 'with timeout of 60 seconds' -e 'tell application "Finder" to duplicate (POSIX file "/Volumes/Zack/Zack.app" as alias) to (POSIX file "/Applications" as alias)' -e 'end timeout'
xattr -l "$app"; xattr -p com.apple.quarantine "$app" > /dev/null || { quarantine "$app"; echo "marked by hand"; }
lim 30 spctl --assess --type execute -vv "$app"

say "3. double click on Zack in Applications"
open "$app" & sleep 10; look 3-first-start
press Done; sleep 2
say "4. Privacy & Security"; settings; look 4-privacy
if press "Open Anyway"; then
  say "5. after Open Anyway"; sleep 5; look 5-open-anyway
  if press "Open Anyway"; then say "6. after the second Open Anyway"; sleep 6; look 6-second; fi
  sleep 8; pgrep -fl 'Zack.app/Contents/MacOS/zack-app'; look 7-end
fi
pkill -x zack-app
lim 10 osascript -e 'quit app "System Settings"'

say "8. straight from the disk image"
quarantine "$got"; open "/Volumes/Zack/Zack.app" & sleep 10; look 8-from-image; press Done
say end
exit 0
