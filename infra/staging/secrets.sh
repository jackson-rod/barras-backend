#!/usr/bin/env bash
# Writes staging's secret files on its machine, as root, from a terminal (BAR-105 spec §3.8). It draws
# what Barras owns, and asks for what other services gave the owner. A file that exists is left as it
# is, so running it again draws nothing: infra/README.md says how to change one.
set -euo pipefail
umask 077
etc="${BARRAS_ETC:-/etc/barras}"

if [ -e "$etc/api.env" ]; then
    echo "$etc/api.env exists already: nothing was drawn or asked" >&2
    exit 1
fi
mkdir -p "$etc/valkey"

# Letters and digits alone, so that a URL carries it unescaped: 32 of them hold 190 bits.
password() {
    local drawn=""
    while [ "${#drawn}" -lt 32 ]; do
        drawn="$drawn$(openssl rand -base64 48 | tr -dc 'A-Za-z0-9')"
    done
    printf '%s' "${drawn:0:32}"
}

# Asks for a value once; `secret` does not show it as it is typed. An empty answer leaves it out.
ask_optional() {
    local value=""
    printf '%s: ' "$2" >&2
    if [ "${3:-}" = secret ]; then
        IFS= read -r -s value
        echo >&2
    else
        IFS= read -r value
    fi
    printf -v "$1" '%s' "$value"
}

# Asks for a value until one is given.
ask() {
    printf -v "$1" '%s' ""
    while [ -z "${!1}" ]; do
        ask_optional "$@"
    done
}

ask smtp_url "The mail server's URL, smtp://user:password@host:587" secret
ask email_from "The address the emails come from"
ask apple_audiences "Apple's audiences, the app's bundle id"
ask google_audiences "Google's audiences, the app's OAuth client ids, separated by commas"
ask apple_app_ids "The iOS apps, <team id>.<bundle id>"
ask android_apps "The Android apps, <package>@<SHA-256 fingerprint>"
ask expo_token "The access token of Expo's robot user" secret
# All four or none: without them billing is off, and nobody can buy Pro. Two keys, so that the binary
# behind the public port holds none that can delete a customer.
ask_optional revenuecat_project "RevenueCat's project id, or nothing to leave billing off"
ask_optional revenuecat_reads "RevenueCat's key that only reads customers' information, for barras-api, or nothing" secret
ask_optional revenuecat_writes "RevenueCat's key that also writes customers, for barras-ingest, or nothing" secret
ask_optional revenuecat_webhook "The secret that signs RevenueCat's notices, or nothing" secret

superuser="$(password)"
owner="$(password)"
api="$(password)"
ingest="$(password)"
valkey="$(password)"
ingest_valkey="$(password)"
token_key="$(openssl genpkey -algorithm ed25519 -outform DER | openssl base64 -A)"
hmac_key="$(openssl rand -base64 32)"
retention_key="$(openssl rand -base64 32)"
draft_key="$(openssl rand -base64 32)"
api_database="postgres://barras_api:$api@postgres:5432/barras"

cat >"$etc/roles.env" <<EOF
POSTGRES_PASSWORD=$superuser
BARRAS_OWNER_PASSWORD=$owner
BARRAS_API_PASSWORD=$api
BARRAS_INGEST_PASSWORD=$ingest
EOF

cat >"$etc/migrate.env" <<EOF
API_DATABASE_URL=postgres://barras_owner:$owner@postgres:5432/barras
EOF

cat >"$etc/ingest.env" <<EOF
INGEST_DATABASE_URL=postgres://barras_ingest:$ingest@postgres:5432/barras
INGEST_VALKEY_URL=redis://ingest:$ingest_valkey@valkey:6379
INGEST_SMTP_URL=$smtp_url
INGEST_EMAIL_FROM=$email_from
INGEST_EXPO_ACCESS_TOKEN=$expo_token
INGEST_REVENUECAT_PROJECT=$revenuecat_project
INGEST_REVENUECAT_SECRET_KEY=$revenuecat_writes
EOF

# barras-api has every command but the dangerous ones, on the keys and channels under `barras:` alone.
# barras-ingest publishes the ticks and the trends, writes the latest quotes and answers its probe, no
# more.
digest() {
    local line
    line="$(printf '%s' "$1" | openssl dgst -sha256 -r)"
    printf '%s' "${line%% *}"
}
cat >"$etc/valkey/users.acl" <<EOF
user default off
user barras on #$(digest "$valkey") ~barras:* &barras:* +@all -@dangerous
user ingest on #$(digest "$ingest_valkey") %W~barras:rt:quote:* &barras:rt:ticks &barras:rt:trends -@all +ping +publish +set
EOF
# The image runs its server as a user of its own, which must read this file. /etc/barras itself lets
# in root alone, and the file holds only the digests of passwords drawn at random.
chmod 0755 "$etc/valkey"
chmod 0644 "$etc/valkey/users.acl"

# Last, since its presence says that the others are whole.
cat >"$etc/api.env.new" <<EOF
API_DATABASE_URL=$api_database
API_DATABASE_READ_URL=$api_database
API_VALKEY_URL=redis://barras:$valkey@valkey:6379
API_ACCESS_TOKEN_KEYS=staging-1:$token_key
API_HMAC_KEY=$hmac_key
API_RETENTION_KEY=$retention_key
API_DRAFT_KEY=$draft_key
API_SMTP_URL=$smtp_url
API_EMAIL_FROM=$email_from
API_APPLE_AUDIENCES=$apple_audiences
API_GOOGLE_AUDIENCES=$google_audiences
API_APPLE_APP_IDS=$apple_app_ids
API_ANDROID_APPS=$android_apps
API_REVENUECAT_PROJECT=$revenuecat_project
API_REVENUECAT_SECRET_KEY=$revenuecat_reads
API_REVENUECAT_WEBHOOK_SECRET=$revenuecat_webhook
EOF
mv "$etc/api.env.new" "$etc/api.env"

echo "Staging's secrets are in $etc. Keep a copy of API_RETENTION_KEY and of API_DRAFT_KEY, of $etc/api.env, in a password manager: they can never change."
