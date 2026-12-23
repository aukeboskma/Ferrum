#!/usr/bin/env bash
# Zet een bestaande installatie van Ferrum (de oude naam) om naar Skipper, met behoud van alles:
# objecten, schermen, gebruikers, historie, audit trail, omgevingen en instellingen.
# Eenmalig, op de machine waar install-test-ubuntu.sh op gedraaid is. Zie docs/ferrum-naar-skipper.md.
#
# Gebruik, vanuit de gekloonde repository, na `git pull`:
#   sudo deploy/ferrum-naar-skipper.sh
#
# Wat het doet:
#   1. Bouwt Skipper. Ferrum draait dan nog gewoon.
#   2. Stopt Ferrum en bewaart een kopie van de instellingen, de programma's en de databases
#      met configuratie en audit trail in /var/backups/ferrum-naar-skipper.
#   3. Geeft de databases, de databasegebruiker, de Linux-gebruiker, /etc/ferrum en
#      /var/lib/ferrum de nieuwe naam. Er wordt niets gekopieerd of opnieuw opgebouwd, dus het
#      duurt ook met veel historie maar even.
#   4. Start dezelfde services onder de nieuwe naam.
# Gaat er iets mis, los het dan op en start het script opnieuw: het gaat verder waar het was.
#
# SKIP_BUILD=1 neemt de programma's die al in target/release staan.
set -euo pipefail

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
die() { echo "FOUT: $*" >&2; exit 1; }
[[ "${1:-}" != -h && "${1:-}" != --help ]] || { sed -n '2,21p' "$0"; exit 0; }
[[ $EUID -eq 0 ]] || die "draai dit met sudo"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
USER_NAME="${SUDO_USER:-root}"
USER_HOME="$(getent passwd "$USER_NAME" | cut -d: -f6)"
BACKUP=/var/backups/ferrum-naar-skipper
BIN=/usr/local/bin
UNITS=/etc/systemd/system
cd /

[[ -d /etc/ferrum || -d "$BACKUP" ]] || die "hier staat geen Ferrum; gebruik deploy/install-test-ubuntu.sh"
[[ ! -d "$BACKUP" || ! -f "$BACKUP/klaar" ]] || { echo "Deze machine is al omgezet."; exit 0; }
[[ ! -d /etc/ferrum || ! -d /etc/skipper ]] || die "/etc/ferrum en /etc/skipper bestaan allebei; ik weet niet welke geldt"
for d in /etc/ferrum /etc/skipper; do
    if [[ -f "$d/node.json" || -f "$d/redundancy-test" ]]; then
        die "dit is een VM van de beheer-VM of van de redundantietest; richt die opnieuw in (docs/ferrum-naar-skipper.md)"
    fi
    if grep -qsE '^FERRUM_(HISTORY|CONFIG)_DB=.*host=' "$d/ferrum.env" \
        && ! grep -qE '^FERRUM_(HISTORY|CONFIG)_DB=.*host=(127\.0\.0\.1|localhost)' "$d/ferrum.env"; then
        die "de databases staan op een andere machine; dat zet dit script niet om"
    fi
done
q() { runuser -u postgres -- psql -v ON_ERROR_STOP=1 -qAt "$@"; }
systemctl start postgresql
q -c 'SELECT 1' >/dev/null || die "PostgreSQL antwoordt niet"

say "1. Skipper bouwen (Ferrum draait nog)"
if [[ -z "${SKIP_BUILD:-}" ]]; then
    CARGO="$USER_HOME/.cargo/bin/cargo"
    [[ -x "$CARGO" ]] || CARGO="$(sudo -u "$USER_NAME" bash -lc 'command -v cargo')" || die "Rust niet gevonden"
    sudo -u "$USER_NAME" -H bash -c "cd '$REPO' && '$CARGO' build --release --workspace && '$CARGO' build --release -p skipper-runtime --example units_demo_plc"
fi
for b in skipper skipper-runtime skipper-s7 skipper-dwh skipper-sim examples/units_demo_plc; do
    [[ -x "$REPO/target/release/$b" ]] || die "$b is niet gebouwd"
done

say "2. Ferrum stoppen en een kopie bewaren"
install -d -m 700 "$BACKUP" "$BACKUP/bin" "$BACKUP/systemd"
# Welke services er waren: alleen de eerste keer, want daarna staan ze stil.
if [[ ! -f "$BACKUP/services" ]]; then
    for s in ferrum-demo-plc ferrum-runtime ferrum-dwh; do
        [[ -f "$UNITS/$s.service" ]] || continue
        echo "${s#ferrum-} $(systemctl is-enabled "$s" 2>/dev/null || true) $(systemctl is-active "$s" || true)"
    done > "$BACKUP/services.new"
    mv "$BACKUP/services.new" "$BACKUP/services"
