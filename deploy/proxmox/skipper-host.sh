#!/usr/bin/env bash
# What the management VM may do on this Proxmox server, and nothing else. Its key in
# /root/.ssh/authorized_keys always starts this script, whatever it asks for:
#
#   status [disks]       load, storage and errors; `disks` also asks the disks how they are
#   facts [address...]   what is needed to make a VM (skipper-vm.sh)
#   make ...             makes one VM (skipper-vm.sh); it can not change or remove one
#   updates <address>    gets Ubuntu for a new VM from the update server, whose certificate is on
#                        standard input; `updates internet` goes back
#   forget [key]         takes this script away again, and with `key` also the key
#
# Put here by the page of the management VM, see docs/beheer-pagina.md.
set -uo pipefail
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C.UTF-8
DIR=/usr/local/lib/skipper

die() { echo "FOUT: $*" >&2; exit 1; }

NODE="$(hostname -s)"
section() { # name, command...: its output, or nothing when it fails or hangs
    local name="$1"
    shift
    printf '\n== %s\n' "$name"
    timeout 20 "$@" 2>/dev/null
}
api() { pvesh get "$@" --output-format json; }
export -f api

status() {
    local day=$(($(date +%s) - 86400)) d
    d="$(mktemp -d)"
    # pvesh takes a second each time, so all at once.
    section node bash -c "api /nodes/$NODE/status" > "$d/1" &
    section resources bash -c "api /cluster/resources" > "$d/2" &
    section cluster bash -c "api /cluster/status" > "$d/3" &
    section storage bash -c "api /nodes/$NODE/storage" > "$d/4" &
    section tasks bash -c "api /nodes/$NODE/tasks --errors 1 --since $day --limit 20" > "$d/5" &
    section rrd bash -c "api /nodes/$NODE/rrddata --timeframe day --cf AVERAGE" > "$d/6" &
    section failed systemctl list-units --state=failed --no-legend --plain > "$d/7" &
    section journal journalctl -q -p err --since=-24h -n 400 -o json --output-fields=MESSAGE,SYSLOG_IDENTIFIER,_TRANSPORT > "$d/8" &
    section pools zpool list -H -o name,health > "$d/9" &
    [[ ${1:-} != disks ]] || section disks bash -c "api /nodes/$NODE/disks/list" > "$d/a" &
    wait
    printf '== about\n%s\n%s\n' "$NODE" "$(cat "$DIR/version")"
    cat "$d"/*
    rm -rf "$d"
}

forget() {
    local keys=/root/.ssh/authorized_keys rest
    if [[ ${1:-} == key ]]; then
        # In a cluster this is a link to a file that all servers share: write in it, keep the link.
        rest="$(grep -vF "$(cat "$DIR/key")" "$keys")"
        printf '%s\n' "$rest" > "$keys"
    fi
    rm -rf "$DIR"
    rm -f /usr/local/sbin/skipper-host
}

use_updates() { # changes nothing when it does not work
    if [[ $1 == internet ]]; then
        rm -f "$DIR"/updates{,.pem}
        return
    fi
    [[ $1 =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || die "geen adres"
    head -c 20000 > "$DIR/new.pem"
    curl -fsS --max-time 20 --noproxy '*' --cacert "$DIR/new.pem" "https://$1/ok" >/dev/null || die "updateserver $1 niet bereikbaar op poort 443"
    mv "$DIR/new.pem" "$DIR/updates.pem"
    echo "$1" > "$DIR/updates"
}

check_make() {
    # These end up in options of qm, where a comma starts another option.
    local ip='[0-9]{1,3}(\.[0-9]{1,3}){3}'
    [[ $# -eq 10 && $1 =~ ^[a-z][a-z0-9-]{0,30}[a-z0-9]$ && $2 =~ ^[0-9]{1,3}$ && $3 =~ ^[0-9]{3,7}$ && $4 =~ ^[0-9]{1,5}$ &&
        $5 =~ ^$ip/[0-9]{1,2}$ && $6 =~ ^$ip$ && $7 =~ ^$ip$ && $8 =~ ^[A-Za-z][A-Za-z0-9._-]*$ && $9 =~ ^vmbr[0-9A-Za-z_]+$ &&
        ${10} == skipper-fleet ]]
}

read -ra words <<< "${SSH_ORIGINAL_COMMAND:-}"
set -- "${words[@]}"
what="${1:-}"
if [[ -s $DIR/updates ]]; then
    SKIPPER_UPDATES="$(cat "$DIR/updates")" SKIPPER_UPDATES_CA="$(cat "$DIR/updates.pem")"
    export SKIPPER_UPDATES SKIPPER_UPDATES_CA
fi
shift
case "$what" in
    status) status "${1:-}" ;;
    facts)
        for a in "$@"; do [[ $a =~ ^[0-9.]+$ ]] || die "geen adres"; done
        exec bash "$DIR/skipper-vm.sh" facts "$@" ;;
    make)
        check_make "$@" || die "deze gegevens kloppen niet"
        exec bash "$DIR/skipper-vm.sh" make "$@" ;;
    updates) use_updates "${1:-}" ;;
    forget) forget "${1:-}" ;;
    *) die "dit mag de beheer-VM hier niet" ;;
esac
