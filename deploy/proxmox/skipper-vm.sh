#!/usr/bin/env bash
# Maakt op een Proxmox-server een VM voor Skipper, met Ubuntu en al. Zie docs/beheer-vm.md.
#
# In de shell van Proxmox maakt dit de beheer-VM:
#   bash -c "$(curl -fsSL https://raw.githubusercontent.com/aukeboskma/Skipper/main/deploy/proxmox/skipper-vm.sh)"
# De andere VM's maak je vanaf de beheer-VM met: sudo skipper-fleet create
#
# The updateserver, voor een omgeving zonder internet (docs/updateserver.md), maakt dezelfde regel met
# `skipper-vm update-server` erachter.
#
# It only adds: it takes a free VM id, and never changes the settings of Proxmox or another
# VM. When something fails it removes the VM that it was making, and nothing else.
#
# `skipper-fleet create` sends this same file over SSH and uses:
#   facts [address...]   what this host has, as key=value lines
#   make name cores memory_mb disk_gb address/prefix gateway dns storage bridge user < public_key
set -euo pipefail

REPO="https://github.com/aukeboskma/Skipper"
IMAGES="https://cloud-images.ubuntu.com/noble/current"
IMAGE="noble-server-cloudimg-amd64.img"
CACHE="/var/cache/skipper"
# Set above this script when it comes from an update server: its address and certificate.
UPDATES="${SKIPPER_UPDATES:-}"
if [[ -n $UPDATES ]]; then
    REPO="https://$UPDATES/skipper"
    IMAGES="https://$UPDATES/images/noble"
fi
NAME="manage-1"
MEMORY=4096
DISK=60
SETUP="deploy/setup-manage.sh"

say() { printf '\n\033[1m== %s\033[0m\n' "$*" >&2; }
die() { echo "FOUT: $*" >&2; exit 1; }

get() {
    if [[ -n $UPDATES ]]; then curl --noproxy '*' --cacert <(echo "$SKIPPER_UPDATES_CA") "$@"; else curl "$@"; fi
}

check_host() {
    [[ $EUID -eq 0 ]] || die "log in op Proxmox als root"
    local c
    for c in qm pvesm pvesh; do command -v "$c" >/dev/null || die "dit is geen Proxmox-server"; done
    [[ "$(uname -m)" == x86_64 ]] || die "dit werkt alleen op een server met een Intel- of AMD-processor"
    [[ -e /dev/kvm ]] || die "deze server kan geen VM's draaien: zet virtualisatie (VT-x of AMD-V) aan in het BIOS"
}

vm_names() {
    # All nodes of a cluster, running or not.
    awk '$1 == "name:" || $1 == "hostname:" { print $2 }' \
        /etc/pve/nodes/*/qemu-server/*.conf /etc/pve/nodes/*/lxc/*.conf 2>/dev/null || true
}

in_use() {
    # A VM that is off does not answer, but its settings may have the address.
    ping -c1 -W1 "$1" &>/dev/null && return 0
    [[ "$(ip neigh show "$1" 2>/dev/null)" == *lladdr* ]] && return 0
    grep -qsF "ip=$1/" /etc/pve/nodes/*/qemu-server/*.conf /etc/pve/nodes/*/lxc/*.conf
}

# shellcheck disable=SC2120 # the addresses come from `skipper-fleet create`
facts() {
    local b a dns
    awk '$1 == "MemAvailable:" { print "memory=" int($2 / 1024) }' /proc/meminfo
    echo "cores=$(nproc)"
    for b in /sys/class/net/*/bridge; do
        b="$(basename "$(dirname "$b")")"
        # Only the bridges of Proxmox itself, not the ones its firewall makes.
        [[ $b == vmbr* ]] || continue
        a="$(ip -o -4 addr show dev "$b" | awk 'NR == 1 { print $4 }')"
        echo "bridge=$b $a"
    done
    ip -4 route show default | awk 'NR == 1 { for (i = 1; i < NF; i++) if ($i == "via") print "gateway=" $(i + 1) }'
    dns="$(awk '$1 == "nameserver" && $2 !~ /^127\.|:/ { print $2; exit }' /etc/resolv.conf)"
    echo "dns=$dns"
    pvesm status --content images | awk 'NR > 1 && $3 == "active" { print "storage=" $1, int($6 / 1024 / 1024) }'
    vm_names | sed 's/^/name=/'
    for a in "$@"; do
        if in_use "$a"; then echo "inuse=$a"; fi
    done
}

