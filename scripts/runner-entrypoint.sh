#!/bin/sh
set -eu

# Railway mounts new volumes as root. Keep the runner and harnesses unprivileged.
if [ "$(id -u)" -eq 0 ]; then
  chown node:node /worker
  exec gosu node node /opt/zack/zack.mjs "$@"
fi
exec node /opt/zack/zack.mjs "$@"
