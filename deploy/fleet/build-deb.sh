#!/usr/bin/env bash
# Builds the one package that goes on every Skipper VM.
#   deploy/fleet/build-deb.sh <output.deb>     (as a normal user, from the repository)
# SKIP_BUILD=1 takes the binaries that are already in target/release.
set -euo pipefail
OUT="$(realpath -m "$1")"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO"
CARGO="${CARGO:-cargo}"
# Set by setup-manage.sh when the libraries come from an update server.
FROM=()
[[ -z "${CARGO_SOURCES:-}" ]] || FROM=(--config "$CARGO_SOURCES")
if [[ -z "${SKIP_BUILD:-}" ]]; then
    "$CARGO" "${FROM[@]}" build --locked --release -p skipper-agent -p skipper-cli -p skipper-runtime -p skipper-s7-cli -p skipper-dwh-cli
    "$CARGO" "${FROM[@]}" build --locked --release -p skipper-runtime --example units_demo_plc
fi
# Higher for every commit, so an update is always newer: 0.1.0+r412.gabcdef0
BASE="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
VERSION="${VERSION:-$BASE+r$(git rev-list --count HEAD).g$(git rev-parse --short=7 HEAD)}"
ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
chmod 755 "$ROOT"
install -d "$ROOT"/{DEBIAN,usr/bin,usr/lib/systemd/system,usr/share/skipper}
for b in skipper skipper-agent skipper-runtime skipper-s7 skipper-dwh; do install -m 755 "target/release/$b" "$ROOT/usr/bin/"; done
install -m 755 target/release/examples/units_demo_plc "$ROOT/usr/bin/skipper-demo-plc"
install -m 755 deploy/fleet/skipper-node deploy/fleet/skipper-fleet "$ROOT/usr/bin/"
install -m 644 deploy/fleet/skipper_pair.py deploy/fleet/skipper_tls.py "$ROOT/usr/share/skipper/"
install -m 644 deploy/fleet/skipper_updates.py "$ROOT/usr/share/skipper/"
install -m 644 deploy/fleet/skipper_manage.py "$ROOT/usr/share/skipper/"
install -m 644 deploy/fleet/skipper_mqtt.py "$ROOT/usr/share/skipper/"
install -m 644 deploy/fleet/skipper_readers.py "$ROOT/usr/share/skipper/"
install -m 644 deploy/fleet/skipper_roles.py "$ROOT/usr/share/skipper/"
install -d "$ROOT/usr/share/skipper/manage"
install -m 644 deploy/fleet/manage/* assets/logo.svg "$ROOT/usr/share/skipper/manage/"
install -m 755 deploy/tune-postgres.sh "$ROOT/usr/share/skipper/"
install -m 644 deploy/fleet/prepare-template.sh "$ROOT/usr/share/skipper/"
install -m 644 deploy/fleet/skipper_{create,hosts,mirror}.py deploy/proxmox/skipper-{vm,host}.sh "$ROOT/usr/share/skipper/"
install -m 755 deploy/fleet/askpass "$ROOT/usr/share/skipper/"
install -m 644 deploy/examples/demo-plant/demo-{plant,displays}.json "$ROOT/usr/share/skipper/"
for u in skipper-agent.service skipper-runtime.service skipper-dwh.service skipper-test-plc@.service; do
    sed -e 's|/usr/local/bin/|/usr/bin/|' -e 's|/etc/skipper/test-plc.json|/usr/share/skipper/demo-plant.json|' \
        -e 's|/etc/skipper/runtime.env|/etc/skipper/skipper.env|' "deploy/$u" > "$ROOT/usr/lib/systemd/system/$u"
    chmod 644 "$ROOT/usr/lib/systemd/system/$u"
done
install -m 644 deploy/fleet/skipper-{votes,firewall}.service "$ROOT/usr/lib/systemd/system/"
install -m 644 deploy/fleet/skipper-manage{,-web}.service "$ROOT/usr/lib/systemd/system/"
install -m 644 deploy/fleet/skipper-backup.{service,timer} "$ROOT/usr/lib/systemd/system/"
cat > "$ROOT/DEBIAN/control" <<CONTROL
Package: skipper
Version: $VERSION
Architecture: $(dpkg --print-architecture)
Maintainer: Skipper <noreply@invalid>
Depends: python3, libc6, adduser, openssl, sudo
Section: misc
Priority: optional
Description: Skipper SCADA
 The same package for every VM; skipper-node gives a VM its task.
CONTROL
# Nothing is started or restarted here: skipper-fleet decides which server goes first.
cat > "$ROOT/DEBIAN/postinst" <<'POSTINST'
#!/bin/sh
set -e
if [ "$1" = configure ]; then
    getent passwd skipper >/dev/null || adduser --quiet --system --group --home /var/lib/skipper --shell /usr/sbin/nologin skipper
    install -d -m 755 /etc/skipper
    [ ! -d /run/systemd/system ] || systemctl daemon-reload
fi
POSTINST
chmod 755 "$ROOT/DEBIAN/postinst"
mkdir -p "$(dirname "$OUT")"
dpkg-deb --root-owner-group -Zxz --build "$ROOT" "$OUT" >/dev/null
echo "$VERSION"
