#!/bin/bash
set -euo pipefail
# Only discard superseded kernels after a successful boot of the latest one.
current=$(uname -r)
[[ $current == *-aws ]]
test "$(readlink -f /boot/vmlinuz)" = "/boot/vmlinuz-$current"
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a
obsolete=()
for image in /boot/vmlinuz-*-aws; do
    release=${image#/boot/vmlinuz-}
    if dpkg --compare-versions "$release" lt "$current"; then
        obsolete+=("linux-image-$release" "linux-main-modules-zfs-$release" "linux-modules-$release")
    fi
done
if (( ${#obsolete[@]} )); then
    apt-get purge -y "${obsolete[@]}"
    apt-get clean
fi
test -s "/boot/initrd.img-$current"
dpkg-query -W -f='${Status}\n' linux-image-aws | grep -Fx 'install ok installed'
systemctl stop breaktest
rm -rf /var/lib/apt/lists/* /var/cache/apt/*.bin
find /var/lib/breaktest -mindepth 1 -delete
test ! -e /var/lib/breaktest/token
# Recent Resolute images can wait for networkd before cloud-init writes
# per-instance Netplan configuration. Supply DHCP on ENA devices only
# when there is no earlier Netplan match. Never bake the builder MAC.
cloud-init clean --logs --machine-id --seed --configs network
rm -f /etc/netplan/50-cloud-init.yaml
cat >/etc/systemd/network/80-breaktest.network <<'NETWORK'
[Match]
Driver=ena

[Network]
DHCP=ipv4

[DHCPv4]
UseMTU=true
NETWORK
rm -f /etc/ssh/ssh_host_* /root/.bash_history /home/ubuntu/.bash_history
find /root /home -name authorized_keys -delete
rm -rf /var/lib/amazon/ssm/* /var/log/amazon/ssm/*
# Remove builder-only state. Recreate host identity and keys at first boot.
rm -f /var/lib/systemd/random-seed /var/lib/dhcp/*.leases /var/log/cloud-init*.log
journalctl --rotate
journalctl --vacuum-time=1s
find /var/log -type f -name '*.log' -exec truncate -s 0 {} +
df -h /
du -sh /opt/breaktest
dpkg-query -W | wc -l
sync
fstrim -v / || true
