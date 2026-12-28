#!/usr/bin/env bash
# Lint only additions. Already applied SQLx migrations are immutable.
set -euo pipefail
base=${1:?pass the base commit}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git diff --name-only -z --no-renames --diff-filter=A "$base" HEAD -- 'migrations/*.sql' > "$work/files"
mapfile -d '' -t files < "$work/files"
if ((${#files[@]} == 0)); then
  echo "No new migrations."
  exit 0
fi

version=2.77.0
sha256=375bf3d208936ea3832a940fbf487f9651d66504b110a8b68cb9619af37d8d77
curl --fail --silent --show-error --location --retry 3 \
  "https://github.com/sbdchd/squawk/releases/download/v$version/squawk-linux-x64" -o "$work/squawk"
echo "$sha256  $work/squawk" | sha256sum --check
chmod +x "$work/squawk"

# Small tables can pause writes briefly for an index build inside SQLx's transaction.
# Domain IDs are UUIDs. Small integer fields do not need billion-row capacity.
"$work/squawk" --pg-version 17 --assume-in-transaction \
  --exclude require-concurrent-index-creation,prefer-bigint-over-int "${files[@]}"
