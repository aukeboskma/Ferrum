#!/usr/bin/env bash
# Ferrum laten draaien met een gesimuleerde PLC en een eerste gebruiker, zonder echte PLC.
# Draai eerst deploy/install-test-ubuntu.sh.
#
# Wat het doet (veilig om opnieuw te draaien):
#   1. Vraagt een wachtwoord voor de eerste gebruiker en schrijft /etc/ferrum/runtime.toml:
#      configuratiedatabase, HTTPS op poort 8443 en die gebruiker als engineer.
#      Een runtime.toml die al een [config_db] heeft blijft ongemoeid.
#   2. Start de gesimuleerde PLC als service (ferrum-demo-plc, alleen lokaal bereikbaar).
#   3. Zet de objecten uit het importbestand in Ferrum en deployt ze.
#   4. Start ferrum-runtime en controleert of het scherm antwoordt.
#
# Gebruik, vanuit de gekloonde repository:
#   sudo deploy/setup-demo-screen.sh <import.json> [gebruikersnaam]
#   sudo deploy/setup-demo-screen.sh --empty [gebruikersnaam]
#
# Met --empty krijg je een lege Ferrum: geen gesimuleerde PLC en geen objecten (stap 2 en 3
# vervallen). Bedoeld voor een test met een echte PLC, zie docs/test-s7-300.md.
#
# <import.json> komt van `ferrum step7 --plantmaster` (zie docs/plantmaster.md). Het PLC-adres
# in dat bestand moet 127.0.0.1:10103 zijn. De gebruikersnaam is standaard wie sudo aanroept.

set -euo pipefail

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
die() { echo "FOUT: $*" >&2; exit 1; }

case "${1:-}" in
    ""|-h|--help) sed -n '2,23p' "$0"; exit 0 ;;
esac
[[ $EUID -eq 0 ]] || die "draai dit met sudo"
EMPTY=0
if [[ "$1" == "--empty" ]]; then
    EMPTY=1
else
    JSON="$(realpath "$1")"
    [[ -f "$JSON" ]] || die "bestand $1 bestaat niet"
fi
LOGIN="${2:-${SUDO_USER:-admin}}"
[[ "$LOGIN" =~ ^[A-Za-z0-9._-]+$ ]] || die "gebruikersnaam mag alleen letters, cijfers, punt, - en _ bevatten"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
USER_NAME="${SUDO_USER:-root}"
USER_HOME="$(getent passwd "$USER_NAME" | cut -d: -f6)"
ENV=/etc/ferrum/ferrum.env
CONF=/etc/ferrum/runtime.toml
NODE=demo
[[ $EMPTY -eq 0 ]] || NODE=test
[[ -f "$ENV" && -x /usr/local/bin/ferrum-runtime ]] || die "draai eerst: sudo deploy/install-test-ubuntu.sh"
[[ $EMPTY -eq 1 ]] || grep -q '"127.0.0.1:10103"' "$JSON" \
    || die "het PLC-adres in $1 is niet 127.0.0.1:10103; dan zou Ferrum een echte PLC benaderen"

say "1. Configuratie en eerste gebruiker"
if grep -q '^\[config_db\]' "$CONF" 2>/dev/null; then
    NODE="$(sed -n '/^\[config_db\]/,/^\[[^c]/s/^node *= *"\(.*\)".*/\1/p' "$CONF" | head -1)"
    [[ -n "$NODE" ]] || die "geen node gevonden onder [config_db] in $CONF"
    echo "$CONF is al ingericht (node $NODE) en blijft zoals hij is."
else
    echo "Kies een wachtwoord voor '$LOGIN' in het Ferrum-scherm (minstens 8 tekens, je ziet niets tijdens het typen)."
    while true; do
        read -rsp "Wachtwoord: " PW; echo
        [[ ${#PW} -ge 8 ]] || { echo "Te kort."; continue; }
        read -rsp "Nog een keer: " PW2; echo
        [[ "$PW" == "$PW2" ]] && break
        echo "Niet gelijk, probeer opnieuw."
    done
    HASH="$(ferrum-runtime --hash-password="$PW")"
    unset PW PW2
    # De adressen van deze machine, zodat het zelfgemaakte certificaat erbij past.
    NAMES="$(hostname -I | tr ' ' '\n' | grep -E '^[0-9.]+$' | sed 's/.*/"&"/' | paste -sd, || true)"
    [[ ! -f "$CONF" ]] || cp -p "$CONF" "$CONF.voor-demo"
    install -m 640 -g ferrum /dev/null "$CONF"
    cat > "$CONF" <<CONFEOF
# Gemaakt door setup-demo-screen.sh. Alle opties: deploy/runtime.example.toml.
[historian]
conn = "host=127.0.0.1 user=ferrum password=\${FERRUM_DB_PASSWORD} dbname=ferrum_history"

[storage]
spool_dir = "/var/lib/ferrum/spool"

[audit]
conn = "host=127.0.0.1 user=ferrum password=\${FERRUM_DB_PASSWORD} dbname=ferrum_audit"

[config_db]
conn = "host=127.0.0.1 user=ferrum password=\${FERRUM_DB_PASSWORD} dbname=ferrum_config"
node = "$NODE"

[api]
bind = "0.0.0.0:8443"
tls = true
tls_names = [$NAMES]

[[api.user]]
name = "$LOGIN"
password_hash = "$HASH"
role = "engineer"
language = "nl"
CONFEOF
fi

if [[ $EMPTY -eq 0 ]]; then
say "2. Gesimuleerde PLC"
CARGO="$USER_HOME/.cargo/bin/cargo"
[[ -x "$CARGO" ]] || CARGO="$(sudo -u "$USER_NAME" bash -lc 'command -v cargo')"
sudo -u "$USER_NAME" bash -c "cd '$REPO' && '$CARGO' build --release -p ferrum-runtime --example plantmaster_demo_plc"
systemctl stop ferrum-demo-plc 2>/dev/null || true
install -m 755 "$REPO/target/release/examples/plantmaster_demo_plc" /usr/local/bin/ferrum-demo-plc
install -m 640 -g ferrum "$JSON" /etc/ferrum/demo-plc.json
install -m 644 "$REPO/deploy/ferrum-demo-plc.service" /etc/systemd/system/
systemctl daemon-reload
systemctl enable -q ferrum-demo-plc
systemctl restart ferrum-demo-plc

say "3. Objecten importeren en deployen"
(
    set -a; . "$ENV"; set +a
    export FERRUM_USER="$LOGIN"
    ferrum import "$JSON" --comment "Demo-PLC"
    ferrum deploy --node "$NODE" --comment "Demo-PLC"
)
fi

say "4. Ferrum starten"
systemctl enable -q ferrum-runtime
systemctl restart ferrum-runtime
for _ in $(seq 30); do
    curl -fsk --noproxy '*' -o /dev/null https://127.0.0.1:8443/login && break
    sleep 1
done
curl -fsk --noproxy '*' -o /dev/null https://127.0.0.1:8443/login \
    || die "het scherm antwoordt niet op poort 8443; kijk met: journalctl -u ferrum-runtime -n 50"

say "Klaar"
echo "Open in de browser op je eigen computer (gebruiker: $LOGIN):"
hostname -I | tr ' ' '\n' | grep -E '^[0-9.]+$' | sed 's|.*|  https://&:8443/|' || true
echo "De browser waarschuwt de eerste keer voor het zelfgemaakte certificaat; dat klopt."
