#!/usr/bin/env bash
# Ferrum testmachine inrichten op een kale Ubuntu 24.04 of 26.04.
#
# Wat het doet (elke stap is veilig om opnieuw te draaien):
#   1. Pakketten: PostgreSQL (de versie van Ubuntu zelf), TimescaleDB als dat er voor deze
#      Ubuntu is, Python 3, bouwgereedschap.
#   2. Databasegebruiker `ferrum` met een willekeurig wachtwoord en de databases
#      ferrum_history, ferrum_audit, ferrum_config en ferrum_dwh.
#      Verbindingen staan daarna in /etc/ferrum/ferrum.env (alleen leesbaar voor root en ferrum).
#   3. Rust (van Ubuntu, of rustup als die te oud is) voor de gebruiker die sudo aanroept, en Ferrum bouwen uit deze map.
#      Binaries naar /usr/local/bin, systemd-units naar /etc/systemd/system (niet gestart).
#   4. Optioneel: een tweede netwerkkaart met een vast adres voor het PLC-testnetwerk
#      (geen gateway, dus geen route van het PLC-netwerk naar buiten).
#   5. Optioneel: Claude Code, zodat Claude via Remote Control op deze machine kan testen.
#   6. Optioneel: demo: 72 uur gesimuleerde zuivelfabriek in de historian en het datawarehouse.
#
# Gebruik, vanuit de gekloonde repository:
#   sudo deploy/install-test-ubuntu.sh [opties]
#
# Opties:
#   --plc-nic <naam>      netwerkkaart voor het PLC-netwerk, bijv. enp2s0 (zie `ip link`)
#   --plc-ip <adres/net>  vast adres op die kaart, bijv. 192.168.0.100/24
#   --with-claude         Claude Code installeren voor de aanroepende gebruiker
#   --demo                na de installatie de simulator en het datawarehouse vullen
#   --no-timescale        alleen gewone PostgreSQL (Ferrum werkt dan ook, zonder compressie)
#   --skip-build          niet (opnieuw) bouwen
#   --db-host <adres>     de databases staan op een andere machine; geen PostgreSQL hier.
#                         Het wachtwoord komt uit FERRUM_DB_PASSWORD of /etc/ferrum/ferrum.env
#   --no-db               helemaal geen database (machine met alleen gesimuleerde PLC's)

set -euo pipefail

PLC_NIC=""
PLC_IP=""
WITH_CLAUDE=0
DEMO=0
TIMESCALE=1
BUILD=1
DB=local
DB_HOST=127.0.0.1
while [[ $# -gt 0 ]]; do
    case "$1" in
        --plc-nic) PLC_NIC="$2"; shift 2 ;;
        --plc-ip) PLC_IP="$2"; shift 2 ;;
        --with-claude) WITH_CLAUDE=1; shift ;;
        --demo) DEMO=1; shift ;;
        --no-timescale) TIMESCALE=0; shift ;;
        --skip-build) BUILD=0; shift ;;
        --db-host) DB=remote; DB_HOST="$2"; shift 2 ;;
        --no-db) DB=none; shift ;;
        -h|--help) sed -n '2,32p' "$0"; exit 0 ;;
        *) echo "Onbekende optie: $1" >&2; exit 2 ;;
    esac
done

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
die() { echo "FOUT: $*" >&2; exit 1; }

[[ $EUID -eq 0 ]] || die "draai dit met sudo"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[[ -f "$REPO/Cargo.toml" ]] || die "start het script vanuit de Ferrum-repository"
USER_NAME="${SUDO_USER:-root}"
USER_HOME="$(getent passwd "$USER_NAME" | cut -d: -f6)"
. /etc/os-release
case "${VERSION_ID:-}" in
    24.04|26.04) ;;
    *) echo "Let op: gemaakt voor Ubuntu 24.04 en 26.04, dit is ${PRETTY_NAME:-onbekend}." ;;
esac
if [[ -n "$PLC_NIC" && -z "$PLC_IP" ]] || [[ -z "$PLC_NIC" && -n "$PLC_IP" ]]; then
    die "--plc-nic en --plc-ip horen bij elkaar"
