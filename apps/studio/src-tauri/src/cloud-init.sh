#!/bin/bash
# Only the public Studio certificate is supplied in EC2 user data.
set -euo pipefail
shutdown -P +120
systemctl stop breaktest
umask 077
cd /var/lib/breaktest
ip=$(ip -4 route get 169.254.169.254 | awk '{for(i=1;i<=NF;i++) if($i=="src") print $(i+1)}')
test -n "$ip"
public=$(python3 - <<'PY'
import ipaddress, urllib.request as http
base = "http://169.254.169.254/latest/"
token = http.urlopen(http.Request(base+"api/token", method="PUT",
    headers={"X-aws-ec2-metadata-token-ttl-seconds":"60"}), timeout=5).read().decode()
address = http.urlopen(http.Request(base+"meta-data/public-ipv4",
    headers={"X-aws-ec2-metadata-token":token}), timeout=5).read().decode()
print(ipaddress.IPv4Address(address))
PY
)
cat >studio.pem <<'CERT'
STUDIO_CERT
CERT
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 \
    -subj /CN=BreakTest -addext "subjectAltName=IP:$public" \
    -addext "basicConstraints=critical,CA:FALSE" -addext "extendedKeyUsage=serverAuth" \
    -keyout tls.key -out tls.pem
openssl rand -hex 32 >token
chown breaktest:breaktest token tls.key tls.pem studio.pem
sed -i "s|--listen 127.0.0.1:7357|--listen $ip:7357 --cert /var/lib/breaktest/tls.pem --key /var/lib/breaktest/tls.key|" /etc/systemd/system/breaktest.service
systemctl daemon-reload

# Pair once on the WSS port. Only the launching client can retrieve the token.
timeout 300 runuser -u breaktest -- python3 - "$ip" 7357 <<'PY'
PAIR_SERVER
PY
rm -f studio.pem
systemctl start breaktest
