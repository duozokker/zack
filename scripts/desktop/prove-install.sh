#!/usr/bin/env bash
# What /install.sh does on Linux after its checks, with the real command and the real app, in a home
# folder of its own. prove-install.sh <Zack-linux-x64.tar.gz> <the same of a newer version>
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for n in 1 2; do
  mkdir "$work/$n"
  tar -xzf "${!n}" -C "$work/$n"
done
export HOME=$work/home
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME ZACK_HOME
mkdir "$HOME"
bin=$HOME/.local/bin
place() {
  "$work/$1/Zack/bin/zack" setup install "$work/$1/Zack" --bin "$bin" --apps "$HOME/Applications" \
    --shell "$HOME/.profile" --origin https://zack.example.com
  cmp "$bin/zack" "$work/$1/Zack/bin/zack"
  # The menu entry starts what the link leads to.
  cmp "$bin/zack-app" "$work/$1/Zack/bin/zack-app"
}
place 1
place 2
place 1
# Later the app replaces itself, and the command hears nothing of it.
"$work/2/Zack/bin/zack-app" --install-linux
cmp "$bin/zack-app" "$work/2/Zack/bin/zack-app"
"$bin/zack" setup uninstall --data "$HOME/.local/share/zack-app"
# The caches are the desktop's.
left=$(find "$HOME" ! -type d ! -name '*.cache')
if [ -n "$left" ]; then
  printf 'left behind:\n%s\n' "$left" >&2
  exit 1
fi