fi
[[ $DEMO -eq 0 || $DB == local ]] || die "--demo werkt alleen met de databases op deze machine"

say "1. Pakketten"
export DEBIAN_FRONTEND=noninteractive
apt-get update -q
apt-get install -y -q build-essential pkg-config git curl ca-certificates gnupg lsb-release \
    postgresql-client python3
if [[ $DB == local ]]; then
apt-get install -y -q postgresql
# Het pakket `postgresql` haalt de versie van deze Ubuntu binnen (24.04: 16, 26.04: 18).
PG="$(dpkg-query -W -f='${Depends}' postgresql | grep -oE 'postgresql-[0-9]+' | head -1 | cut -d- -f2)"
[[ -n "$PG" ]] || die "kan de PostgreSQL-versie niet bepalen"
TS_LIST=/etc/apt/sources.list.d/timescaledb.list
if [[ $TIMESCALE -eq 1 ]]; then
    TS_CODENAME="$(lsb_release -c -s)"
    TS_REPO=https://packagecloud.io/timescale/timescaledb
    if [[ ! -s /etc/apt/trusted.gpg.d/timescaledb.gpg || ! -f "$TS_LIST" ]]; then
        # Niet elke Ubuntu-versie heeft (al) pakketten; Ferrum werkt ook met gewone PostgreSQL.
        # Eerst de sleutel, dan pas de bron: zo blijft er nooit een bron zonder sleutel achter.
        if curl -fsSL -o /dev/null "$TS_REPO/ubuntu/dists/$TS_CODENAME/Release" \
            && curl -fsSL "$TS_REPO/gpgkey" -o /tmp/timescaledb.key; then
            gpg --dearmor --yes -o /etc/apt/trusted.gpg.d/timescaledb.gpg /tmp/timescaledb.key
            rm -f /tmp/timescaledb.key
            echo "deb $TS_REPO/ubuntu/ $TS_CODENAME main" > "$TS_LIST"
            apt-get update -q || { rm -f "$TS_LIST"; apt-get update -q; }
        fi
    fi
    if [[ -f "$TS_LIST" ]] && apt-get install -y -q "timescaledb-2-postgresql-$PG" timescaledb-tools; then
        timescaledb-tune --quiet --yes --pg-config="/usr/lib/postgresql/$PG/bin/pg_config" >/dev/null
    else
        echo "Geen TimescaleDB voor deze Ubuntu met PostgreSQL $PG: verder met gewone PostgreSQL (zonder compressie)."
        TIMESCALE=0
    fi
fi
systemctl enable -q postgresql
systemctl restart postgresql
"$REPO/deploy/tune-postgres.sh" || echo "Let op: PostgreSQL houdt zijn eigen instellingen; veel waarden opslaan gaat dan trager."
fi

say "2. Databases"
id ferrum &>/dev/null || useradd --system --home /var/lib/ferrum --create-home --shell /usr/sbin/nologin ferrum
mkdir -p /etc/ferrum
ENV=/etc/ferrum/ferrum.env
if [[ -f "$ENV" ]]; then
    # shellcheck disable=SC1090
    . "$ENV"
elif [[ $DB == remote ]]; then
    [[ -n "${FERRUM_DB_PASSWORD:-}" ]] || die "zet het databasewachtwoord in FERRUM_DB_PASSWORD"
else
    FERRUM_DB_PASSWORD="$(head -c 24 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 24)"
fi
if [[ $DB == local ]]; then
q() { sudo -u postgres psql -v ON_ERROR_STOP=1 -qAt "$@"; }
if [[ "$(q -c "SELECT 1 FROM pg_roles WHERE rolname = 'ferrum'")" != "1" ]]; then
    q -c "CREATE ROLE ferrum LOGIN PASSWORD '$FERRUM_DB_PASSWORD'"
else
    q -c "ALTER ROLE ferrum PASSWORD '$FERRUM_DB_PASSWORD'"
