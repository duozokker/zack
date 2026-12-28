#!/bin/sh
# Installs Zack for this user, signs in and opens it. Running it again updates in place.
#   curl -fsSL @FROM@/install.sh | sh
#   curl -fsSL @FROM@/install.sh | sh -s -- --uninstall
# A server gives it out, and it lies beside the files of a release. From there it knows no server,
# and the app asks for one.
# Nothing is installed unless the checksum list carries a valid signature of the pinned key.
set -eu

BASE='@BASE@'
KEY='@KEY@'
SSH_KEY='@SSH_KEY@'
FROM='@FROM@'
ORIGIN='@ORIGIN@'
BIN="${ZACK_BIN_DIR:-$HOME/.local/bin}"
APPS="${ZACK_APPS_DIR:-/Applications}"
MARK='# added by the Zack installer'

say() { printf '%s\n' "$1"; }
fail() { printf 'zack: %s\n' "$1" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

platform() {
  case "$(uname -s)" in
    Darwin) os=apple-darwin ;;
    Linux) os=unknown-linux-gnu ;;
    *) fail "this command is for Mac and Linux. On Windows, open PowerShell and run: irm $FROM/install.ps1 | iex" ;;
  esac
  arch=$(uname -m)
  # A terminal under Rosetta calls an Apple silicon Mac x86_64.
  if [ "$os" = apple-darwin ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null || :)" = 1 ]; then arch=arm64; fi
  case "$arch" in
    arm64 | aarch64) arch=aarch64 ;;
    x86_64 | amd64) arch=x86_64 ;;
    *) fail "there is no build for $arch yet" ;;
  esac
  # A person sits at this computer, so the app makes sense.
  screen=
  if [ -z "${SSH_CONNECTION:-}${SSH_TTY:-}" ]; then
    if [ "$os" = apple-darwin ] || [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then screen=1; fi
  fi
  # For Linux on ARM there is only the command.
  if [ "$arch-$os" = aarch64-unknown-linux-gnu ]; then screen=; fi
  root="${ZACK_HOME:-${XDG_CONFIG_HOME:-$HOME/.config}/zack}"
  if [ "$os" = apple-darwin ]; then
    profile="$HOME/.zprofile" data="$HOME/Library/Application Support/zack-app"
  else
    profile="$HOME/.profile" data="${XDG_DATA_HOME:-$HOME/.local/share}/zack-app"
  fi
}

fetch() {
  curl --proto '=https' --tlsv1.2 -fsSL "$BASE/$1" -o "$tmp/$1" 2>/dev/null
}
sum() {
  if have sha256sum; then got=$(sha256sum "$1"); else got=$(shasum -a 256 "$1"); fi
  printf '%s' "${got%% *}"
}
signed() {
  printf '%s\n' "$KEY" >"$tmp/key.pem"
  for ssl in openssl /opt/homebrew/opt/openssl@3/bin/openssl /usr/local/opt/openssl@3/bin/openssl; do
    have "$ssl" || continue
    if "$ssl" pkeyutl -verify -pubin -inkey "$tmp/key.pem" -rawin \
      -in "$tmp/SHA256SUMS" -sigfile "$tmp/SHA256SUMS.sig" >/dev/null 2>&1; then return 0; fi
  done
  # A Mac comes without OpenSSL 3, but with ssh-keygen. The same key signed this file too.
  [ -n "$SSH_KEY" ] && have ssh-keygen && fetch SHA256SUMS.sshsig || return 1
  printf 'zack %s\n' "$SSH_KEY" >"$tmp/signers"
  ssh-keygen -Y verify -f "$tmp/signers" -I zack -n file -s "$tmp/SHA256SUMS.sshsig" \
    <"$tmp/SHA256SUMS" >/dev/null 2>&1
}
download() {
  for name in SHA256SUMS SHA256SUMS.sig "$1"; do
    fetch "$name" || fail "$name could not be downloaded. Check your connection, then run this again"
  done
  signed || fail 'the signature of this release could not be verified, so nothing was installed'
  want=$(awk -v f="$1" '$2 == f || $2 == "*" f { print $1; exit }' "$tmp/SHA256SUMS")
  [ -n "$want" ] && [ "$want" = "$(sum "$tmp/$1")" ] || fail 'the download is damaged, so nothing was installed. Run this again'
}

# The new command puts everything in its place and keeps a list of it. Without that list nothing
# is taken away later.
install() {
  "$1" --version >/dev/null 2>&1 ||
    fail "the download does not run in $tmp. Set TMPDIR to a folder where programs may run, then run this again"
  "$1" setup install "$2" --bin "$BIN" --apps "$APPS" --shell "$profile" ${ORIGIN:+--origin "$ORIGIN"} </dev/null || exit 1
}
install_mac() {
  download Zack-macos.zip
  ditto -x -k "$tmp/Zack-macos.zip" "$tmp/new" || fail 'the app could not be unpacked'
  install "$tmp/new/Zack.app/Contents/Resources/bin/zack" "$tmp/new/Zack.app"
}
install_linux() {
  # With the app, the command is a link into it.
  if [ -n "$screen" ] || [ -h "$BIN/zack" ]; then
    download Zack-linux-x64.tar.gz
    tar -xzf "$tmp/Zack-linux-x64.tar.gz" -C "$tmp" || fail 'the app could not be unpacked'
    install "$tmp/Zack/bin/zack" "$tmp/Zack"
  else
    download "zack-$arch-$os"
    chmod 755 "$tmp/zack-$arch-$os"
    install "$tmp/zack-$arch-$os" "$tmp/zack-$arch-$os"
  fi
}
running() { have pgrep && pgrep -x zack-app >/dev/null 2>&1; }
open_app() {
  if running; then say 'Zack is open. Quit it and open it again to use the new version'; return; fi
  # The command is a link into the app.
  if [ "$os" = apple-darwin ]; then app=$(readlink "$BIN/zack") && open -a "${app%/Contents/*}"; else
    (cd "$HOME" && nohup "$HOME/.local/bin/zack-app" >/dev/null 2>&1 &)
  fi
}

