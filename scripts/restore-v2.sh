#!/usr/bin/env bash
# The target must be an empty, offline database with the same roles installed.
set -euo pipefail
: "${PGDATABASE:?Set PGDATABASE to a fresh, empty database}"
file=${1:?Usage: restore-v2.sh DUMP}
# Earlier backups also stored the original path after the digest.
read -r expected _ < "$file.sha256"
actual=$(sha256sum < "$file")
[[ $expected =~ ^[[:xdigit:]]{64}$ && ${actual%% *} == "$expected" ]] || { echo "Checksum mismatch" >&2; exit 1; }
# Feed the complete archive and the epoch change to one transaction. If dump
# conversion fails, psql sees EOF without COMMIT and rolls everything back.
{
    cat <<'SQL'
BEGIN;
DO $$
BEGIN
    IF EXISTS (
        SELECT FROM pg_catalog.pg_class c
        JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
        WHERE c.relkind IN ('r', 'p', 'f', 'm', 'v', 'S')
          AND n.nspname !~ '^pg_' AND n.nspname <> 'information_schema'
    ) THEN
        RAISE EXCEPTION 'Restore requires an empty database. User tables, views or sequences already exist.';
    END IF;
END $$;
SQL
    pg_restore --no-owner --file=- "$file" || exit 1
    cat "$(dirname "$0")/restore-epoch.sql" || exit 1
    echo COMMIT\;
} | psql -X -v ON_ERROR_STOP=1 --dbname="$PGDATABASE"