fi
# Nodig om in het scherm omgevingen te maken; elke omgeving krijgt eigen databases.
q -c "ALTER ROLE ferrum CREATEDB"
for db in ferrum_history ferrum_audit ferrum_config ferrum_dwh ferrum_test; do
    [[ "$(q -c "SELECT 1 FROM pg_database WHERE datname = '$db'")" == "1" ]] || q -c "CREATE DATABASE $db OWNER ferrum"
    if [[ $TIMESCALE -eq 1 ]]; then
        q -d "$db" -c "CREATE EXTENSION IF NOT EXISTS timescaledb" >/dev/null
    fi
done
fi
if [[ $DB != none ]]; then
conn() { echo "host=$DB_HOST user=ferrum password=$FERRUM_DB_PASSWORD dbname=$1"; }
cat > "$ENV" <<ENVEOF
# Gemaakt door install-test-ubuntu.sh. Bevat het databasewachtwoord: niet delen.
FERRUM_DB_PASSWORD=$FERRUM_DB_PASSWORD
FERRUM_HISTORY_DB="$(conn ferrum_history)"
FERRUM_AUDIT_DB="$(conn ferrum_audit)"
FERRUM_CONFIG_DB="$(conn ferrum_config)"
FERRUM_DWH_DB="$(conn ferrum_dwh)"
FERRUM_TEST_PG="$(conn ferrum_test)"
ENVEOF
chown root:ferrum "$ENV"
chmod 640 "$ENV"
fi
# De aanroepende gebruiker mag het bestand lezen (voor testen en voor Claude via Remote Control).
if [[ "$USER_NAME" != "root" ]]; then
    usermod -aG ferrum "$USER_NAME"
fi

say "3. Rust en Ferrum bouwen"
if [[ $BUILD -eq 1 ]]; then
    # Compileren vraagt ongeveer 4 GB werkgeheugen; vul een kleine machine aan met swap.
    MEM_MB="$(awk '/^(MemTotal|SwapTotal):/ { kb += $2 } END { print int(kb / 1024) }' /proc/meminfo)"
    if [[ $MEM_MB -lt 5500 && ! -e /swapfile ]]; then
        echo "Weinig werkgeheugen ($MEM_MB MB): 4 GB swap toevoegen in /swapfile."
        fallocate -l 4G /swapfile
        chmod 600 /swapfile
        mkswap /swapfile >/dev/null
        swapon /swapfile
        grep -q '^/swapfile ' /etc/fstab || echo '/swapfile none swap sw 0 0' >> /etc/fstab
    fi
    # Ferrum vraagt minstens deze Rust-versie (rust-version in Cargo.toml).
    MSRV="$(sed -n 's/^rust-version = "\(.*\)"/\1/p' "$REPO/Cargo.toml")"
    find_cargo() {
        if [[ -x "$USER_HOME/.cargo/bin/cargo" ]]; then echo "$USER_HOME/.cargo/bin/cargo"
        else sudo -u "$USER_NAME" bash -lc 'command -v cargo'; fi
    }
    if ! find_cargo >/dev/null; then
        APT_RUST="$(apt-cache policy cargo | sed -n 's/^ *Candidate: //p')"
        if dpkg --compare-versions "${APT_RUST:-0}" ge "$MSRV"; then
            apt-get install -y -q cargo rustc
        else
            sudo -u "$USER_NAME" bash -c 'curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal'
        fi
    fi
    CARGO="$(find_cargo)"
    sudo -u "$USER_NAME" bash -c "cd '$REPO' && '$CARGO' build --release --workspace"
    for b in ferrum ferrum-runtime ferrum-s7 ferrum-dwh ferrum-sim; do
        [[ -x "$REPO/target/release/$b" ]] && install -m 755 "$REPO/target/release/$b" /usr/local/bin/
    done
fi
install -m 644 "$REPO/deploy/ferrum-runtime.service" /etc/systemd/system/
install -m 644 "$REPO/deploy/ferrum-dwh.service" /etc/systemd/system/
[[ -f /etc/ferrum/runtime.toml ]] || install -m 640 -g ferrum "$REPO/deploy/runtime.example.toml" /etc/ferrum/runtime.toml
ln -sf "$ENV" /etc/ferrum/runtime.env
systemctl daemon-reload