fi
systemctl stop ferrum-runtime ferrum-dwh ferrum-demo-plc 2>/dev/null || true
if pgrep -u ferrum >/dev/null 2>&1; then die "er draait nog een programma van de gebruiker ferrum (zie: ps -u ferrum)"; fi
[[ -e "$BACKUP/etc" || ! -d /etc/ferrum ]] || cp -a /etc/ferrum "$BACKUP/etc"
for db in ferrum_config ferrum_audit; do
    if [[ ! -s "$BACKUP/$db.dump" && "$(q -c "SELECT 1 FROM pg_database WHERE datname = '$db'")" == 1 ]]; then
        runuser -u postgres -- pg_dump -Fc "$db" > "$BACKUP/$db.dump.new"
        mv "$BACKUP/$db.dump.new" "$BACKUP/$db.dump"
    fi
done

say "3. Namen omzetten"
# De databases, ook die van omgevingen (ferrum_config_sim). Hernoemen kan alleen zonder verbindingen.
for db in $(q -c "SELECT datname FROM pg_database WHERE datname LIKE 'ferrum\_%' ORDER BY 1"); do
    new="skipper_${db#ferrum_}"
    [[ -z "$(q -c "SELECT 1 FROM pg_database WHERE datname = '$new'")" ]] || die "database $new bestaat al"
    q -c "ALTER DATABASE \"$db\" ALLOW_CONNECTIONS false"
    q -c "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity WHERE datname = '$db'" >/dev/null
    q -c "ALTER DATABASE \"$db\" RENAME TO \"$new\"" \
        || { q -c "ALTER DATABASE \"$db\" ALLOW_CONNECTIONS true"; die "database $db is nog in gebruik"; }
    echo "  database $db -> $new"
done
# Ook als het script hiervoor halverwege stopte.
for db in $(q -c "SELECT datname FROM pg_database WHERE datname LIKE 'skipper\_%' AND NOT datallowconn"); do
    q -c "ALTER DATABASE \"$db\" ALLOW_CONNECTIONS true"
done
for db in $(q -c "SELECT datname FROM pg_database WHERE datallowconn AND NOT datistemplate"); do
    q -d "$db" <<'SQL'
SET client_min_messages = warning;
ALTER TABLE IF EXISTS ferrum_schema RENAME TO skipper_schema;
ALTER INDEX IF EXISTS ferrum_schema_pkey RENAME TO skipper_schema_pkey;
DO $$ BEGIN
    IF to_regclass('param_change') IS NOT NULL THEN
        UPDATE param_change SET source = 'skipper' WHERE source = 'ferrum';
    END IF;
END $$;
SQL
done
if [[ "$(q -c "SELECT 1 FROM pg_roles WHERE rolname = 'ferrum'")" == 1 ]]; then
    q -c "ALTER ROLE ferrum RENAME TO skipper"
fi

for d in /etc /var/lib; do
    if [[ -d "$d/ferrum" ]]; then
        [[ ! -e "$d/skipper" ]] || die "$d/skipper bestaat al"
        mv "$d/ferrum" "$d/skipper"
    fi
done
if id ferrum &>/dev/null; then usermod --login skipper --home /var/lib/skipper ferrum; fi
if getent group ferrum >/dev/null; then groupmod --new-name skipper ferrum; fi
[[ ! -f /etc/skipper/ferrum.env ]] || mv /etc/skipper/ferrum.env /etc/skipper/skipper.env
if [[ -L /etc/skipper/runtime.env ]]; then ln -sfn /etc/skipper/skipper.env /etc/skipper/runtime.env; fi
python3 - <<'PY'
import os, re
from pathlib import Path

