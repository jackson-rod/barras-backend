#!/usr/bin/env bash
# What `just infra-check` runs, on the repository's root, or on the one given: a test gives a copy.
# The first two checks need no Docker. It runs on bash 3.2, macOS's, as on bash 5.
set -euo pipefail
root="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)}"
cd "$root"

# The setting by which the local-database guard knows the Postgres of compose.yaml: a deployed server
# that carried it would pass for the local one (ADR-0030). In two pieces, since this file is searched
# too. git grep reads the files git tracks or would track.
marker="cluster""_name"
found=0
git grep -n --untracked "$marker" -- infra || found=$?
case "$found" in
    0)
        echo "infra/ names the setting that marks the local Postgres: a deployed server must never carry it" >&2
        exit 1
        ;;
    1) ;;
    *) exit "$found" ;;
esac

# The image of a service of a Compose file: the `image:` line under the service's name, the one form
# both files use. Nothing when it has none.
image_of() {
    awk -v service="  $2:" '
        $0 == service { inside = 1; next }
        /^  [^ #]/ || /^[^ #]/ { inside = 0 }
        inside && $1 == "image:" { print $2; exit }
    ' "$1"
}

staging=infra/staging/compose.yaml
for service in postgres valkey; do
    ours="$(image_of "$staging" "$service")"
    tested="$(image_of compose.yaml "$service")"
    if [ -z "$ours" ] || [ -z "$tested" ] || [ "$ours" != "$tested" ]; then
        echo "$service: $staging runs '$ours', compose.yaml '$tested': staging must run what the tests run" >&2
        exit 1
    fi
done

# The machine's secret files are not here: empty ones stand in, since Compose 2 wants them to exist
# even when it is told not to read them.
secrets="$(mktemp -d)"
trap 'rm -rf "${secrets:?}"' EXIT
touch "$secrets/api.env" "$secrets/ingest.env" "$secrets/migrate.env" "$secrets/roles.env"
BARRAS_ETC="$secrets" API_HOST=api.staging.example.test IMAGES=registry.example.test/owner API_SHA=sha INGEST_SHA=sha \
    docker compose --file "$staging" --env-file /dev/null --profile deploy config --quiet

caddy="$(image_of "$staging" caddy)"
caddy() {
    docker run --rm --network none --env API_HOST=api.staging.example.test \
        --volume "$PWD/infra/staging/caddy:/etc/caddy:ro" "$caddy" caddy "$@"
}
caddy fmt --diff /etc/caddy/Caddyfile >/dev/null
# It logs its whole start at `info`, which only a failure makes worth reading.
if ! output="$(caddy validate --config /etc/caddy/Caddyfile 2>&1)"; then
    printf '%s\n' "$output" >&2
    exit 1
fi
echo "infra/: the Compose file and the Caddyfile are valid"
