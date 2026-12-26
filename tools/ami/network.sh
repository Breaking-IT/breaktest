#!/bin/bash
set -euo pipefail
# On fast boots cloud-init can enumerate only loopback before ENA loads.
# Wait for the actual adapter, then let udev finish naming it before DHCP.
install -d /etc/systemd/system/cloud-init-local.service.d /usr/local/libexec
cat >/usr/local/libexec/breaktest-wait-ena <<'SCRIPT'
#!/bin/bash
set -eu
for _ in {1..300}; do
    for driver in /sys/class/net/*/device/driver; do
        if [[ $(readlink "$driver") == */ena ]]; then
            exec udevadm settle --timeout=30
        fi
    done
    sleep 0.1
done
echo "No EC2 ENA interface detected" >&2
exit 1
SCRIPT
chmod 755 /usr/local/libexec/breaktest-wait-ena
cat >/etc/systemd/system/cloud-init-local.service.d/10-breaktest.conf <<'UNIT'
[Unit]
Wants=systemd-udev-trigger.service
After=systemd-udev-trigger.service
[Service]
ExecStartPre=/usr/local/libexec/breaktest-wait-ena
UNIT
systemctl daemon-reload
systemd-analyze verify cloud-init-local.service
/usr/local/libexec/breaktest-wait-ena
