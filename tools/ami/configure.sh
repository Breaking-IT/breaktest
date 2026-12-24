#!/bin/bash
set -euo pipefail
# Keep the AWS kernel update track and runtime modules. This appliance does
# not build kernel modules or use perf, BPF tracing or development headers.
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a
apt-mark manual linux-image-aws cloud-init cloud-guest-utils openssh-server sudo sudo-rs udev \
    netplan.io systemd-resolved unattended-upgrades systemd-sysv curl e2fsprogs secureboot-db
mapfile -t headers < <(dpkg-query -W -f='${Package}\n' | grep -E '^linux-(aws-)?headers-[0-9]')
apt-get purge -y linux-aws linux-headers-aws linux-perf linux-tools-common "${headers[@]}"
apt-get autoremove --purge -y
dpkg-query -W -f='${Status}\n' linux-image-aws | grep -Fx 'install ok installed'
apt-get clean
rm -rf /var/cache/apt/*.bin
cat >/etc/ssh/sshd_config.d/00-breaktest.conf <<'SSH'
PermitRootLogin no
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitEmptyPasswords no
AllowAgentForwarding no
X11Forwarding no
SSH
sshd -t

cat >/etc/systemd/system/breaktest.service <<'UNIT'
[Unit]
Description=BreakTest load generator
After=network.target

[Service]
User=breaktest
StateDirectory=breaktest
WorkingDirectory=/var/lib/breaktest
UMask=0077
StateDirectoryMode=0700
Environment=BT_CHROMIUM_EXECUTABLE=/usr/local/bin/breaktest-chromium
CapabilityBoundingSet=
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectClock=yes
RestrictRealtime=yes
LockPersonality=yes
PrivateDevices=yes
ExecStartPre=/bin/sh -ec 'test -s token || openssl rand -hex 32 >token'
ExecStart=/bin/sh -ec 'export BT_LOAD_GENERATOR_TOKEN="$(cat token)" && test -n "$$BT_LOAD_GENERATOR_TOKEN" && exec /opt/breaktest/bt load-generator --listen 127.0.0.1:7357 --id %H'
Restart=on-failure
PrivateTmp=yes
ProtectSystem=strict
ProtectHome=yes
NoNewPrivileges=yes
IPAddressDeny=169.254.169.254/32
IPAddressDeny=fd00:ec2::254/128

[Install]
WantedBy=multi-user.target
UNIT
systemctl enable breaktest
systemd-analyze verify breaktest.service
systemctl start breaktest
sleep 2
systemctl is-active breaktest
ss -H -ltn "sport = :7357" | grep -q "127.0.0.1:7357"
systemctl stop breaktest
