#!/usr/bin/env bash
# Maakt van een kale Ubuntu 24.04 de beheer-VM: bouwt het Skipper-pakket en installeert
# `skipper-fleet`, waarmee je alle andere VM's inricht en bijwerkt. Zie docs/beheer-vm.md.
# Draai het opnieuw na `git pull` voor een nieuw pakket; daarna: sudo skipper-fleet update
#
# Gebruik, vanuit de gekloonde repository:  sudo deploy/setup-manage.sh
set -euo pipefail

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
die() { echo "FOUT: $*" >&2; exit 1; }
[[ $EUID -eq 0 ]] || die "draai dit met sudo"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
USER_NAME="${SUDO_USER:-root}"
USER_HOME="$(getent passwd "$USER_NAME" | cut -d: -f6)"
[[ ! -f /etc/skipper/node.json && ! -f /etc/skipper/runtime.toml ]] || die "op deze VM draait al een Skipper; neem een aparte VM voor beheer"

say "1. Pakketten"
export DEBIAN_FRONTEND=noninteractive
# A new Ubuntu may be fetching its own updates, and the timeout does not cover that lock.
for ((try = 1; ; try++)); do
    apt-get -q -y -o DPkg::Lock::Timeout=300 update && break
    ((try < 12)) || die "apt-get update lukt niet; heeft deze VM internet, of een updateserver (docs/updateserver.md)?"
    sleep 10
done
apt-get -q -y -o DPkg::Lock::Timeout=300 install build-essential pkg-config git curl ca-certificates python3 openssh-client

say "2. Skipper bouwen (de eerste keer duurt dit een tijd)"
MEM_MB="$(awk '/^(MemTotal|SwapTotal):/ { kb += $2 } END { print int(kb / 1024) }' /proc/meminfo)"
if [[ $MEM_MB -lt 5500 && ! -e /swapfile && -z "${SKIP_BUILD:-}" ]]; then
    echo "Weinig werkgeheugen ($MEM_MB MB): 4 GB swap toevoegen in /swapfile."
    fallocate -l 4G /swapfile && chmod 600 /swapfile && mkswap /swapfile >/dev/null && swapon /swapfile
    echo '/swapfile none swap sw 0 0' >> /etc/fstab
fi
CARGO="$USER_HOME/.cargo/bin/cargo"
UPDATES="$(python3 -I "$REPO/deploy/fleet/skipper_updates.py" address)"
RUST_FROM=() CARGO_SOURCES=""
if [[ -n $UPDATES ]]; then
    RUST_FROM=("RUSTUP_DIST_SERVER=https://$UPDATES/rust" "RUSTUP_UPDATE_ROOT=https://$UPDATES/rust/rustup")
    CARGO_SOURCES=/etc/skipper-updates/cargo.toml
fi
if [[ -z "${SKIP_BUILD:-}" ]]; then
    MSRV="$(sed -n 's/^rust-version = "\(.*\)"/\1/p' "$REPO/Cargo.toml")"
    if [[ ! -x "$CARGO" ]]; then
        INSTALLER="https://sh.rustup.rs"
        [[ -z $UPDATES ]] || INSTALLER="https://$UPDATES/rust/rustup/rustup-init.sh"
        sudo -u "$USER_NAME" -H env "${RUST_FROM[@]}" bash -c "curl -sSf $INSTALLER | sh -s -- -y --profile minimal"
    elif ! dpkg --compare-versions "$(sudo -u "$USER_NAME" -H "$CARGO" --version | cut -d' ' -f2)" ge "$MSRV"; then
        sudo -u "$USER_NAME" -H env "${RUST_FROM[@]}" "$USER_HOME/.cargo/bin/rustup" update stable
    fi
fi
WORK="$(sudo -u "$USER_NAME" mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
sudo -u "$USER_NAME" -H env CARGO="$CARGO" SKIP_BUILD="${SKIP_BUILD:-}" VERSION="${VERSION:-}" CARGO_SOURCES="$CARGO_SOURCES" \
    "$REPO/deploy/fleet/build-deb.sh" "$WORK/skipper.deb"

say "3. Installeren"
apt-get -q -y -o DPkg::Lock::Timeout=300 install --allow-downgrades "$WORK/skipper.deb"
install -d -m 700 /var/lib/skipper-fleet
install -m 600 "$WORK/skipper.deb" /var/lib/skipper-fleet/skipper.deb
skipper-fleet init
systemctl enable -q --now skipper-backup.timer
# The web page: where the source is, and whose it is (docs/beheer-pagina.md).
python3 - "$REPO" "$USER_NAME" > /etc/skipper-fleet/source.json <<'SOURCE'
import json, sys
print(json.dumps({"repo": sys.argv[1], "user": sys.argv[2]}))
SOURCE
systemctl enable -q skipper-manage.service skipper-manage-web.service
systemctl restart skipper-manage.service  # and with it the web part, when that runs
systemctl start skipper-manage-web.service

say "Klaar"
if [[ "$(skipper-fleet list 2>/dev/null)" == *'(oud)'* ]]; then
    echo "Zet het nieuwe pakket op alle VM's met:  sudo skipper-fleet update"
else
    echo "Maak de andere VM's met: sudo skipper-fleet create   (zie docs/beheer-vm.md)."
    echo "Alle opdrachten: skipper-fleet --help"
fi
echo "Beheren kan ook in de browser: $(python3 /usr/share/skipper/skipper_manage.py address)"
