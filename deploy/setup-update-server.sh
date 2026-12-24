#!/usr/bin/env bash
# Maakt van een kale Ubuntu 24.04 de updateserver: de enige VM met internet. De andere VM's halen
# hier Ubuntu-updates, TimescaleDB, Rust en Skipper. Zie docs/updateserver.md.
# Draai het opnieuw na `git pull` om de updateserver zelf bij te werken.
#
# Gebruik, vanuit de gekloonde repository:  sudo deploy/setup-update-server.sh [adres]
set -euo pipefail

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
die() { echo "FOUT: $*" >&2; exit 1; }
[[ $EUID -eq 0 ]] || die "draai dit met sudo"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
USER_NAME="${SUDO_USER:-root}"
USER_HOME="$(getent passwd "$USER_NAME" | cut -d: -f6)"
ETC=/etc/skipper-update-server
DIR=/var/lib/skipper-update-server
[[ ! -e /etc/skipper && ! -e /etc/skipper-fleet ]] || die "op deze VM draait al een Skipper; neem een aparte VM voor de updateserver"
[[ ! -e /etc/skipper-updates ]] || die "deze VM haalt zijn updates zelf bij een updateserver; neem een VM met internet"

ADDRESS="${1:-$(cat "$ETC/address" 2>/dev/null || ip -4 route get 192.0.2.1 | sed -n 's/.* src \([0-9.]*\).*/\1/p')}"
[[ $ADDRESS =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}$ ]] || die "geen geldig adres: '$ADDRESS'; geef het adres van deze VM mee"

say "1. Pakketten"
export DEBIAN_FRONTEND=noninteractive
# A new Ubuntu may be fetching its own updates, and the timeout does not cover that lock.
for ((try = 1; ; try++)); do
    apt-get -q -y -o DPkg::Lock::Timeout=300 update && break
    ((try < 12)) || die "apt-get update lukt niet; heeft deze VM internet?"
    sleep 10
done
apt-get -q -y -o DPkg::Lock::Timeout=300 install nginx-light git openssl curl ca-certificates openssh-client unattended-upgrades

say "2. Certificaat"
install -d -m 755 "$ETC"
# Made once: the VMs trust exactly this one. The authority can only vouch for this address, and
# its key is thrown away, so nobody can sign anything else with it.
if [[ ! -f $ETC/server.pem || "$(cat "$ETC/address" 2>/dev/null)" != "$ADDRESS" ]]; then
    [[ ! -f $ETC/server.pem ]] || echo "Ander adres: koppel de beheer-VM hierna opnieuw."
    T="$(mktemp -d)"
    trap 'rm -rf "$T"' EXIT
    # A clock that is behind must accept it too.
    START="$(date -u -d '7 days ago' +%Y%m%d%H%M%SZ)" END="$(date -u -d '30 years' +%Y%m%d%H%M%SZ)"
    cat > "$T/ca.cnf" <<CNF