fetch_image() {
    local sum
    mkdir -p "$CACHE"
    sum="$(get -fsSL "$IMAGES/SHA256SUMS" | awk -v f="*$IMAGE" '$2 == f { print $1 }')" || true
    [[ $sum =~ ^[0-9a-f]{64}$ ]] || die "kan $IMAGES niet bereiken; heeft deze server internet, of een updateserver?"
    if [[ -f $CACHE/$IMAGE ]] && echo "$sum  $CACHE/$IMAGE" | sha256sum --check --status; then return; fi
    echo "Ubuntu 24.04 downloaden (600 MB) ..." >&2
    [[ "$(df --output=avail -m "$CACHE" | tail -1)" -gt 1500 ]] || die "te weinig ruimte in $CACHE"
    get -fL --progress-bar -o "$CACHE/$IMAGE.new" "$IMAGES/$IMAGE"
    echo "$sum  $CACHE/$IMAGE.new" | sha256sum --check --status || die "de download is beschadigd; probeer het opnieuw"
    mv "$CACHE/$IMAGE.new" "$CACHE/$IMAGE"
}

MADE=""
TMP=()
undo() {
    rm -rf "${TMP[@]}"
    [[ -n $MADE ]] || return 0
    echo "Mislukt: de half gemaakte VM $MADE wordt weer verwijderd." >&2
    qm stop "$MADE" &>/dev/null || true
    qm destroy "$MADE" >&2 || true
}
trap undo EXIT

