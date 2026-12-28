#!/usr/bin/env bash
# Checks that every icon file comes from the drawing, but only if one of them changed since <base>.
# So neither the drawing nor a download from PyPI can hold up work that has nothing to do with icons.
#
#   scripts/desktop/check-icons.sh <base>
set -euo pipefail
cd "$(dirname "$0")/../.."
base=${1:?a commit to compare with}

# Everything icons.py reads or writes. A base git does not know counts as changed.
if git diff --quiet "$base" HEAD -- docs/brand crates/zack-app/assets/icon \
  'crates/zack-server/src/web/*.png' 'crates/zack-server/src/web/*.ico' \
  'scripts/desktop/icon*.py' scripts/desktop/check-icons.sh; then
  echo "no icon changed since $base"
  exit 0
fi
venv=$(mktemp -d)
trap 'rm -rf "$venv"' EXIT
python3 -m venv "$venv"
"$venv/bin/pip" install --quiet pillow==12.0.0 numpy==2.3.5 scipy==1.16.3
"$venv/bin/python" scripts/desktop/icons.py --check
