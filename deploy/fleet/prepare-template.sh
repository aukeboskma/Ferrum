#!/bin/bash
# Makes a fresh Ubuntu VM into the template for all Ferrum VMs. `ferrum-fleet template`
# sends this over and runs it as root; the arguments are the public key and the address of the
# management VM.
set -euo pipefail
KEY="$1"
FROM="$2"
export DEBIAN_FRONTEND=noninteractive
[[ ! -e /etc/ferrum && ! -e /etc/postgresql ]] || { echo "Op deze VM is al iets van Ferrum of PostgreSQL geïnstalleerd; neem een kale Ubuntu."; exit 1; }
apt-get -q -y -o DPkg::Lock::Timeout=300 update
apt-get -q -y -o DPkg::Lock::Timeout=300 install sudo openssh-server python3 curl gnupg lsb-release unattended-upgrades
# Shows the address and the state of the VM in Proxmox; not every cloud has it.
apt-get -q -y install qemu-guest-agent || true

# The management VM logs in as this user, with a key only and only from its own address.
id ferrum-fleet &>/dev/null || useradd --system --create-home --home-dir /var/lib/ferrum-fleet-login --shell /bin/bash ferrum-fleet
install -d -m 700 -o ferrum-fleet -g ferrum-fleet /var/lib/ferrum-fleet-login/.ssh
echo "from=\"$FROM\",no-port-forwarding,no-agent-forwarding,no-X11-forwarding $KEY" > /var/lib/ferrum-fleet-login/.ssh/authorized_keys
chown ferrum-fleet: /var/lib/ferrum-fleet-login/.ssh/authorized_keys
chmod 600 /var/lib/ferrum-fleet-login/.ssh/authorized_keys
echo 'ferrum-fleet ALL=(root) NOPASSWD: ALL' > /etc/sudoers.d/ferrum-fleet
chmod 440 /etc/sudoers.d/ferrum-fleet

# Every copy gets its own identity at its first start: SSH keys here, and systemd makes a new
# machine-id (which also gives each copy its own address from the DHCP server).
cat > /etc/systemd/system/ferrum-first-start.service <<'UNIT'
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
systemctl enable -q ferrum-first-start
rm -f /etc/ssh/ssh_host_*
truncate -s 0 /etc/machine-id
rm -f /var/lib/dbus/machine-id
ln -s /etc/machine-id /var/lib/dbus/machine-id
rm -f /var/lib/systemd/random-seed /var/lib/dhcp/*.leases /var/lib/systemd/network/* 2>/dev/null || true
# After the connection has closed.
systemd-run -q --on-active=3 --timer-property=AccuracySec=1 systemctl poweroff
