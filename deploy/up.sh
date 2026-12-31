#!/bin/sh
# Starts Zack, or updates it:
#   up.sh                    on this computer, at http://localhost:3000
#   up.sh zack.example.com   on a server, with a certificate
# The first run writes .env with fresh secrets. After that, .env counts.
# Only for the first run: ZACK_PORT=3100 takes another port, ZACK_NAME=zack2 makes a second Zack,
# ZACK_IMAGE=zack starts an image you built yourself.
set -eu
umask 077
stop() { printf '%s\n' "$@" >&2; exit 1; }
cd "$(dirname "$0")"
unset ZACK_DOMAIN COMPOSE_PROFILES DB_PASSWORD ZACK_WEB_URL ZACK_WEB_TOKEN ZACK_WEB_BROWSER # .env counts, not what is exported here
docker compose version >/dev/null 2>&1 || stop "Zack needs Docker with Compose: https://docs.docker.com/get-docker"
domain=$(printf %s "${1:-}" | tr '[:upper:]' '[:lower:]')
case $domain in *[!a-z0-9.-]*) stop "Give only the domain, like zack.example.com" ;; esac

if [ ! -f .env ]; then
  name=${ZACK_NAME:-zack}
  # A database keeps its first password. New secrets for an old one would lock it.
  volumes=$(docker volume ls --quiet)
  ! printf '%s\n' "$volumes" | grep -qxF "${name}_db" ||
    stop "There already is a Zack named $name on this computer. Use the folder it was started in, or put the .env from its backup here." \
      "For a second one: ZACK_NAME=zack2 ZACK_PORT=3100 $0"
  new=$(mktemp .env.XXXXXX)
  cat > "$new" <<EOF
ZACK_NAME=$name
# Empty: only on this computer, at http://localhost:<port>
ZACK_DOMAIN=$domain
COMPOSE_PROFILES=${domain:+server}
ZACK_PORT=${ZACK_PORT:-3000}
${ZACK_IMAGE:+ZACK_IMAGE=$ZACK_IMAGE}
# The database and this file belong together. Back up both.
DB_PASSWORD=$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')
# Opens every stored key.
ZACK_REQUEST_SECRET_KEY=$(head -c 32 /dev/urandom | base64)
# Sign-in codes, invitations and the morning mail. See docs/host.md.
SMTP_HOST=
SMTP_FROM=
SMTP_PORT=
SMTP_SECURITY=
SMTP_USER=
# Put the password in single quotes.
SMTP_PASSWORD=
# Or leave SMTP empty and use resend.com.
RESEND_API_KEY=
RESEND_FROM=
EOF
  # Unlike mv, this never replaces a file.
  ln "$new" .env || { rm "$new"; exit 1; }
  rm "$new"
fi
for wanted in "ZACK_DOMAIN=$domain" "ZACK_PORT=${ZACK_PORT:-}" "ZACK_NAME=${ZACK_NAME:-}" "ZACK_IMAGE=${ZACK_IMAGE:-}"; do
  case $wanted in *=) ;; *) grep -qxF "$wanted" .env || stop "This Zack has another ${wanted%%=*}. Change it in $(pwd)/.env and run up.sh again." ;; esac
done
value() { sed -n "s/^$1=//p" .env | tail -1; }
domain=$(value ZACK_DOMAIN) pinned=$(value ZACK_IMAGE)
origin=http://localhost:$(value ZACK_PORT)
[ -z "$domain" ] || origin=https://$domain

# Sets one line of .env in one step, so that a full disk never cuts a key off.
put() {
  ! grep -qxF "$1=$2" .env || return 0
  new=$(mktemp .env.XXXXXX)
  if ! { awk -v name="$1=" -v value="$2" -v about="${3:-}" '
    index($0, name) == 1 { if (!done++) print name value; next }
    { print }
    END { if (!done) { if (about) print about; print name value } }' .env > "$new" && mv "$new" .env; }; then
    rm "$new"
    exit 1
  fi
}
# ZACK_WEB_URL decides about web access: empty is off, "here" are the two containers of compose.yml,
# anything else is a Sonde somewhere else. A .env that does not know it yet gets it where there is memory.
here=http://web:7317 told=
if ! grep -q '^ZACK_WEB_URL=' .env; then
  # Docker may not say it. Then there is not enough.
  memory=$(docker info --format '{{.MemTotal}}' 2>/dev/null) || memory=
  case $memory in '' | *[!0-9]*) memory=0 ;; esac
  url=$here
  told="Agents can search and read the web through it, with two more containers. To turn that off, empty ZACK_WEB_URL in $(pwd)/.env and run up.sh again."
  # A computer sold with 4 GB has a little less.
  [ "$memory" -ge 3500000000 ] || {
    url=
    told="Agents cannot search the web through it, because the two containers for that want a computer with 4 GB. To add them anyway, set ZACK_WEB_URL=$here in $(pwd)/.env and run up.sh again."
  }
  put ZACK_WEB_URL "$url" "# Web access for agents. $here: the one that up.sh starts. Empty: none"
