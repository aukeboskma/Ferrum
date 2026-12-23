#!/usr/bin/env bash
# Zet de instellingen van PostgreSQL die tellen bij veel schrijven (de historie).
#
#   sudo deploy/tune-postgres.sh            instellen; herstart PostgreSQL alleen als dat nodig is
#   sudo deploy/tune-postgres.sh --dry-run  alleen laten zien wat er zou veranderen
#
# Waarom: standaard mag PostgreSQL 1 GB aan wijzigingen bewaren voor het alles naar de
# tabellen schrijft. Bij 100.000 waarden per seconde is dat elke paar seconden vol, en
# daarna schrijft het van elke pagina weer een volledige kopie. De schijf wordt dan de rem.
# Een hogere waarde die iemand zelf heeft gezet, blijft staan. Zie docs/performance.md.
set -euo pipefail

DRY=0
[[ "${1:-}" == "--dry-run" ]] && DRY=1
[[ $EUID -eq 0 ]] || { echo "Start dit script met sudo." >&2; exit 1; }

q() { (cd / && runuser -u postgres -- psql -v ON_ERROR_STOP=1 -qAt "$@"); }

# Een instelling in haar eigen eenheid (MB, kB, s), als getal.
size_mb() { q -c "SELECT pg_size_bytes(current_setting('$1')) / 1048576"; }

set_to() { # naam waarde
    if [[ "$(q -c "SELECT current_setting('$1')")" == "$2" ]]; then return; fi
    echo "  $1: $(q -c "SELECT current_setting('$1')") -> $2"
    if [[ $DRY -eq 0 ]]; then q -c "ALTER SYSTEM SET $1 = '$2'"; fi
}

DATA="$(q -c 'SHOW data_directory')"
DISK_MB="$(df -Pm "$DATA" | awk 'NR == 2 { print $2 }')"
RAM_MB="$(awk '/^MemTotal/ { print int($2 / 1024) }' /proc/meminfo)"

echo "PostgreSQL instellen (schijf $((DISK_MB / 1024)) GB, geheugen $((RAM_MB / 1024)) GB)"

# Een tiende van de schijf, hooguit 16 GB.
WAL=$((DISK_MB / 10))
[[ $WAL -gt 16384 ]] && WAL=16384
if [[ $WAL -gt $(size_mb max_wal_size) ]]; then set_to max_wal_size "${WAL}MB"; fi

if [[ $(q -c "SELECT setting::int FROM pg_settings WHERE name = 'checkpoint_timeout'") -lt 900 ]]; then
    set_to checkpoint_timeout 15min
fi

if [[ "$(q -c 'SHOW wal_compression')" == off ]]; then
    # lz4 is sneller, maar zit niet in elke bouw van PostgreSQL.
    if [[ "$(q -c "SELECT 'lz4' = ANY(enumvals) FROM pg_settings WHERE name = 'wal_compression'")" == t ]]; then
        set_to wal_compression lz4
    else
        set_to wal_compression on
    fi
fi

# Alleen als niemand (ook timescaledb-tune niet) het geheugen al heeft ingesteld.
if [[ $(size_mb shared_buffers) -le 128 && $((RAM_MB / 4)) -gt 128 ]]; then
    set_to shared_buffers "$((RAM_MB / 4))MB"
fi
if [[ $(size_mb wal_buffers) -lt 64 ]]; then set_to wal_buffers 64MB; fi

if [[ $DRY -eq 1 ]]; then exit 0; fi
q -c 'SELECT pg_reload_conf()' >/dev/null
sleep 1
if [[ "$(q -c 'SELECT count(*) FROM pg_settings WHERE pending_restart')" != 0 ]]; then
    echo "  PostgreSQL herstarten"
    systemctl restart postgresql
fi
echo "Klaar."