[ca]
default_ca=c
[c]
database=$T/index
new_certs_dir=$T
rand_serial=yes
default_md=sha256
policy=p
unique_subject=no
[p]
commonName=supplied
[ca_ext]
basicConstraints=critical,CA:true,pathlen:0
keyUsage=critical,keyCertSign
subjectKeyIdentifier=hash
nameConstraints=critical,permitted;IP:$ADDRESS/255.255.255.255
[server_ext]
basicConstraints=critical,CA:false
keyUsage=critical,digitalSignature
extendedKeyUsage=serverAuth
authorityKeyIdentifier=keyid
subjectAltName=IP:$ADDRESS
CNF
    touch "$T/index"
    for k in ca server; do (umask 077 && openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$T/$k.key" 2>/dev/null); done
    openssl req -new -key "$T/ca.key" -subj "/CN=Skipper updateserver" -out "$T/ca.csr"
    openssl req -new -key "$T/server.key" -subj "/CN=$ADDRESS" -out "$T/server.csr"
    sign() { openssl ca -batch -notext -config "$T/ca.cnf" -startdate "$START" -enddate "$END" "$@" 2>"$T/log" || { cat "$T/log" >&2; exit 1; }; }
    sign -selfsign -keyfile "$T/ca.key" -extensions ca_ext -in "$T/ca.csr" -out "$T/ca.pem"
    sign -cert "$T/ca.pem" -keyfile "$T/ca.key" -extensions server_ext -in "$T/server.csr" -out "$T/server.pem"
    install -m 600 "$T/server.key" "$ETC/server.key"
    install -m 644 "$T/ca.pem" "$ETC/ca.pem"
    install -m 644 "$T/server.pem" "$ETC/server.pem"
    echo "$ADDRESS" > "$ETC/address"
fi

say "3. Skipper ophalen van GitHub"
getent passwd skipper-mirror >/dev/null || useradd --system --home-dir "$DIR" --shell /usr/sbin/nologin skipper-mirror
install -d -m 755 -o skipper-mirror -g skipper-mirror "$DIR" "$DIR/www"
install -m 644 "$ETC/ca.pem" "$DIR/www/ca.pem"
ORIGIN="$(sudo -u "$USER_NAME" git -C "$REPO" remote get-url origin)"
as_mirror() { sudo -u skipper-mirror -H "$@"; }
[[ -d $DIR/www/skipper.git ]] || as_mirror git init -q --bare -b main "$DIR/www/skipper.git"
# No packing: a VM then only gets what is new.
as_mirror git -C "$DIR/www/skipper.git" config gc.auto 0
as_mirror git -C "$DIR/www/skipper.git" config fetch.unpackLimit 1
as_mirror git -C "$DIR/www/skipper.git" config remote.origin.url "$ORIGIN"
# A private repository: the read-only key that this VM already has.
if [[ $ORIGIN == git@* && -f $USER_HOME/.ssh/skipper_deploy ]]; then
    install -d -m 700 -o skipper-mirror -g skipper-mirror "$DIR/.ssh"
    install -m 600 -o skipper-mirror -g skipper-mirror "$USER_HOME/.ssh/skipper_deploy" "$DIR/.ssh/skipper_deploy"
    printf 'Host github.com\n    IdentityFile ~/.ssh/skipper_deploy\n    StrictHostKeyChecking accept-new\n' |
        as_mirror tee "$DIR/.ssh/config" >/dev/null
fi
install -m 755 "$REPO/deploy/update-server/skipper-mirror" /usr/local/bin/skipper-mirror
install -m 644 "$REPO"/deploy/update-server/skipper-mirror.{service,timer} /etc/systemd/system/
systemctl daemon-reload
systemctl start skipper-mirror.service || die "ophalen lukt niet; zie: journalctl -u skipper-mirror -n 20"
systemctl enable -q --now skipper-mirror.timer

say "4. Webserver"
install -d -m 700 -o www-data -g www-data /var/cache/skipper-updates
# Two thirds of what is free now, counting what is already in there.
FREE_GB="$((($(df --output=avail -k /var/cache/skipper-updates | tail -1) + $(du -sk /var/cache/skipper-updates | cut -f1)) / 1024 / 1024))"
SIZE="$((FREE_GB * 2 / 3))"
((SIZE >= 5)) || die "te weinig ruimte op de schijf: $FREE_GB GB vrij, minstens 8 nodig"
RESOLVER="$(awk '$1 == "nameserver" && $2 !~ /:/ { print $2; exit }' /etc/resolv.conf)"
sed -e "s/@SIZE@/$SIZE/" -e "s/@RESOLVER@/${RESOLVER:-127.0.0.53}/" -e "s/@ADDRESS@/$ADDRESS/" \
    "$REPO/deploy/update-server/nginx.conf" > /etc/nginx/conf.d/skipper-updates.conf
rm -f /etc/nginx/sites-enabled/default
nginx -t 2>/dev/null || nginx -t
systemctl enable -q nginx
systemctl restart nginx

say "5. Zichzelf bijwerken"
# This one is on the internet, and nothing stops when it restarts: always the newest Ubuntu.
cat > /etc/apt/apt.conf.d/90skipper-update-server <<'APT'
APT::Periodic::Update-Package-Lists "1";
APT::Periodic::Unattended-Upgrade "1";
Unattended-Upgrade::Automatic-Reboot "true";
Unattended-Upgrade::Automatic-Reboot-Time "04:00";
APT

CHECK="$(curl -fsS --noproxy '*' --cacert "$ETC/ca.pem" "https://$ADDRESS/ok")" || true
[[ $CHECK == ok ]] || die "de webserver antwoordt niet; zie: journalctl -u nginx -n 20"
CODE="$(openssl x509 -in "$ETC/ca.pem" -outform DER | sha256sum | cut -c1-64 | sed 's/.\{8\}/&-/g; s/-$//')"
PIN="$(openssl x509 -in "$ETC/server.pem" -pubkey -noout | openssl pkey -pubin -outform DER | openssl dgst -sha256 -binary | base64)"
say "Klaar"
cat <<NEXT
Heb je al een beheer-VM? Geef daar deze regels:

  sudo skipper-fleet update-server $ADDRESS --code $CODE
  sudo skipper-fleet apply

Nog geen beheer-VM? Plak deze regel in de Shell van je Proxmox-server zonder internet:

  bash -c "\$(curl -fsSk --pinnedpubkey 'sha256//$PIN' https://$ADDRESS/skipper-vm.sh)"

De code hoort bij deze updateserver, zodat niemand zich ervoor kan uitgeven.
Later nog eens zien: sudo deploy/setup-update-server.sh
NEXT
