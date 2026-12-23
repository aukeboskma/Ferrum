#!/usr/bin/env bash
# Builds the one package that goes on every Ferrum VM.
#   deploy/fleet/build-deb.sh <output.deb>     (as a normal user, from the repository)
# SKIP_BUILD=1 takes the binaries that are already in target/release.
set -euo pipefail
OUT="$(realpath -m "$1")"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO"
CARGO="${CARGO:-cargo}"
if [[ -z "${SKIP_BUILD:-}" ]]; then
    "$CARGO" build --locked --release -p ferrum-cli -p ferrum-runtime -p ferrum-s7-cli -p ferrum-dwh-cli
    "$CARGO" build --locked --release -p ferrum-runtime --example units_demo_plc
fi
# Higher for every commit, so an update is always newer: 0.1.0+r412.gabcdef0
BASE="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
VERSION="${VERSION:-$BASE+r$(git rev-list --count HEAD).g$(git rev-parse --short=7 HEAD)}"
ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
chmod 755 "$ROOT"
install -d "$ROOT"/{DEBIAN,usr/bin,usr/lib/systemd/system,usr/share/ferrum}
for b in ferrum ferrum-runtime ferrum-s7 ferrum-dwh; do install -m 755 "target/release/$b" "$ROOT/usr/bin/"; done
install -m 755 target/release/examples/units_demo_plc "$ROOT/usr/bin/ferrum-demo-plc"
install -m 755 deploy/fleet/ferrum-node deploy/fleet/ferrum-fleet "$ROOT/usr/bin/"
install -m 644 deploy/fleet/ferrum_pair.py "$ROOT/usr/share/ferrum/"
install -m 755 deploy/tune-postgres.sh "$ROOT/usr/share/ferrum/"
install -m 644 deploy/fleet/prepare-template.sh "$ROOT/usr/share/ferrum/"
install -m 644 deploy/examples/redundancy-test.json "$ROOT/usr/share/ferrum/"
for u in ferrum-runtime.service ferrum-dwh.service ferrum-test-plc@.service; do
    sed -e 's|/usr/local/bin/|/usr/bin/|' -e 's|/etc/ferrum/test-plc.json|/usr/share/ferrum/redundancy-test.json|' \
        -e 's|/etc/ferrum/runtime.env|/etc/ferrum/ferrum.env|' "deploy/$u" > "$ROOT/usr/lib/systemd/system/$u"
    chmod 644 "$ROOT/usr/lib/systemd/system/$u"
done
install -m 644 deploy/fleet/ferrum-{votes,firewall}.service "$ROOT/usr/lib/systemd/system/"
install -m 644 deploy/fleet/ferrum-backup.{service,timer} "$ROOT/usr/lib/systemd/system/"
cat > "$ROOT/DEBIAN/control" <<CONTROL
Package: ferrum
Version: $VERSION
Architecture: $(dpkg --print-architecture)
Maintainer: Ferrum <noreply@invalid>
Depends: python3, libc6, adduser, sudo
Section: misc
Priority: optional
Description: Ferrum SCADA
 The same package for every VM; ferrum-node gives a VM its task.
CONTROL
# Nothing is started or restarted here: ferrum-fleet decides which server goes first.
cat > "$ROOT/DEBIAN/postinst" <<'POSTINST'
#!/bin/sh
set -e
if [ "$1" = configure ]; then
    getent passwd ferrum >/dev/null || adduser --quiet --system --group --home /var/lib/ferrum --shell /usr/sbin/nologin ferrum
    install -d -m 755 /etc/ferrum
    [ ! -d /run/systemd/system ] || systemctl daemon-reload
fi
POSTINST
chmod 755 "$ROOT/DEBIAN/postinst"
mkdir -p "$(dirname "$OUT")"
dpkg-deb --root-owner-group -Zxz --build "$ROOT" "$OUT" >/dev/null
echo "$VERSION"
