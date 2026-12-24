#!/bin/bash
set -euo pipefail
trap 'echo "Image verification failed at line $LINENO" >&2' ERR
test "$(uname -m)" = aarch64
test "$(bt --version)" = "bt $1"
test "$(grep -c '^ssh-' ~/.ssh/authorized_keys)" = 1
for _ in {1..30}; do
    if ss -H -ltn 'sport = :7357' | grep -q '127.0.0.1:7357'; then break; fi
    sleep 1
done
if ! systemctl is-active --quiet breaktest; then
    sudo journalctl -b --no-pager -g 'ordering cycle|breaktest.service' -n 12
    exit 1
fi
test "$(sudo stat -c '%a:%U' /var/lib/breaktest/token)" = 600:breaktest
sudo sshd -T | grep -Fx 'passwordauthentication no'
sudo sshd -T | grep -Fx 'permitrootlogin no'
sudo sshd -T | grep -Fx 'kbdinteractiveauthentication no'
test "$(systemctl show -p User --value breaktest)" = breaktest
test "$(systemctl show -p NoNewPrivileges --value breaktest)" = yes
test "$(sudo stat -c '%a:%U' /var/lib/breaktest)" = 700:breaktest
sudo sha256sum /var/lib/breaktest/token
# Sample idle memory before starting the CLI or Chromium. Allow first-boot
# services to settle and use MemAvailable to discount reclaimable caches.
while (( $(cut -d. -f1 /proc/uptime) < 60 )); do sleep 2; done
. /etc/os-release
echo "Ubuntu $VERSION_ID"
if [[ $VERSION_ID == 26.04 ]]; then
    test "$(readlink -f /boot/vmlinuz)" = "/boot/vmlinuz-$(uname -r)"
    kernels=(/boot/vmlinuz-*-aws)
    test "${#kernels[@]}" = 1
    test ! -x /usr/bin/snap
    test ! -x /usr/bin/Xvfb
    test "$(systemctl show -p Result --value cloud-init-local)" = success
    for package in linux-image-aws unattended-upgrades; do
        dpkg-query -W -f='${Status}\n' "$package" | grep -Fx 'install ok installed'
    done
fi
df -B1 -P / /boot /boot/efi
uname -r
for sample in 1 2 3; do
    awk '/^MemTotal:/ {total=$2} /^MemAvailable:/ {print "host_used_KiB", total-$2}' /proc/meminfo
    systemctl show breaktest -p MemoryCurrent
    sleep 2
done
sudo du -x -m --max-depth=1 /usr /var /opt/breaktest /usr/lib/modules
sudo du -sm /var/lib/snapd /var/lib/apt /usr/lib/modules /usr/lib/firmware 2>/dev/null || true
dpkg-query -W -f='${Installed-Size} ${Package}\n' | sort -rn | sed -n '1,20p'
test "$(ss -H -ltn 'sport = :7357' | awk '{print $4}')" = 127.0.0.1:7357
cd /tmp
for attempt in 1 2 3; do
    status="$(sudo -Hu breaktest env BT_CHROMIUM_EXECUTABLE=/usr/local/bin/breaktest-chromium bt browser status 2>&1)" || true
    printf '%s\n' "$status"
    if grep -Eq '^Launch probe +ok' <<<"$status"; then exit 0; fi
    echo "Browser launch attempt $attempt failed"
    sleep 2
done
exit 1
