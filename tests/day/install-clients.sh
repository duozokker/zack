#!/usr/bin/env bash
# Install pinned real agent client binaries from npm into a local prefix directory.
# Usage: tests/day/install-clients.sh [PREFIX_DIR]
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PREFIX="${1:-$HERE/.clients}"
MANIFEST="$HERE/clients.json"

mkdir -p "$PREFIX"

# Read exact package@version specs from clients.json.
mapfile -t SPECS < <(python3 - "$MANIFEST" <<'PY'
import json, sys
data = json.load(open(sys.argv[1]))
for info in data.values():
    print(f"{info['package']}@{info['version']}")
PY
)

STAMP="$PREFIX/.installed-manifest.json"
if [ -f "$STAMP" ] && cmp -s "$MANIFEST" "$STAMP" \
   && [ -x "$PREFIX/node_modules/.bin/claude" ] \
   && [ -x "$PREFIX/node_modules/.bin/codex" ] \
   && [ -x "$PREFIX/node_modules/.bin/opencode" ]; then
  echo "Clients already installed in $PREFIX"
else
  npm install --prefix "$PREFIX" --no-save --no-audit --no-fund --prefer-offline "${SPECS[@]}"
  cp "$MANIFEST" "$STAMP"
fi

echo "Installed client binaries in $PREFIX/node_modules/.bin:"
for bin in claude codex opencode; do
  path="$PREFIX/node_modules/.bin/$bin"
  test -x "$path" || { echo "Missing $path" >&2; exit 1; }
  printf "  %-10s %s\n" "$bin" "$("$path" --version 2>&1 | head -n1)"
done