# Only the command that is on the list may take the list back. A link leads into the app.
listed() {
  if [ -h "$BIN/zack" ]; then entry="\"$BIN/zack\": \"$(readlink "$BIN/zack")\""; else entry="\"$(sum "$BIN/zack")\""; fi
  grep -qF "$entry" "$root/receipt.json"
}
# Agents that start Zack. Only the command can read their files, so a checked one from the release
# looks and is thrown away again. `places` in adapters.rs has the same files.
look() {
  config="${XDG_CONFIG_HOME:-$HOME/.config}/opencode"
  maybe= starts=
  for file in "${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json" "${CODEX_HOME:-$HOME/.codex}/config.toml" \
    "$HOME/.cursor/mcp.json" "$HOME/.gemini/antigravity/mcp_config.json" \
    "$HOME/.gemini/config/mcp_config.json" "$HOME/.gemini/settings.json" \
    "$config/opencode.jsonc" "$config/opencode.json" "$HOME/.hermes/config.yaml"; do
    [ -e "$file" ] || continue
    if [ ! -r "$file" ] || grep -q zack "$file"; then maybe="$maybe
  $file"; fi
  done
  # Without the word there is no entry.
  [ -n "$maybe" ] || return 0
  cli="zack-$arch-$os"
  if [ -n "$BASE" ] && [ -n "$KEY" ] && have curl && (download "$cli") 2>/dev/null &&
    chmod 755 "$tmp/$cli" && starts=$("$tmp/$cli" setup look </dev/null 2>/dev/null); then maybe=; else starts=; fi
}
uninstall() {
  why='there is no list of what Zack put on this computer, so nothing was removed. If these are from Zack, run zack disconnect, then delete them yourself'
  if [ -e "$root/receipt.json" ]; then
    if [ ! -x "$BIN/zack" ]; then
      why='the zack command is gone, but not everything else is. Run the install line once, then remove Zack again'
    elif listed; then
      "$BIN/zack" setup uninstall --data "$data" </dev/null || exit 1
      return
    else
      why="$BIN/zack is not the command on the list in $root/receipt.json, so nothing was removed. Move it away, install Zack again, then remove it"
    fi
  fi
  # Nobody else can tell whose these are.
  left=
  for place in "$BIN/zack" "$HOME/.local/bin/zack-app" "$HOME/.local/lib/zack-app" "$APPS/Zack.app" \
    "$HOME/Applications/Zack.app" "$root"; do
    if [ -e "$place" ] || [ -h "$place" ]; then left="$left
  $place"; fi
  done
  if grep -qsF "$MARK" "$profile"; then left="$left
  the line in $profile that ends with $MARK"; fi
  for unit in "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"/zack-*.service; do
    if [ -e "$unit" ]; then left="$left
  $unit, after: systemctl --user disable --now ${unit##*/}"; fi
  done
  for agent in "$HOME/Library/LaunchAgents"/io.github.duozokker.zack.listener.*.plist; do
    label=${agent##*/}
    if [ -e "$agent" ]; then left="$left
  $agent, after: launchctl bootout gui/$(id -u)/${label%.plist}"; fi
  done
  look
  if [ -n "$left" ]; then left="$why:$left"; elif [ -n "$starts$maybe" ]; then
    left='there is no list of what Zack put on this computer, so nothing was removed'
  fi
  [ -z "$starts" ] || left="$left
Agents still start Zack. Take the entry named zack out of these files:
$starts"
  [ -z "$maybe" ] || left="$left
These files speak of zack, and nobody checked them, because the zack command is not here and could not be downloaded. If there is an entry named zack in one, take it out:$maybe"
  [ -z "$left" ] || fail "$left"
  [ ! -e "$data" ] || say "The app's own files stay in $data. Delete that folder when you want"
  say 'Zack is removed'
}

main() {
  platform
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  trap 'exit 1' HUP INT TERM
  case "${1:-}" in
    '') ;;
    --uninstall) uninstall; exit 0 ;;
    *) fail "unknown option $1. There is only --uninstall" ;;
  esac
  [ -n "$BASE" ] && [ -n "$KEY" ] || fail "this server has no signed release yet. See $ORIGIN/setup.md"
  have curl || fail 'curl is required'
  if [ "$os" = apple-darwin ]; then install_mac; else install_linux; fi
  # Only for people who install for somebody else, and for tests.
  [ -z "${ZACK_NO_CONNECT:-}" ] || exit 0
  if [ -n "$ORIGIN" ]; then "$BIN/zack" connect --url "$ORIGIN" || failed=1
  elif [ -z "$screen" ]; then say 'Connect this computer: zack connect --url <the address of your Zack server>'; fi
  if [ -n "$screen" ]; then open_app; fi
  [ -z "${failed:-}" ] || exit 1
}

# Half a download does nothing: until the last sign, no shell runs any of this.
{ main "$@"; }
