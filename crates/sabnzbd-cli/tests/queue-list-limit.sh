#!/usr/bin/env bash
# From the workspace root: bash crates/sabnzbd-cli/tests/queue-list-limit.sh target/debug/sabnzbd
# The largest recorded queue has 14 jobs. Exercise the default bound against a private rig.
set -euo pipefail
binary=$(realpath "${1:?supply the built sabnzbd binary}")
test -x "$binary"
scratch=$(mktemp -d)
export RIG_STATE="$scratch/rig" PYTHONDONTWRITEBYTECODE=1
export COMPOSE_PROJECT_NAME="sabnzbd-limit-${scratch##*.}"
COMPOSE_PROJECT_NAME=${COMPOSE_PROJECT_NAME,,}
RIG_PORT=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
export RIG_PORT
cleanup() {
    rig/rig.sh down
    rm -rf "$scratch"
}
trap cleanup EXIT
rig/rig.sh up
address=$(docker compose -f rig/compose.yaml port api-port 8080)
[[ "$address" == "127.0.0.1:$RIG_PORT" ]]
url="http://$address"
key=$(sed -n 's/^api_key = //p' "$RIG_STATE/config/sabnzbd.ini")
test -n "$key"
api() {
    curl --noproxy '*' -fsS "$url/api" -d "apikey=$key" -d output=json "$@"
}
api -d mode=pause | jq -e '.status' >/dev/null
for i in {1..51}; do
    api -d mode=addlocalfile -d name=/nzb/small.nzb -d "nzbname=List.$i" |
        jq -e '.status and (.nzo_ids | length == 1)' >/dev/null
done

check_page() {
    local count=$1 notice=$2
    shift 2
    env -i HOME="$scratch" TZ=UTC SABNZBD_API_KEY="$key" SABNZBD_BASE_URL="$url" \
        "$binary" queue list -q --output json "$@" >"$scratch/jobs" 2>"$scratch/notice"
    jq -e --argjson count "$count" '(.jobs | length) == $count and .jobs_matching_search == 51' "$scratch/jobs" >/dev/null
    if [[ -n $notice ]]; then
        diff -u <(echo "$notice") "$scratch/notice"
    else
        test ! -s "$scratch/notice"
    fi
}
check_page 50 'sabnzbd: showed 50 of 51 jobs; use --all for the rest'
check_page 50 'sabnzbd: showed 50 jobs; there may be more; use --all for the rest' --category '*'
check_page 50 'sabnzbd: showed 50 jobs; there may be more; use --all for the rest' --priority normal
check_page 50 '' --start 1
check_page 50 '' --limit 50
check_page 51 '' --all
