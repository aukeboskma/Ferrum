#!/bin/bash
# Lets the management VM in on a fresh Ubuntu VM, and only that one. `skipper-fleet` sends this
# over and runs it as root; the arguments are the public key and the address of the management
# VM, and what to make: `vm`, or `template` for a VM that is going to be copied.
set -euo pipefail
KEY="$1"
FROM="$2"
WHAT="$3"
export DEBIAN_FRONTEND=noninteractive
[[ ! -e /etc/skipper && ! -e /etc/postgresql ]] || { echo "Op deze VM is al iets van Skipper of PostgreSQL geïnstalleerd; neem een kale Ubuntu."; exit 1; }
# A new Ubuntu may be fetching its own updates, and the timeout does not cover that lock.
for ((try = 1; ; try++)); do
    apt-get -q -y -o DPkg::Lock::Timeout=300 update && break
    ((try < 12)) || { echo "apt-get update lukt niet; heeft deze VM internet, of een updateserver?"; exit 1; }
    sleep 10
done
# With an update server Ubuntu could not do this by itself at the first start.
[[ ! -d /etc/skipper-updates ]] || apt-get -q -y -o DPkg::Lock::Timeout=300 -o Dpkg::Options::=--force-confold dist-upgrade
apt-get -q -y -o DPkg::Lock::Timeout=300 install sudo openssh-server python3 curl gnupg lsb-release unattended-upgrades
# Shows the address and the state of the VM in Proxmox; not every cloud has it.
apt-get -q -y install qemu-guest-agent || true

# The management VM logs in as this user, with a key only and only from its own address.
id skipper-fleet &>/dev/null || useradd --system --create-home --home-dir /var/lib/skipper-fleet-login --shell /bin/bash skipper-fleet
LOGIN="$(getent passwd skipper-fleet | cut -d: -f6)"
install -d -m 700 -o skipper-fleet -g skipper-fleet "$LOGIN/.ssh"
echo "from=\"$FROM\",no-port-forwarding,no-agent-forwarding,no-X11-forwarding $KEY" > "$LOGIN/.ssh/authorized_keys"
chown skipper-fleet: "$LOGIN/.ssh/authorized_keys"
chmod 600 "$LOGIN/.ssh/authorized_keys"
echo 'skipper-fleet ALL=(root) NOPASSWD: ALL' > /etc/sudoers.d/skipper-fleet
chmod 440 /etc/sudoers.d/skipper-fleet

if [[ $WHAT == vm ]]; then
    systemctl start qemu-guest-agent 2>/dev/null || true
    exit 0
fi

# Every copy gets its own identity at its first start: SSH keys here, and systemd makes a new
# machine-id (which also gives each copy its own address from the DHCP server).
cat > /etc/systemd/system/skipper-first-start.service <<'UNIT'
[Unit]
Description=New SSH host keys for a copy of the template
ConditionPathExists=!/etc/ssh/ssh_host_ed25519_key
Before=ssh.service
[Service]
Type=oneshot
ExecStart=/usr/bin/ssh-keygen -A
[Install]
# Not only at boot: the first connection may start ssh before that.
RequiredBy=ssh.service
UNIT
systemctl enable -q skipper-first-start
rm -f /etc/ssh/ssh_host_*
truncate -s 0 /etc/machine-id
rm -f /var/lib/dbus/machine-id
ln -s /etc/machine-id /var/lib/dbus/machine-id
rm -f /var/lib/systemd/random-seed /var/lib/dhcp/*.leases /var/lib/systemd/network/* 2>/dev/null || true
# After the connection has closed.
systemd-run -q --on-active=3 --timer-property=AccuracySec=1 systemctl poweroff
