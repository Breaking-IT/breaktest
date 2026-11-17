#!/bin/bash
# CPU per request and peak memory of `bt` next to the raw hyper + rustls load generator from
# BreakTest's extras/http-cpu-bench, against that bench's stub.
#
#   STUB_BIN=/path/to/dir/with/bench-stub-and-bench-loadgen benches/http/compare.sh
#
# Settings: USERS (1000), RATE requests/s in total (5000), DURATION seconds (30),
# PROTOCOLS ("http https h2"), BENCH_PATH (/), BODY_BYTES (1024), PROJECT (the TypeScript
# project keepalive/; keepalive-script/ generates an IBAN header before every request).
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
BT="$ROOT/target/release/bt"
: "${STUB_BIN:?set STUB_BIN to the directory holding bench-stub and bench-loadgen}"
USERS=${USERS:-1000}
RATE=${RATE:-5000}
DURATION=${DURATION:-30}
PROTOCOLS=${PROTOCOLS:-"http https h2"}
BENCH_PATH=${BENCH_PATH:-/}
BODY_BYTES=${BODY_BYTES:-1024}
PROJECT=${PROJECT:-$HERE/keepalive}
PACING=$((USERS * 1000 / RATE))
WORK=$(mktemp -d)

"$STUB_BIN/bench-stub" --workers 2 --body-bytes "$BODY_BYTES" >"$WORK/stub.log" 2>&1 &
STUB_PID=$!
trap 'kill $STUB_PID 2>/dev/null; rm -rf "$WORK"' EXIT
sleep 1

# Prints "cpu_seconds peak_rss_mb" from /usr/bin/time output (macOS -l or GNU -v).
usage() {
    awk '/ user /{u=$3; s=$5} /maximum resident set size/{r=$1/1048576}
         /User time/{u=$NF} /System time/{s=$NF} /Maximum resident set size/{r=$NF/1024}
         END{printf "%.2f %.1f", u+s, r}' "$1"
}
timer() {
    if /usr/bin/time -l true 2>/dev/null; then /usr/bin/time -l "$@"; else /usr/bin/time -v "$@"; fi
}

printf "%-8s %-14s %10s %12s %14s %10s\n" protocol tool requests cpu_seconds cpu_us_per_req rss_mb
for protocol in $PROTOCOLS; do
    case $protocol in
        http) url="http://127.0.0.1:18080$BENCH_PATH"; version=1.1 ;;
        https) url="https://127.0.0.1:18443$BENCH_PATH"; version=1.1 ;;
        h2) url="https://127.0.0.1:18444$BENCH_PATH"; version=2 ;;
    esac
    timer "$BT" run "$PROJECT" --test keepalive --users "$USERS" --ramp-up 1s --duration "${DURATION}s" \
        --param "URL=$url" --param "VERSION=$version" --param "PACING=${PACING}ms" \
        --insecure --quiet >"$WORK/bt.out" 2>"$WORK/bt.time"
    requests=$(awk '/ requests in /{print $1}' "$WORK/bt.out")
    failed=$(awk '/ requests in /{print $7}' "$WORK/bt.out")
    set -- $(usage "$WORK/bt.time")
    printf "%-8s %-14s %10s %12s %14s %10s\n" "$protocol" bt "$requests" "$1" "$(awk -v c="$1" -v n="$requests" 'BEGIN{printf "%.1f", c*1e6/n}')" "$2"
    [ "$failed" = 0 ] || echo "  bt: $failed requests failed" >&2

    scheme=${url%%://*}
    timer "$STUB_BIN/bench-loadgen" --url "$url" --rate "$RATE" --ramp-step-ms 1 --connections "$USERS" --duration "$DURATION" --no-decompress >"$WORK/lg.out" 2>"$WORK/lg.time"
    set -- $(usage "$WORK/lg.time")
    printf "%-8s %-14s %10s %12s %14s %10s\n" "$protocol" bench-loadgen "$((RATE * DURATION))" "$1" "$(awk -v c="$1" -v n="$((RATE * DURATION))" 'BEGIN{printf "%.1f", c*1e6/n}')" "$2"
done
