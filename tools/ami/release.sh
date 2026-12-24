#!/bin/bash
# Build one private candidate and exercise that exact AMI on both sizes.
set -euo pipefail
if [[ $# != 4 ]]; then
    echo "Usage: $0 VERSION AWS_ACCOUNT_ID BT_EXECUTABLE NEW_EVIDENCE_DIRECTORY" >&2
    exit 2
fi
version=$1
account=$2
client=$3
out=$4
here=$(cd "$(dirname "$0")" && pwd)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && $account =~ ^[0-9]{12}$ ]] || exit 2
if [[ $("$client" --version) != "bt $version" ]]; then
    echo "Use a matching bt $version controller" >&2
    exit 1
fi
umask 077
mkdir "$out"
args=("$version" --account "$account" --client "$client")
python3 -B "$here/build.py" "${args[@]}" --test-size c8g.medium --output "$out/c8g"
test -f "$out/c8g/PASS"
python3 -B "$here/build.py" "${args[@]}" --test-size t4g.medium --output "$out/t4g" \
    --retest "$out/c8g/ledger.json"
test -f "$out/t4g/PASS"
touch "$out/PASS"
