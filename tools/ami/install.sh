#!/bin/bash
# Run as root on a disposable Ubuntu Resolute arm64 builder.
set -euo pipefail
test "$(dpkg --print-architecture)" = arm64
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a
apt-get update -o APT::Update::Error-Mode=any
apt-get --no-install-recommends -y -o Dpkg::Options::=--force-confold dist-upgrade
apt-get install --no-install-recommends -y ca-certificates openssl python3 apparmor iproute2
echo "$1  /tmp/bt.tar.gz" | sha256sum -c -
install -d /opt/breaktest
cd /opt/breaktest
tar --no-same-owner --strip-components=1 -xzf /tmp/bt.tar.gz
rm /tmp/bt.tar.gz
ln -s /opt/breaktest/bt /usr/local/bin/bt
test "$(bt --version)" = "bt $2"
runtime/node/bin/node runtime/playwright-core/cli.js install-deps chromium
bt browser install --system --headless-only
useradd --system --home-dir /var/lib/breaktest --create-home --shell /usr/sbin/nologin breaktest
runuser -u breaktest -- bt browser status
# Playwright installs Xvfb for headed runs. This image ships only headless shell.
if dpkg-query -W xvfb >/dev/null 2>&1; then apt-get purge -y xvfb; fi
apt-get autoremove --purge -y
# The appliance uses deb packages, key-only SSH and direct WSS. No Snap
# workloads or SSM permissions are needed. Keep cloud-init and OS updates.
if dpkg-query -W -f='${Status}' snapd 2>/dev/null | grep -q 'install ok installed'; then
    removals=$(apt-get -s purge snapd | awk '/^(Remv|Purg) / {print $2}')
    for pkg in $removals; do
        case "$pkg" in
            snapd|ubuntu-cloud-minimal) ;;
            *) echo "Unexpected snapd dependency: $pkg" >&2; exit 1 ;;
        esac
    done
    apt-get purge -y snapd
fi
apt-get clean
rm -rf /var/lib/apt/lists/* /root/.cache /var/cache/apt/*.bin
# The bundled Playwright defaults to --no-sandbox. Enable the Linux user
# namespace sandbox for the service without relaxing Ubuntu's global policy.
shell=$(find /opt/breaktest/browser -type f -name chrome-headless-shell -print -quit)
test -x "$shell"
cat >/etc/apparmor.d/breaktest-chromium <<EOF
abi <abi/4.0>,
include <tunables/global>
profile breaktest-chromium $shell flags=(unconfined) {
  userns,
  include if exists <local/breaktest-chromium>
}
EOF
apparmor_parser -r /etc/apparmor.d/breaktest-chromium
cat >/usr/local/bin/breaktest-chromium <<'EOF'
#!/bin/bash
set -eu
args=()
for arg in "$@"; do
    if [[ $arg != --no-sandbox ]]; then args+=("$arg"); fi
done
exec SHELL_PATH "${args[@]}"
EOF
sed -i "s|SHELL_PATH|$shell|" /usr/local/bin/breaktest-chromium
chmod 755 /usr/local/bin/breaktest-chromium
runuser -u breaktest -- env BT_CHROMIUM_EXECUTABLE=/usr/local/bin/breaktest-chromium bt browser status