fi
# With quotes or a slash at the end it is the same address for Zack.
plain() { value "$1" | sed "s/^[[:space:]]*[\"']*[[:space:]]*//; s/[[:space:]]*[\"']*[[:space:]]*\$//"; }
web=$(plain ZACK_WEB_URL | sed 's|/*$||')
# With a browser for agents it is another image. That one starts only where somebody asked for it.
sonde=web other=browser
[ "$(plain ZACK_WEB_BROWSER)" != 1 ] || { sonde=browser other=web; }
profiles=$(value COMPOSE_PROFILES | tr , '\n' | sed '/^web$/d; /^browser$/d' | paste -s -d , -)
if [ "$web" = "$here" ]; then
  [ -n "$(value ZACK_WEB_TOKEN)" ] || put ZACK_WEB_TOKEN "$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')"
  grep -q '^ZACK_WEB_BROWSER=' .env || put ZACK_WEB_BROWSER "" "# 1: agents can also use a browser of this server on the public web. It wants 2 GB of memory for itself"
  put COMPOSE_PROFILES "${profiles:+$profiles,}$sonde"
else
  put COMPOSE_PROFILES "$profiles"
fi

# Without the web, so that nothing about it keeps Zack from starting.
zack() { COMPOSE_PROFILES=$profiles docker compose "$@"; }
# Takes containers of the web away, if there are any.
away() {
  [ -z "$(docker compose --profile web --profile browser ps --all --quiet "$@")" ] ||
    docker compose --profile web --profile browser rm --stop --force "$@"
}
[ -n "$pinned" ] || zack pull --quiet || echo "Could not look for a newer version. Starting the one that is here."
start() {
  # After a port was taken, Docker keeps a container without a network.
  broken=$(zack ps --all --quiet --status created --status exited)
  zack up -d --wait ${broken:+--force-recreate} && return
  docker compose logs --tail 20 zack >&2
  stop "Zack did not start. If its port is taken, change ZACK_PORT in $(pwd)/.env and run up.sh again."
}
start
version=$(docker inspect --format '{{index .Config.Labels "org.opencontainers.image.version"}}' "$(docker compose ps --quiet zack)")
echo "Zack ${version:+$version }runs at $origin"
[ -z "$pinned" ] || echo "It stays on this version because of ZACK_IMAGE in $(pwd)/.env"
page() { docker compose exec -T zack curl -fsS -H 'X-Forwarded-Proto: https' "http://127.0.0.1:3000$1" 2>/dev/null; }
health=$(page /api/health) || health=
case $web:$health in
  "$here":*'"web":true'*)
    # Both answer under the same name.
    away "$other"
    docker compose up -d --wait --wait-timeout 180 "$sonde" searxng ||
      told="Zack runs, but its web access did not start. To see why: cd $(pwd) && docker compose ps --all && docker compose logs $sonde" ;;
  *)
    if [ "$web" = "$here" ]; then
      told="Zack runs, but cannot use its web access. Check ZACK_WEB_TOKEN in $(pwd)/.env: letters and digits only. Then run up.sh again."
      # After restore.sh, or when a newer image could not be fetched.
      case $health in *'"web":'*) ;; *) told="This version of Zack has no web access yet. After an update, up.sh starts it." ;; esac
      put COMPOSE_PROFILES "$profiles"
    fi
    away web browser searxng ;;
esac
[ -z "$told" ] || echo "$told"

# A server without people has a link in its log. Whoever opens it is the owner.
link() { docker compose logs --no-log-prefix zack 2>&1 | grep -o "$origin/start/[A-Za-z0-9_-]*" | tail -1; }
if page / | grep -q 'Nobody is here yet'; then
  owner=$(link)
  # It works for an hour. A new start makes a new one.
  { [ -n "$owner" ] && page "${owner#"$origin"}" >/dev/null; } || { docker compose restart zack; start; owner=$(link); }
  echo "Nobody is here yet. Open this link within an hour, and you are the owner:"
  echo "$owner"
fi
