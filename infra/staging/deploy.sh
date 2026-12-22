#!/usr/bin/env bash
# Deploys staging, or rolls it back, on its machine: `deploy <sha>` or `rollback <sha>`, as one
# argument (BAR-105 spec §3.10). setup.sh installs it as /usr/local/sbin/barras-deploy, owned by root,
# the one command the deploy key may run. It never updates itself: the owner installs a new version,
# so no commit can change what that key may do.
#
# It runs as root on input from the network: everything it is asked is in that one argument, matched
# whole before anything else happens.
set -euo pipefail
# sshd and sudo let a client choose the locale, on which the ranges of a pattern depend.
export LC_ALL=C

# sudo hands on neither variable, so on the machine these are always the defaults; a test sets them.
export BARRAS_ETC="${BARRAS_ETC:-/etc/barras}"
state="${BARRAS_STATE:-/var/lib/barras}"
repository="$state/repository" # a clone, whose remote setup.sh sets
current="$state/current"       # the files of the services that run
next="$state/next"             # the files of the commit being deployed

fail() {
    echo "barras-deploy: $1" >&2
    exit "${2:-1}"
}

request='^(deploy|rollback) ([0-9a-f]{40})$'
if [ "$#" -ne 1 ] || ! [[ $1 =~ $request ]]; then
    fail 'it takes "deploy <full SHA>" or "rollback <full SHA>", and nothing else' 2
fi
mode="${BASH_REMATCH[1]}"
sha="${BASH_REMATCH[2]}"

# One line per setting, <name>=<value>; read, never run.
setting() {
    local value
    value="$(sed -n "s/^$1=//p" "$BARRAS_ETC/staging.conf")"
    [ -n "$value" ] || fail "$BARRAS_ETC/staging.conf sets no $1"
    printf '%s' "$value"
}
API_HOST="$(setting API_HOST)"
IMAGES="$(setting IMAGES)"
export API_HOST IMAGES API_SHA="$sha" INGEST_SHA="$sha"

exec 9>"$state/lock"
flock --nonblock 9 || fail "another deploy or rollback is running"

git -C "$repository" fetch --quiet --no-tags origin '+refs/heads/develop:refs/remotes/origin/develop'
git -C "$repository" merge-base --is-ancestor "$sha^{commit}" refs/remotes/origin/develop 2>/dev/null ||
    fail "$sha is not a commit of develop"

# Compose on the files of the folder `files`, whose relative paths are always those of `current`, so
# that a service keeps its configuration, and so its container, from one deploy to the next.
compose() {
    docker compose --project-directory "$current" --env-file /dev/null --file "$files/compose.yaml" "$@"
}

# As the superuser, through the container's own socket. The passwords come from the container's
# environment. Postgres logs a statement that fails whole, and these hold passwords: not this session.
roles() {
    compose exec -T --env PGOPTIONS='-c log_min_error_statement=panic' postgres \
        psql --no-psqlrc --quiet --username=postgres --dbname=barras <"$next/sql/roles.sql"
}

# Over TCP: while the image makes a new database, a temporary server answers on the socket alone.
wait_for_postgres() {
    local attempt
    for attempt in $(seq 60); do
        if compose exec -T postgres pg_isready --quiet --host=127.0.0.1 --username=postgres --dbname=barras </dev/null; then
            return
        fi
        sleep 1
    done
    fail "postgres did not answer after $attempt tries"
}

# Fails unless a service stays up: Docker restarts a process that exits for ever, and nothing else
# would tell.
stays_up() {
    local container before after
    container="$(compose ps --quiet "$1")"
    [ -n "$container" ] || fail "$1 has no container running"
    before="$(docker inspect --format '{{.RestartCount}}' "$container")"
    sleep 15
    after="$(docker inspect --format '{{.State.Status}} {{.RestartCount}}' "$container")"
    [ "$after" = "running $before" ] || fail "$1 does not stay up at $sha: its logs say why"
}

replace() {
    compose up --detach --no-deps "$1"
    stays_up "$1"
}

# The commit whose image a service runs, from its container rather than from what was asked.
running() {
    local container image
    container="$(compose ps --quiet "$1")"
    [ -n "$container" ] || return 0
    image="$(docker inspect --format '{{.Config.Image}}' "$container")"
    printf '%s' "${image##*:}"
}

files="$current"
before_api="" before_ingest=""
if [ -f "$current/compose.yaml" ]; then
    before_api="$(running api)"
    before_ingest="$(running ingest)"
elif [ "$mode" = rollback ]; then
    fail "nothing was ever deployed here, so there is nothing to roll back"
fi

if [ "$mode" = deploy ]; then
    rm -rf "$next"
    mkdir -p "$next" "$current/caddy"
    git -C "$repository" archive "$sha" infra/staging | tar -x -C "$next" --strip-components=2
    files="$next"
    compose --profile deploy pull --quiet
    compose up --detach postgres valkey
    wait_for_postgres
    stays_up valkey
    # The migrations log in as a role this makes; then it takes away rights on the tables they made.
    roles
    compose --profile deploy run --rm --no-deps -T migrate </dev/null
    roles
    # Written over, never moved: Caddy's container holds the folder `current/caddy` itself.
    cp -R "$next/." "$current/"
    files="$current"
else
    compose pull --quiet api ingest
fi

replace ingest
replace api

if [ "$mode" = deploy ]; then
    replace caddy
    # A container just started answers its first reload a moment later.
    reloaded=no
    for _ in $(seq 10); do
        if compose exec -T caddy caddy reload --config /etc/caddy/Caddyfile </dev/null; then
            reloaded=yes
            break
        fi
        sleep 1
    done
    [ "$reloaded" = yes ] || fail "caddy refused its configuration, and goes on with the one it had"
fi

# The images that neither runs now nor ran before this. One still in use is refused, which is no
# failure of the deploy.
for pair in "api $before_api" "ingest $before_ingest"; do
    name="$IMAGES/barras-${pair%% *}"
    docker image ls --format '{{.Tag}}' "$name" | while read -r tag; do
        case "$tag" in
            "$sha" | "${pair#* }" | "<none>") ;;
            *) docker image rm "$name:$tag" >/dev/null || true ;;
        esac
    done
done

# What the workflow compares with the commit it asked for.
echo "ingest $(running ingest)"
echo "api $(running api)"
