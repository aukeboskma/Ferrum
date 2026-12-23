#!/bin/bash
# A domain controller (Samba) for the test `directory::tests::domain_controller`.
# Only for a throwaway machine or container: runs as root, takes ports 389 and 636, adds a
# line to /etc/hosts, and the accounts have a well-known password.
#
#   sudo apt-get install samba samba-ad-dc openssl
#   export SKIPPER_TEST_AD="$(sudo scripts/test-ad.sh)"
#   cargo test -p skipper-runtime directory::
#
# PYTHON=/usr/bin/python3.12 when /usr/bin/python3 is not the one of the system.
# To stop it: sudo pkill -F "$DIR/samba.pid"
set -euo pipefail
DIR="${1:-/tmp/skipper-test-ad}"
PW='Geheim-Pw-1'
[[ ! -e "$DIR" ]] || { echo "$DIR exists already" >&2; exit 1; }
mkdir -p "$DIR"
cd "$DIR"
grep -q ' dc1.test.lan' /etc/hosts || echo '127.0.0.1 dc1.test.lan' >> /etc/hosts
{
    openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj '/CN=Test CA' \
        -addext 'keyUsage=critical,keyCertSign' -keyout ca.key -out ca.pem
    openssl req -newkey rsa:2048 -nodes -subj '/CN=dc1.test.lan' -keyout dc.key -out dc.csr
    openssl x509 -req -in dc.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 30 -out dc.pem \
        -extfile <(printf 'subjectAltName=DNS:dc1.test.lan\nextendedKeyUsage=serverAuth\n')
    chmod 600 ./*.key
    # Ubuntu installs the Python modules of Samba for the system Python only.
    tool() { "${PYTHON:-/usr/bin/python3}" "$(command -v samba-tool)" "$@"; }
    conf=(-s "$DIR/dc/etc/smb.conf")
    tool domain provision --realm=TEST.LAN --domain=TEST --host-name=dc1 --adminpass="$PW" \
        --server-role=dc --dns-backend=NONE --targetdir="$DIR/dc" \
        --option='interfaces=127.0.0.1' --option='bind interfaces only=yes' \
        --option='server services=ldap' --option='tls enabled=yes' \
        --option="tls keyfile=$DIR/dc.key" --option="tls certfile=$DIR/dc.pem" \
        --option="tls cafile=$DIR/ca.pem"
    for u in jan.operator piet.nested karel.norole 'els engineer' uit.gezet; do
        tool user create "$u" "$PW" "${conf[@]}"
    done
    for g in SCADA-Operators SCADA-Engineers Shift-A; do tool group add "$g" "${conf[@]}"; done
    tool group addmembers Shift-A piet.nested "${conf[@]}"
    tool group addmembers SCADA-Operators 'jan.operator,uit.gezet,Shift-A,els engineer' "${conf[@]}"
    tool group addmembers SCADA-Engineers 'els engineer' "${conf[@]}"
    tool user disable uit.gezet "${conf[@]}"
    setsid samba -i -M single "${conf[@]}" < /dev/null > "$DIR/samba.log" 2>&1 &
    echo $! > samba.pid
    for _ in {1..50}; do
        (exec 3<> /dev/tcp/dc1.test.lan/636) 2> /dev/null && break
        sleep 0.2
    done
} >&2
printf '{"server":"dc1.test.lan","domain":"test.lan","ca":"%s","password":"%s"}\n' "$DIR/ca.pem" "$PW"
