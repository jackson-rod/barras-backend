#!/usr/bin/env bash
# Dumps staging's database, and drops the dumps older than 7 days once the new one is whole (BAR-105
# spec §3.7). barras-backup.timer runs it every night. The dumps stay on the machine: they cover a
# mistake, not its loss.
set -euo pipefail
umask 077
folder="${BARRAS_STATE:-/var/lib/barras}/backups"
mkdir -p "$folder"

container="$(docker ps --quiet --filter label=com.docker.compose.project=barras-staging --filter label=com.docker.compose.service=postgres)"
if [ -z "$container" ]; then
    echo "barras-backup: postgres does not run, so nothing was dumped" >&2
    exit 1
fi
file="$folder/barras-$(date -u +%Y%m%dT%H%M%SZ).dump"
trap 'rm -f "$file.part"' EXIT
docker exec "$container" pg_dump --username=postgres --dbname=barras --format=custom >"$file.part"
mv "$file.part" "$file"
find "$folder" -name 'barras-*.dump' -mtime +6 -delete
echo "dumped $file"
