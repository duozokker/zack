#!/usr/bin/env bash
# Every release gate in one run.
#
#   scripts/verify-all.sh             fmt, clippy, tests on Postgres, frozen MCP bytes
#   scripts/verify-all.sh fixtures    frozen MCP bytes only (used by CI)
#
# Tests write to DATABASE_URL, so only a local database is accepted. Without
# DATABASE_URL a throwaway pgvector container is started and removed again.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.100.1}"

if [ -t 1 ]; then green=$'\e[32m' red=$'\e[31m' off=$'\e[0m'; else green='' red='' off=''; fi
results=() failed=0 container=''
trap '[ -z "$container" ] || docker rm -f "$container" >/dev/null' EXIT

die() { echo "${red}$*${off}" >&2; exit 2; }

# Keeps going after a failure, so one run reports every broken gate.
gate() {
  local name=$1 start=$SECONDS
  shift
  echo "==> $name"
  if "$@"; then
    results+=("${green}pass${off}  $name ($((SECONDS - start))s)")
  else
    results+=("${red}FAIL${off}  $name ($((SECONDS - start))s)")
    failed=1
  fi
}

fixtures() {
  python3 - <<'PY'
import re, sys
from pathlib import Path

source = Path("crates/zack-proto/src/fixtures.rs").read_text("utf-8")
contract = Path("docs/API_CONTRACT.md").read_text("utf-8")
frozen = {
    "MCP_GROUPED_TOOLS_LIST_JSON": 2918,
    "MCP_CODE_TOOLS_LIST_JSON": 830,
    "BASE_SKILL_MD": 847,
}
ok = True
for name, want in frozen.items():
    found = re.search(rf'pub const {name}: &str = r##"(.*?)"##;', source, re.S)
    text = found.group(1) if found else ""
    got = len(text.encode())
    good = got == want and text in contract
    ok &= good
    print(f"{name}: {got} bytes, frozen at {want}, "
          f"{'matches' if text and text in contract else 'NOT IN'} API_CONTRACT.md")
sys.exit(not ok)
PY
}

database() {
  if [ -z "${DATABASE_URL:-}" ]; then
    command -v docker >/dev/null || die "Set DATABASE_URL to a local pgvector database, or install Docker."
    container=$(docker run -d --rm -e POSTGRES_USER=zack -e POSTGRES_PASSWORD=zack \
      -e POSTGRES_DB=zack_v2 -p 127.0.0.1::5432 pgvector/pgvector:pg17)
    DATABASE_URL="postgres://zack:zack@$(docker port "$container" 5432/tcp | head -n1)/zack_v2"
    local tries=0
    until docker exec "$container" pg_isready -q -h 127.0.0.1 -U zack -d zack_v2; do
      [ $((tries += 1)) -lt 60 ] || die "The throwaway Postgres did not start."
      sleep 1
    done
  fi
  # The URL can hold a password, so it is never printed.
  python3 - "$DATABASE_URL" <<'PY' || die "DATABASE_URL must point at a local database. The tests write to it."
import sys
from urllib.parse import parse_qs, urlsplit
url = urlsplit(sys.argv[1])
local = url.hostname in ("127.0.0.1", "localhost", "::1")
sys.exit(not local or "host" in parse_qs(url.query) or "hostaddr" in parse_qs(url.query))
PY
  export DATABASE_URL
}

case "${1:-all}" in
  fixtures) fixtures; exit ;;
  all) ;;
  *) die "Usage: scripts/verify-all.sh [fixtures]" ;;
esac

database
gate "frozen MCP bytes" fixtures
gate "cargo fmt" cargo fmt --all --check
gate "cargo clippy" cargo clippy --locked --workspace --all-targets -- -D warnings
gate "cargo test" cargo test --locked --workspace --no-fail-fast

echo
printf '%s\n' "${results[@]}"
if [ "$failed" = 0 ]; then
  echo "${green}All gates passed.${off}"
else
  echo "${red}Some gates failed. See the output above.${off}"
fi
exit "$failed"
