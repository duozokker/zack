#!/usr/bin/env bash
# Use libpq settings for credentials. Keep the vault roots in a separate backup.
set -euo pipefail
umask 077
: "${PGDATABASE:?Set PGDATABASE to the source database}"
file=${1:?Usage: backup-v2.sh NEW-DUMP}
# Never overwrite the previous recovery point.
set -C
pg_dump --format=custom > "$file"
pg_restore --list "$file" >/dev/null
sha256sum < "$file" | cut -d' ' -f1 > "$file.sha256"
