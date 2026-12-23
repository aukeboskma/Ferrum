#!/usr/bin/env bash
# Redundantie testen met vier virtuele machines: een database, een machine met twee
# gesimuleerde PLC's, en twee Skipper-servers die elkaars reserve zijn (actief/stand-by).
# Stappen en tests: docs/test-redundantie.md. Niet voor productie.
#
# Gebruik, vanuit de gekloonde repository, op elke VM één keer:
#   sudo deploy/setup-redundancy-test.sh db  [--allow <netwerk>]    bijv. 192.168.1.0/24
#   sudo deploy/setup-redundancy-test.sh plc
#   sudo deploy/setup-redundancy-test.sh skipper --db <adres> --plc <adres>
#
# Daarna:
#   sudo deploy/setup-redundancy-test.sh                   bijwerken, met dezelfde keuzes
#   sudo deploy/setup-redundancy-test.sh report [minuten]  op de db-VM: omschakelingen,
#                                         onderbrekingen en dubbele waarden (standaard 15)
#
# Opties: --skip-build (niet bouwen), --no-timescale (gewone PostgreSQL)

set -euo pipefail

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
die() { echo "FOUT: $*" >&2; exit 1; }
usage() { sed -n '2,18p' "$0"; exit "$1"; }

SAVED=/etc/skipper/redundancy-test
ENV=/etc/skipper/skipper.env
CONF=/etc/skipper/runtime.toml
NODE=test
PORTS=(10103 10104)
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MODEL="$REPO/deploy/examples/redundancy-test.json"

[[ "${1:-}" != -h && "${1:-}" != --help ]] || usage 0
[[ $EUID -eq 0 ]] || die "draai dit met sudo"
ROLE="" DB="" PLC="" ALLOW="" MINUTES=15
# shellcheck disable=SC1090
[[ ! -f "$SAVED" ]] || . "$SAVED"
SAVED_ROLE="$ROLE"
if [[ $# -gt 0 && "$1" != --* ]]; then ROLE="$1"; shift; fi
if [[ "$ROLE" == report && $# -gt 0 ]]; then MINUTES="$1"; shift; fi
INSTALL=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --db|--plc|--allow)
            [[ $# -ge 2 ]] || die "$1 heeft een adres nodig"
            case "$1" in --db) DB="$2" ;; --plc) PLC="$2" ;; --allow) ALLOW="$2" ;; esac
            shift 2 ;;
        --skip-build|--no-timescale) INSTALL+=("$1"); shift ;;
        *) echo "Onbekende optie: $1" >&2; usage 2 ;;
    esac
done
address='^[A-Za-z0-9.-]+$'
[[ -z "$DB" || "$DB" =~ $address ]] || die "geen geldig adres: $DB"
[[ -z "$PLC" || "$PLC" =~ $address ]] || die "geen geldig adres: $PLC"
[[ -z "$ALLOW" || "$ALLOW" =~ ^[0-9.]+/[0-9]+$ ]] || die "geen geldig netwerk: $ALLOW"
[[ "$MINUTES" =~ ^[0-9]+$ ]] || die "geef een aantal minuten"
[[ "$ROLE" == report || -z "$SAVED_ROLE" || "$ROLE" == "$SAVED_ROLE" ]] \
    || die "deze VM is al ingericht als '$SAVED_ROLE'; gebruik voor '$ROLE' een andere VM"
if [[ -z "$SAVED_ROLE" && "$ROLE" != report ]] && grep -q '^\[config_db\]' "$CONF" 2>/dev/null; then
    die "op deze machine draait al een Skipper; gebruik een nieuwe VM"
fi

