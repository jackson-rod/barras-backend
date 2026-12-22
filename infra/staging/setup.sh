#!/usr/bin/env bash
# Prepares a new arm64 Ubuntu machine for staging, as root, from a clone of the repository that the
# owner has read (BAR-105 spec §3.12): Docker, the updates, the logs, the deploy user and its one
# command, the nightly dump. It may run again, and does so to install a new version of the scripts.
#
#   sudo infra/staging/setup.sh <the API's host> <the registry and its owner> <file of the deploy key>
#
# It leaves the firewall's own rules alone. Oracle's images bring some that let in SSH, refuse the rest
# and guard the boot volume; Docker puts those of a published port ahead of them. It adds only what
# keeps the containers from the provider's link-local services (BAR-105 plan S5).
set -euo pipefail

fail() {
    echo "setup: $1" >&2
    exit 1
}

[ "$#" -eq 3 ] || fail "it takes the API's host, the registry with its owner, and the file of the deploy key's public half"
api_host="$1" images="$2" key="$3"
[[ $api_host =~ ^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,}$ ]] || fail "the API's host is not a lower-case DNS name"
[[ $images =~ ^[a-z0-9.-]+/[a-z0-9-]+$ ]] || fail "the registry and its owner are not <registry>/<owner>, in lower case"
ssh-keygen -l -f "$key" >/dev/null || fail "$key holds no public key"
[ "$(wc -l <"$key")" -le 1 ] || fail "$key holds more than one line"
[ "$(id -u)" -eq 0 ] || fail "it runs as root"
. /etc/os-release
case "$ID $VERSION_ID" in
    "ubuntu 24.04" | "ubuntu 26.04") ;;
    *) fail "it knows Ubuntu 24.04 and 26.04, not $ID $VERSION_ID" ;;
esac
[ "$(dpkg --print-architecture)" = arm64 ] || fail "the images are for arm64"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# Root reads a clone that belongs to the user who made it, which git refuses unless told.
origin="$(git -c safe.directory='*' -C "$here" remote get-url origin)"
[[ $origin =~ ^https:// ]] || fail "this clone's origin is not an https URL, which the machine fetches with no credential"

export DEBIAN_FRONTEND=noninteractive
apt-get update --quiet
apt-get install --yes --quiet ca-certificates curl git gnupg iptables unattended-upgrades
install -d -m 0755 /etc/apt/keyrings
curl --fail --silent --show-error --location --proto '=https' \
    --output /etc/apt/keyrings/docker.asc.new https://download.docker.com/linux/ubuntu/gpg
# The one key Docker's install guide names: its packages run as root.
fingerprints="$(gpg --show-keys --with-colons /etc/apt/keyrings/docker.asc.new | awk -F: '$1 == "pub" { want = 1 } $1 == "fpr" && want { print $10; want = 0 }')"
[ "$fingerprints" = 9DC858229FC7DD38854AE2D88D81803C0EBFCD88 ] || fail "Docker's apt key is not the one this script knows"
install -m 0644 /etc/apt/keyrings/docker.asc.new /etc/apt/keyrings/docker.asc
rm /etc/apt/keyrings/docker.asc.new
cat >/etc/apt/sources.list.d/docker.sources <<EOF
Types: deb
URIs: https://download.docker.com/linux/ubuntu
Suites: $VERSION_CODENAME
Components: stable
Architectures: arm64
Signed-By: /etc/apt/keyrings/docker.asc
EOF
apt-get update --quiet

# Before Docker starts for the first time, so that no container ever logs elsewhere.
install -d -m 0755 /etc/docker
printf '{\n  "log-driver": "journald"\n}\n' >/etc/docker/daemon.json
apt-get install --yes --quiet docker-ce docker-ce-cli containerd.io docker-compose-plugin
systemctl enable --now docker
install -D -m 0644 "$here/system/journald.conf" /etc/systemd/journald.conf.d/barras.conf
systemctl restart systemd-journald
install -m 0644 "$here/system/apt.conf" /etc/apt/apt.conf.d/60barras

install -d -m 0700 /etc/barras /var/lib/barras
printf 'API_HOST=%s\nIMAGES=%s\n' "$api_host" "$images" >/etc/barras/staging.conf
if [ ! -d /var/lib/barras/repository ]; then
    git clone --quiet --bare "$origin" /var/lib/barras/repository
fi
git -C /var/lib/barras/repository remote set-url origin "$origin"
install -m 0755 "$here/deploy.sh" /usr/local/sbin/barras-deploy
install -m 0755 "$here/backup.sh" /usr/local/sbin/barras-backup
install -m 0644 "$here/system/barras-backup.service" "$here/system/barras-backup.timer" "$here/system/barras-firewall.service" /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now barras-backup.timer
systemctl enable barras-firewall.service
systemctl restart barras-firewall.service

id deploy >/dev/null 2>&1 || useradd --create-home --shell /bin/sh deploy
passwd --lock deploy >/dev/null
visudo --check --quiet --file="$here/system/sudoers"
install -m 0440 "$here/system/sudoers" /etc/sudoers.d/barras-deploy
install -m 0644 "$key" /etc/ssh/barras-deploy.pub
# 10: sshd keeps the first value it reads, and cloud images bring a 50-cloud-init.conf.
install -m 0644 "$here/system/sshd.conf" /etc/ssh/sshd_config.d/10-barras.conf
sshd -t || fail "sshd refuses its configuration: remove /etc/ssh/sshd_config.d/10-barras.conf before closing this session"
systemctl reload ssh

echo "The machine is ready. Next: sudo $here/secrets.sh"
