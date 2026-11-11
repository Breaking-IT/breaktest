#!/bin/bash
# Runs the rig on Linux inside Docker, target and load generator on separate cores.
#
#   benches/rig/linux.sh [results directory] [extra run.py options]
#
# CORES (default 8) is how many cores the container gets: the first half serves, the second
# half generates load. On a Mac this is Linux in Docker's virtual machine: good for comparing
# commits, not for numbers to publish.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
OUT=${1:-$ROOT/benches/rig/results/$(date +%Y-%m-%d)-linux-$(uname -m)}
shift || true
# Docker needs an absolute path to mount.
case "$OUT" in /*) ;; *) OUT="$PWD/$OUT" ;; esac
CORES=${CORES:-8}
HALF=$((CORES / 2))
[ -e "$OUT" ] && { echo "$OUT exists; give another directory" >&2; exit 1; }
mkdir -p "$(dirname "$OUT")"
docker build -f "$HERE/Dockerfile" -t bt-rig "$ROOT"
docker run --rm \
    --cpuset-cpus "0-$((CORES - 1))" \
    --ulimit nofile=262144:262144 \
    --sysctl net.ipv4.ip_local_port_range="1024 65535" \
    --sysctl net.core.somaxconn=65535 \
    -v "$(dirname "$OUT"):/results" \
    bt-rig --out "/results/$(basename "$OUT")" \
    --target-cores "0-$((HALF - 1))" --client-cores "$HALF-$((CORES - 1))" --target-threads "$HALF" "$@"
echo "results: $OUT"