my_address() { ip -4 route get 1.1.1.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p' | head -1 || true; }
save_role() {
    mkdir -p /etc/skipper
    printf 'ROLE=%s\nDB=%s\nPLC=%s\nALLOW=%s\n' "$ROLE" "$DB" "$PLC" "$ALLOW" > "$SAVED"
}

role_db() {
    if [[ -z "$ALLOW" ]]; then
        local dev
        dev="$(ip -4 route show default | sed -n 's/.* dev \([^ ]*\).*/\1/p' | head -1)"
        ALLOW="$(ip -4 route show dev "${dev:-none}" scope link 2>/dev/null | sed -n 's|^\([0-9.]*/[0-9]*\) .*|\1|p' | head -1 || true)"
        [[ -n "$ALLOW" ]] || die "kan het netwerk niet bepalen; geef het op met --allow 192.168.1.0/24"
    fi
    # Deze VM draait geen Skipper, alleen de databases.
    "$REPO/deploy/install-test-ubuntu.sh" --skip-build ${INSTALL[@]+"${INSTALL[@]}"}
    say "Database openzetten voor $ALLOW"
    local dir hba
    dir="$(dirname "$(sudo -u postgres psql -qAt -c 'SHOW config_file')")"
    hba="$(sudo -u postgres psql -qAt -c 'SHOW hba_file')"
    echo "listen_addresses = '*'" > "$dir/conf.d/skipper-test.conf"
    sed -i '/# skipper-redundantietest$/d' "$hba"
    echo "host all skipper $ALLOW scram-sha-256 # skipper-redundantietest" >> "$hba"
    systemctl restart postgresql
    save_role
    # shellcheck disable=SC1090
    . "$ENV"
    say "Klaar"
    echo "Adres van de database:  $(my_address)"
    echo "Databasewachtwoord:     $SKIPPER_DB_PASSWORD"
    echo "Je hebt beide nodig op skipper-a en skipper-b."
}

role_plc() {
    "$REPO/deploy/install-test-ubuntu.sh" --no-db ${INSTALL[@]+"${INSTALL[@]}"}
    say "Gesimuleerde PLC's"
    local bin="$REPO/target/release/examples/units_demo_plc" user home cargo port
    if [[ ! " ${INSTALL[*]-} " == *" --skip-build "* ]]; then
        user="${SUDO_USER:-root}"
        home="$(getent passwd "$user" | cut -d: -f6)"
        cargo="$home/.cargo/bin/cargo"
        [[ -x "$cargo" ]] || cargo="$(sudo -u "$user" bash -lc 'command -v cargo')"
        sudo -u "$user" bash -c "cd '$REPO' && '$cargo' build --release -p skipper-runtime --example units_demo_plc"
    fi
    install -m 755 "$bin" /usr/local/bin/skipper-demo-plc
    install -m 640 -g skipper "$MODEL" /etc/skipper/test-plc.json
    install -m 644 "$REPO/deploy/skipper-test-plc@.service" /etc/systemd/system/
    systemctl daemon-reload
    for port in "${PORTS[@]}"; do
        systemctl enable -q "skipper-test-plc@$port"
        systemctl restart "skipper-test-plc@$port"
    done
    sleep 1
    for port in "${PORTS[@]}"; do
        systemctl is-active -q "skipper-test-plc@$port" \
            || die "PLC op poort $port start niet; kijk met: journalctl -u skipper-test-plc@$port -n 20"
    done
    save_role
    say "Klaar"
    echo "Adres van de PLC's:  $(my_address)  (poorten ${PORTS[*]})"
}

role_skipper() {
    [[ -n "$DB" && -n "$PLC" ]] || die "geef de adressen op: skipper --db <adres> --plc <adres>"
    local port login hash names pw pw2
    for port in "${PORTS[@]}"; do
        timeout 3 bash -c "</dev/tcp/$PLC/$port" 2>/dev/null || die "geen gesimuleerde PLC op $PLC poort $port; is de plc-VM klaar?"
    done
    timeout 3 bash -c "</dev/tcp/$DB/5432" 2>/dev/null || die "geen database op $DB; is de db-VM klaar?"
    if [[ ! -f "$ENV" ]]; then
        read -rsp "Databasewachtwoord (staat op de db-VM, je ziet niets tijdens het typen): " SKIPPER_DB_PASSWORD; echo
        [[ "$SKIPPER_DB_PASSWORD" =~ ^[A-Za-z0-9]+$ ]] || die "dat is geen geldig databasewachtwoord"
        export SKIPPER_DB_PASSWORD
    fi
    "$REPO/deploy/install-test-ubuntu.sh" --db-host "$DB" ${INSTALL[@]+"${INSTALL[@]}"}
    # Naam van deze server in de audit trail.
    echo "HOSTNAME=$(hostname)" >> "$ENV"
    # shellcheck disable=SC1090
    set -a; . "$ENV"; set +a
    if ! PGCONNECT_TIMEOUT=5 psql "$SKIPPER_CONFIG_DB" -qAt -c 'SELECT 1' >/dev/null; then
        rm -f "$ENV"
        die "inloggen op de database lukt niet; start opnieuw en controleer het wachtwoord"
    fi
    if ! grep -q '^\[config_db\]' "$CONF"; then
        say "Eerste gebruiker"
        login="${SUDO_USER:-admin}"
        [[ "$login" =~ ^[A-Za-z0-9._-]+$ ]] || login=admin
        echo "Kies een wachtwoord voor '$login' in het Skipper-scherm (minstens 8 tekens)."
        echo "Neem op skipper-a en skipper-b hetzelfde."
        while true; do
            read -rsp "Wachtwoord: " pw || die "geen wachtwoord"; echo
            [[ ${#pw} -ge 8 ]] || { echo "Te kort."; continue; }
            read -rsp "Nog een keer: " pw2 || die "geen wachtwoord"; echo
            [[ "$pw" == "$pw2" ]] && break
            echo "Niet gelijk, probeer opnieuw."
        done
        hash="$(skipper-runtime --hash-password="$pw")"
        names="$(hostname -I | tr ' ' '\n' | grep -E '^[0-9.]+$' | sed 's/.*/"&"/' | paste -sd, || true)"
        install -m 640 -g skipper /dev/null "$CONF"
        cat > "$CONF" <<CONFEOF
# Gemaakt door setup-redundancy-test.sh. Alle opties: deploy/runtime.example.toml.
[historian]
conn = "host=$DB user=skipper password=\${SKIPPER_DB_PASSWORD} dbname=skipper_history"

[storage]
spool_dir = "/var/lib/skipper/spool"

[audit]
conn = "host=$DB user=skipper password=\${SKIPPER_DB_PASSWORD} dbname=skipper_audit"

[config_db]
conn = "host=$DB user=skipper password=\${SKIPPER_DB_PASSWORD} dbname=skipper_config"
node = "$NODE"

# Beide servers dezelfde group, elk een eigen node_id.
[redundancy]
group = "$NODE"
node_id = "$(hostname)"
ttl_ms = 3000

[api]
bind = "0.0.0.0:8443"
tls = true
tls_names = [$names]

[[api.user]]
name = "$login"
password_hash = "$hash"
role = "engineer"
language = "nl"
CONFEOF
    fi
    save_role
    say "Objecten"
    export SKIPPER_USER="${SUDO_USER:-root}"
    if skipper export | python3 -c 'import json, sys; sys.exit(0 if json.load(sys.stdin)["instances"] else 1)'; then
        echo "Er staan al objecten in de database; die blijven zoals ze zijn."
    else
        local model
        model="$(mktemp --suffix=.json)"
        sed "s/127\.0\.0\.1:/$PLC:/" "$MODEL" > "$model"
        skipper import "$model" --comment "Redundantietest"
        skipper deploy --node "$NODE" --comment "Redundantietest"
        rm -f "$model"
    fi
    say "Skipper starten"
    systemctl enable -q skipper-runtime
    systemctl restart skipper-runtime
    for _ in $(seq 30); do
        curl -fsk --noproxy '*' -o /dev/null https://127.0.0.1:8443/login && break
        sleep 1
    done
    curl -fsk --noproxy '*' -o /dev/null https://127.0.0.1:8443/login \
        || die "het scherm antwoordt niet; kijk met: journalctl -u skipper-runtime -n 50"
    say "Klaar"
    echo "Open in de browser:  https://$(my_address):8443/"
}

role_report() {
    [[ "$SAVED_ROLE" == db ]] || die "draai dit op de db-VM"
    q() { sudo -u postgres psql -v ON_ERROR_STOP=1 -v min="$MINUTES" -q -P footer=off "$@"; }
    say "Omschakelingen in de laatste $MINUTES minuten"
    q -d skipper_audit <<'SQL'
SELECT to_char(ts, 'HH24:MI:SS.MS') AS tijd, station AS server, action AS gebeurtenis
  FROM audit_event
 WHERE action IN ('became_active', 'became_standby', 'service_start', 'service_stop')
   AND ts > now() - make_interval(mins => :min)
 ORDER BY ts;
SQL
    say "Per PLC: langste onderbreking en dubbele waarden"
    # Elke tank heeft een teller die elke halve seconde ophoogt. Tijd tussen twee goede
    # waarden = onderbreking; dezelfde stand twee keer = twee servers lazen tegelijk.
    q -d skipper_history <<'SQL'
WITH s AS (
    SELECT t.name, s.ts, s.value_num AS v,
           lag(s.ts) OVER w AS vorige
      FROM sample s JOIN tag t ON t.id = s.tag_id
     WHERE t.name IN ('TA100100.Counter', 'TA200100.Counter') AND s.quality = 0
       AND s.ts > now() - make_interval(mins => :min)
    WINDOW w AS (PARTITION BY t.name ORDER BY s.ts)
), gat AS (
    SELECT DISTINCT ON (name) name, vorige, ts - vorige AS duur
      FROM s WHERE vorige IS NOT NULL ORDER BY name, ts - vorige DESC
), dubbel AS (
    SELECT name, count(*) - count(DISTINCT v) AS n, count(*) AS totaal,
           max(ts) AS laatste FROM s GROUP BY name
)
SELECT CASE d.name WHEN 'TA100100.Counter' THEN 'PLC1' ELSE 'PLC2' END AS plc,
       d.totaal AS waarden,
       round(extract(epoch FROM g.duur)::numeric, 1) AS "langste onderbreking (s)",
       to_char(g.vorige, 'HH24:MI:SS') AS "vanaf",
       d.n AS dubbel,
       round(extract(epoch FROM now() - d.laatste)::numeric, 1) AS "laatste waarde (s geleden)"
  FROM dubbel d LEFT JOIN gat g USING (name) ORDER BY 1;
SQL
}

case "$ROLE" in
    db) role_db ;;
    plc) role_plc ;;
    skipper) role_skipper ;;
    report) role_report ;;
    *) usage 2 ;;
esac