for p in Path("/etc/skipper").iterdir():
    if p.is_symlink() or not p.is_file() or not re.search(r"\.(env|toml)(\.|$)", p.name):
        continue
    old = text = p.read_text()
    # Alleen namen van Ferrum zelf; een gebruiker op bijvoorbeeld de MQTT-broker blijft.
    text = re.sub(r"/etc/ferrum/ferrum\.env", "/etc/skipper/skipper.env", text)
    text = re.sub(r"/(etc|var/lib)/ferrum(?![\w-])", r"/\1/skipper", text)
    text = re.sub(r"\buser=ferrum(?![\w-])", "user=skipper", text)
    text = re.sub(r"(postgres(?:ql)?://)ferrum(?=[:@])", r"\1skipper", text)
    text = re.sub(r"(dbname=|/)ferrum_(?=\w)", r"\1skipper_", text)
    text = re.sub(r"\bFERRUM_(?=\w)", "SKIPPER_", text)
    # Zonder prefix heetten de MQTT-topics ferrum/...; wie ze leest, moet ze blijven vinden.
    m = re.search(r"^\[mqtt\][^\n]*\n(?:(?!\[).*\n?)*", text, re.M)
    if m and not re.search(r"^\s*prefix\s*=", m[0], re.M):
        text = text[: m.start()] + re.sub(r"^\[mqtt\][^\n]*\n?", '[mqtt]\nprefix = "ferrum"\n', m[0], count=1) + text[m.end() :]
    if text != old:
        st = p.stat()
        new = p.with_name(p.name + ".new")
        new.touch(mode=0o600)
        new.write_text(text)
        os.chown(new, st.st_uid, st.st_gid)
        new.chmod(st.st_mode & 0o777)
        new.replace(p)
        print(f"  {p}")
PY
# Het vaste adres op het PLC-netwerk blijft; alleen het bestand heet anders.
if [[ -f /etc/netplan/60-ferrum-plc.yaml ]]; then mv /etc/netplan/60-ferrum-plc.yaml /etc/netplan/60-skipper-plc.yaml; fi
if command -v nmcli &>/dev/null && nmcli -t connection show ferrum-plc &>/dev/null; then
    nmcli connection modify ferrum-plc connection.id skipper-plc
fi

say "4. Skipper installeren en starten"
for b in skipper skipper-runtime skipper-s7 skipper-dwh skipper-sim; do
    install -m 755 "$REPO/target/release/$b" "$BIN/"
done
while read -r name enabled _; do
    [[ $name != demo-plc ]] || install -m 755 "$REPO/target/release/examples/units_demo_plc" "$BIN/skipper-demo-plc"
    install -m 644 "$REPO/deploy/skipper-$name.service" "$UNITS/"
    # Eigen aanvullingen op de service (systemctl edit).
    if [[ -d "$UNITS/ferrum-$name.service.d" && ! -e "$UNITS/skipper-$name.service.d" ]]; then
        cp -a "$UNITS/ferrum-$name.service.d" "$BACKUP/systemd/"
        mv "$UNITS/ferrum-$name.service.d" "$UNITS/skipper-$name.service.d"
        find "$UNITS/skipper-$name.service.d" -type f -exec \
            sed -i -E 's#/(etc|var/lib)/ferrum#/\1/skipper#g; s#/usr/local/bin/ferrum-#/usr/local/bin/skipper-#g; s/\bferrum-(runtime|dwh|demo-plc)\b/skipper-\1/g; s/\bFERRUM_/SKIPPER_/g' {} +
    fi
    systemctl disable -q "ferrum-$name" 2>/dev/null || true
done < "$BACKUP/services"
for f in "$UNITS"/ferrum-{runtime,dwh,demo-plc}.service; do [[ ! -f "$f" ]] || mv "$f" "$BACKUP/systemd/"; done
for f in "$BIN"/ferrum{,-runtime,-s7,-dwh,-sim,-demo-plc}; do [[ ! -f "$f" ]] || mv "$f" "$BACKUP/bin/"; done
systemctl daemon-reload
while read -r name enabled active; do
    [[ $enabled != enabled ]] || systemctl enable -q "skipper-$name"
    [[ $active != activ* ]] || systemctl restart "skipper-$name"
done < "$BACKUP/services"
sleep 5
while read -r name _ active; do
    [[ $active != activ* ]] || systemctl is-active -q "skipper-$name" \
        || die "skipper-$name start niet; kijk met: journalctl -u skipper-$name -n 50 --no-pager"
done < "$BACKUP/services"
touch "$BACKUP/klaar"

say "Klaar"
cat <<DONE
Skipper draait met alle gegevens van Ferrum. Log in de browser opnieuw in, op hetzelfde adres.
De commando's heten nu skipper, skipper-runtime, skipper-s7, enzovoort.
Een kopie van de oude instellingen en databases staat in $BACKUP.
Werkt alles, dan mag die weg:  sudo rm -r $BACKUP
DONE