make() {
    [[ $# -eq 10 ]] || die "make: verkeerd aantal argumenten"
    local name="$1" cores="$2" memory="$3" disk="$4" address="$5" gateway="$6" dns="$7" storage="$8" bridge="$9" user="${10}"
    local id key
    if vm_names | grep -qxF "$name"; then die "er is al een VM met de naam $name"; fi
    if in_use "${address%/*}"; then die "${address%/*} is al in gebruik"; fi
    key="$(mktemp)"
    TMP+=("$key")
    cat > "$key"
    fetch_image
    id="$(pvesh get /cluster/nextid | tr -dc 0-9)"
    echo "$name maken als VM $id ..." >&2
    # Fails when the id was taken in the meantime; then there is nothing to undo.
    qm create "$id" --name "$name" --description "Gemaakt door Skipper (skipper-vm.sh)" --ostype l26 \
        --cores "$cores" --cpu host --memory "$memory" --net0 "virtio,bridge=$bridge" \
        --scsihw virtio-scsi-pci --serial0 socket --agent 1 --onboot 1 >&2
    MADE="$id"
    qm set "$id" --scsi0 "$storage:0,import-from=$CACHE/$IMAGE,discard=on" >&2
    qm disk resize "$id" scsi0 "${disk}G" >&2
    qm set "$id" --ide2 "$storage:cloudinit" --boot order=scsi0 --ciuser "$user" --sshkeys "$key" \
        --ipconfig0 "ip=$address,gw=$gateway" --nameserver "$dns" >&2
    # Ubuntu would look for updates on the internet at its first start.
    [[ -z $UPDATES ]] || qm set "$id" --ciupgrade 0 >&2
    qm start "$id" >&2
    MADE=""
    echo "vmid=$id"
}

# --- the management VM -----------------------------------------------------------

ask() { # text, default
    local v
    read -rp "$1${2:+ [$2]}: " v
    echo "${v:-${2:-}}"
}

choose() { # text, options...
    local text="$1" i v
    shift
    if [[ $# -eq 1 ]]; then echo "$1"; return; fi
    echo "$text" >&2
    for ((i = 1; i <= $#; i++)); do echo "  $i) ${!i}" >&2; done
    while true; do
        read -rp "Nummer [1]: " v
        v="${v:-1}"
        if [[ $v =~ ^[0-9]+$ ]] && ((v >= 1 && v <= $#)); then echo "${!v}"; return; fi
    done
}

is_address() {
    local p
    [[ $1 =~ ^([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})$ ]] || return 1
    for p in "${BASH_REMATCH[@]:1}"; do ((10#$p <= 255)) || return 1; done
}

# Runs on the new VM as the user. Gets Skipper, also when the repository is private.
get_skipper() {
    cat <<'REMOTE'
set -euo pipefail
repo="$1"
export GIT_TERMINAL_PROMPT=0
command -v git >/dev/null || sudo apt-get -q -y -o DPkg::Lock::Timeout=300 install git
if ! git ls-remote -q "$repo.git" HEAD &>/dev/null; then
    [[ $repo == https://github.com/* ]] || { echo "FOUT: $repo.git antwoordt niet"; exit 1; }
    path="${repo#https://github.com/}"
    [[ -f ~/.ssh/skipper_deploy ]] || ssh-keygen -q -t ed25519 -N '' -C "$(hostname)" -f ~/.ssh/skipper_deploy
    printf 'Host github.com\n    IdentityFile ~/.ssh/skipper_deploy\n    StrictHostKeyChecking accept-new\n' > ~/.ssh/config
    chmod 600 ~/.ssh/config
    echo
    echo "De repository is privé. Geef deze VM leesrechten:"
    echo "  1. Open $repo/settings/keys/new"
    echo "  2. Titel: $(hostname). Plak bij Key deze regel, en laat 'Allow write access' uit:"
    echo
    cat ~/.ssh/skipper_deploy.pub
    echo
    repo="git@github.com:$path"
    until read -rp "Klaar? Druk op Enter: " && git ls-remote -q "$repo.git" HEAD >/dev/null; do
        echo "GitHub laat deze sleutel nog niet toe."
    done
fi
[[ -d ~/Skipper ]] || git clone -q "$repo.git" ~/Skipper
REMOTE
}

management() {
    local storage bridge address prefix gateway dns user password again cores f
    [[ -t 0 ]] || die "start dit in de shell van Proxmox"
    # Kept for later: once the repository is private, curl can no longer get it.
    if [[ -n ${BASH_EXECUTION_STRING:-} ]]; then
        printf '%s\n' "$BASH_EXECUTION_STRING" > /root/skipper-vm.sh
        chmod 700 /root/skipper-vm.sh
    fi
    # What manage-1 was called before.
    if [[ $NAME == manage-1 ]] && vm_names | grep -qxF beheer-1; then NAME="beheer-1"; fi
    if vm_names | grep -qxF "$NAME"; then
        [[ $NAME != update-1 ]] || die "er is al een VM $NAME. Log daarop in en geef: cd ~/Skipper && sudo $SETUP"
        die "er is al een VM $NAME. Log daarop in en ga verder met: sudo skipper-fleet create"
    fi

    echo "Dit maakt een nieuwe VM '$NAME' met Ubuntu 24.04 en Skipper. Je andere VM's blijven zoals ze zijn."
    echo
    # shellcheck disable=SC2119
    f="$(facts)"
    local -a storages bridges
    mapfile -t storages < <(sed -n 's/^storage=\(.*\) \(.*\)/\1 (\2 GB vrij)/p' <<< "$f")
    mapfile -t bridges < <(sed -n 's/^bridge=//p' <<< "$f")
    [[ ${#storages[@]} -gt 0 ]] || die "er is geen opslag voor VM-schijven (Datacenter > Storage, inhoud 'Disk image')"
    [[ ${#bridges[@]} -gt 0 ]] || die "er is geen netwerkbrug (vmbr0)"
    storage="$(choose "Op welke opslag komt de schijf?" "${storages[@]}")"
    storage="${storage%% (*}"
    bridge="$(choose "Op welk netwerk komt de VM?" "${bridges[@]}")"
    prefix="${bridge#*/}"
    [[ $bridge == */* ]] || prefix=24
    bridge="${bridge%% *}"

    echo "De VM krijgt een vast adres. Kies er een dat vrij is en dat je router niet zelf uitdeelt."
    while true; do
        address="$(ask "Adres voor $NAME, bijvoorbeeld 192.168.1.60")"
        if ! is_address "$address"; then echo "Dat is geen adres."; continue; fi
        if in_use "$address"; then echo "$address is al in gebruik."; continue; fi
        break
    done
    while true; do
        gateway="$(ask "Adres van je router" "$(sed -n 's/^gateway=//p' <<< "$f")")"
        is_address "$gateway" && break
        echo "Dat is geen adres."
    done
    dns="$(sed -n 's/^dns=//p' <<< "$f")"
    dns="${dns:-$gateway}"
    while true; do
        user="$(ask "Je gebruikersnaam op $NAME")"
        case "$user" in
            root | admin | skipper | skipper-*) echo "Die naam is al in gebruik door het systeem."; continue ;;
        esac
        [[ $user =~ ^[a-z][a-z0-9_-]{0,30}$ ]] && break
        echo "Gebruik kleine letters en cijfers."
    done
    while true; do
        read -rsp "Wachtwoord voor $user (je ziet niets tijdens het typen): " password; echo
        if [[ ${#password} -lt 8 ]]; then echo "Minstens 8 tekens."; continue; fi
        read -rsp "Nog een keer: " again; echo
        [[ $password == "$again" ]] && break
        echo "Niet gelijk, probeer opnieuw."
    done
    cores="$(nproc)"
    ((cores > 4)) && cores=4

    cat <<PLAN

  Naam       $NAME
  Ubuntu     24.04, uit $IMAGES
  Grootte    $cores cores, $MEMORY MB geheugen, $DISK GB schijf op $storage
  Netwerk    $address/$prefix op $bridge, router $gateway, DNS $dns
PLAN
    if (($(sed -n 's/^memory=//p' <<< "$f") < MEMORY)); then
        echo "  LET OP     deze server heeft nu minder dan $MEMORY MB geheugen vrij"
    fi
    echo
    [[ "$(ask "Typ ja om deze VM te maken")" == ja ]] || die "niets gedaan"

    # Only for this installation; the VM forgets it at the end.
    local key
    key="$(mktemp -d)"
    TMP+=("$key")
    ssh-keygen -q -t ed25519 -N '' -C skipper-install -f "$key/id"
    make "$NAME" "$cores" "$MEMORY" "$DISK" "$address/$prefix" "$gateway" "$dns" "$storage" "$bridge" "$user" < "$key/id.pub" >/dev/null
    local -a on=(ssh -i "$key/id" -o IdentitiesOnly=yes -o UserKnownHostsFile=/dev/null -o StrictHostKeyChecking=no
        -o LogLevel=ERROR -o ConnectTimeout=5 -o ServerAliveInterval=15 "$user@$address")
    say "Ubuntu start en werkt zichzelf bij (een paar minuten)"
    local end=$((SECONDS + 600))
    until "${on[@]}" -o BatchMode=yes true &>/dev/null; do
        ((SECONDS < end)) || die "$NAME antwoordt niet op $address. Kijk in Proxmox bij Console wat er staat. Klopt het adres niet, verwijder deze VM dan en begin opnieuw."
        sleep 3
    done
    printf '%s:%s\n' "$user" "$password" | "${on[@]}" "sudo chpasswd &&
        echo 'PasswordAuthentication yes' | sudo tee /etc/ssh/sshd_config.d/10-skipper.conf >/dev/null &&
        sudo systemctl try-reload-or-restart ssh"
    "${on[@]}" "sudo cloud-init status --wait >/dev/null || true"

    cat >&2 <<LATER

Vanaf nu kun je ook zelf inloggen: ssh $user@$address
Valt de verbinding hieronder weg, log dan in en geef: cd ~/Skipper && sudo $SETUP
LATER
    if [[ -n $UPDATES ]]; then
        say "Updateserver $UPDATES"
        get -fsS "https://$UPDATES/skipper_updates.py" | "${on[@]}" "cat > /tmp/skipper_updates.py"
        "${on[@]}" "cat > /tmp/skipper-ca.pem && sudo python3 -I /tmp/skipper_updates.py use $UPDATES /tmp/skipper-ca.pem &&
            sudo apt-get -q -y -o DPkg::Lock::Timeout=300 update && sudo env DEBIAN_FRONTEND=noninteractive \
            apt-get -q -y -o DPkg::Lock::Timeout=300 dist-upgrade" <<< "$SKIPPER_UPDATES_CA"
    fi
    say "Skipper ophalen"
    "${on[@]}" -t "bash -c $(printf %q "$(get_skipper)") get $REPO"
    "${on[@]}" -t "cd ~/Skipper && sudo $SETUP"
    "${on[@]}" "sudo apt-get -q -y -o DPkg::Lock::Timeout=300 install qemu-guest-agent >/dev/null; sudo systemctl start qemu-guest-agent" || true
    "${on[@]}" "sed -i '/ skipper-install\$/d' ~/.ssh/authorized_keys"
    say "$NAME is klaar"
    [[ $NAME != update-1 ]] || return 0 # what comes next is above
    cat <<NEXT
Ga verder op $NAME om de andere VM's te maken, ook die op je andere Proxmox-server:
  ssh $user@$address
  sudo skipper-fleet create
NEXT
}

main() {
    check_host
    case "${1:-}" in
        "") management ;;
        update-server)
            [[ -z $UPDATES ]] || die "de updateserver zelf heeft internet nodig; gebruik de regel uit docs/updateserver.md"
            NAME="update-1" MEMORY=2048 DISK=120 SETUP="deploy/setup-update-server.sh"
            management ;;
        facts | make) "$@" ;;
        *) die "onbekende opdracht: $1" ;;
    esac
}

main "$@"