say "4. PLC-netwerk"
if [[ -n "$PLC_NIC" ]]; then
    [[ -e "/sys/class/net/$PLC_NIC" ]] || die "netwerkkaart $PLC_NIC bestaat niet (zie: ip link)"
    if command -v nmcli &>/dev/null && nmcli -t general status &>/dev/null; then
        # Ubuntu Desktop: NetworkManager beheert de kaarten.
        nmcli connection delete ferrum-plc &>/dev/null || true
        nmcli connection add type ethernet con-name ferrum-plc ifname "$PLC_NIC" \
            ipv4.method manual ipv4.addresses "$PLC_IP" ipv4.never-default yes \
            ipv6.method disabled connection.autoconnect yes >/dev/null
        nmcli connection up ferrum-plc >/dev/null || echo "Let op: kabel aangesloten op $PLC_NIC?"
    else
        # Ubuntu Server: netplan met systemd-networkd.
        mkdir -p /etc/netplan
        cat > /etc/netplan/60-ferrum-plc.yaml <<NETEOF
# PLC-testnetwerk voor Ferrum: vast adres, geen gateway en geen DNS.
network:
  version: 2
  ethernets:
    $PLC_NIC:
      dhcp4: false
      dhcp6: false
      addresses: [$PLC_IP]
NETEOF
        chmod 600 /etc/netplan/60-ferrum-plc.yaml
        netplan apply
    fi
    echo "$PLC_NIC heeft nu $PLC_IP. Test de PLC met: ferrum-s7 --host <ip-van-de-CP> --rack 0 --slot 2 info"
else
    echo "Overgeslagen (gebruik --plc-nic en --plc-ip)."
fi

say "5. Claude Code"
if [[ $WITH_CLAUDE -eq 1 ]]; then
    sudo -u "$USER_NAME" bash -c 'curl -fsSL https://claude.ai/install.sh | bash'
    echo "Log daarna als $USER_NAME in en start in de repository:  cd $REPO && claude remote-control"
else
    echo "Overgeslagen (gebruik --with-claude)."
fi

if [[ $DEMO -eq 1 ]]; then
    say "6. Demo: 72 uur zuivelfabriek"
    set -a; . "$ENV"; set +a
    FROM="$(date -u -d '73 hours ago' +%Y-%m-%dT%H:00:00Z)"
    sudo -u ferrum --preserve-env=FERRUM_HISTORY_DB,FERRUM_DWH_DB ferrum-sim --from "$FROM" --hours 72 --extra-tags 2000
    sudo -u ferrum --preserve-env=FERRUM_HISTORY_DB,FERRUM_DWH_DB ferrum-dwh once --max-hours 0 >/dev/null
    ferrum-sim --history x --list-tags --extra-tags 2000 \
        | sudo -u ferrum --preserve-env=FERRUM_HISTORY_DB,FERRUM_DWH_DB ferrum-dwh kinds -
    sudo -u ferrum --preserve-env=FERRUM_HISTORY_DB,FERRUM_DWH_DB ferrum-dwh kind '%.TT.PV' analog --minute
    sudo -u ferrum --preserve-env=FERRUM_HISTORY_DB,FERRUM_DWH_DB ferrum-dwh once --max-hours 200 | tail -1
    sudo -u ferrum --preserve-env=FERRUM_HISTORY_DB,FERRUM_DWH_DB ferrum-dwh status
    echo
    echo "Bekijk bijvoorbeeld:  sudo -u postgres psql ferrum_dwh -c 'SELECT * FROM rpt.batch ORDER BY start_ts LIMIT 20'"
fi

say "Klaar"
cat <<DONE
Databaseverbindingen:   /etc/ferrum/ferrum.env  (log opnieuw in voor de groep ferrum)
Runtime-configuratie:   /etc/ferrum/runtime.toml  (PLC-adres invullen, daarna:
                        sudo systemctl enable --now ferrum-runtime)
Demo-PLC en scherm:     sudo deploy/setup-demo-screen.sh <plc.json>  (zie docs/installatie-ubuntu.md)
Datawarehouse laden:    sudo systemctl enable --now ferrum-dwh
Tests met database:     set -a; . /etc/ferrum/ferrum.env; set +a; cargo test --workspace
DONE
