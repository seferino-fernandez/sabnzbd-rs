#!/usr/bin/env bash
# Throwaway SABnzbd capture rig. See ../captures/README.md.
#
#   rig.sh capture   recreate all captures from fresh state and tear down
#   rig.sh integration   run core's live suite and tear down
#   rig.sh settings-table   regenerate core's settings table
#   rig.sh up        start a FRESH SABnzbd 5.1.3 and the fake news server
#   rig.sh down      stop both and delete all rig state
#   rig.sh stop      stop SABnzbd only (state kept, for editing sabnzbd.ini)
#   rig.sh start     start SABnzbd again and wait for the API
#   rig.sh ini K V   set `K = V` in the stopped instance's sabnzbd.ini
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
export RIG_STATE="${RIG_STATE:-$here/.state}"
export RIG_PORT="${RIG_PORT:-18080}"
RIG_UID="$(id -u)"
RIG_GID="$(id -g)"
export RIG_UID RIG_GID
image="lscr.io/linuxserver/sabnzbd:5.1.3-ls282@sha256:d225bbab93f54784c115a3b1d89711e469b1969c9f32aa6ebb11fb03b5804431"
compose=(docker compose -f "$here/compose.yaml")

wait_api() {
	for _ in $(seq 1 60); do
		if "$@" curl --noproxy '*' -fsS -m 2 "http://127.0.0.1:$RIG_PORT/api?mode=version" >/dev/null 2>&1; then
			return 0
		fi
		sleep 1
	done
	echo "SABnzbd did not answer on port $RIG_PORT" >&2
	return 1
}

make_payload() {
	mkdir -p "$RIG_STATE/payload" "$RIG_STATE/nzb" "$RIG_STATE/config"
	if [ ! -f "$RIG_STATE/payload/pack.7z" ]; then
		# A 7z archive of a seeded random file, plus a par2 set that can repair it.
		docker run --rm --network none --user "$RIG_UID:$RIG_GID" -w /tmp \
			--entrypoint sh "$image" -ec '
				python3 -c "import random; open(\"Rig.Pack.Inner.mkv\",\"wb\").write(random.Random(4).randbytes(700*1024))"
				7z a -bso0 -bsp0 pack.7z Rig.Pack.Inner.mkv >&2
				rm Rig.Pack.Inner.mkv
				par2 create -q -q -s65536 -r40 -n2 pack.7z.par2 pack.7z >&2
				tar -cf - pack.7z*
			' | tar -xf - -C "$RIG_STATE/payload"
	fi
	python3 "$here/make_rig.py" "$RIG_STATE"
}

cleanup_live() {
	local result=$? cleanup_result=0
	"${compose[@]}" down -v --rmi local --remove-orphans || cleanup_result=$?
	rm -rf "$RIG_STATE" || cleanup_result=$?
	exit "$((result != 0 ? result : cleanup_result))"
}

# The keys in this output belong to an instance that is about to be deleted.
report_live_failure() {
	{
		echo "=== SABnzbd container ==="
		"${compose[@]}" ps --all sabnzbd
		"${compose[@]}" logs --no-log-prefix sabnzbd
		echo "=== SABnzbd log ==="
		"${compose[@]}" cp sabnzbd:/config/logs/sabnzbd.log - | tar -xOf -
	} >&2
}

case "${1:-}" in
capture)
	trap '"$here/rig.sh" down' EXIT
	"$here/rig.sh" up
	PYTHONDONTWRITEBYTECODE=1 python3 -u "$here/capture.py" fresh setup gates errors queue files history status config resets odd control locked silent exposed
	;;
integration)
	# The capture project, its state, and the maintainer's port are independent.
	RIG_STATE="$(mktemp -d "$here/.live-XXXXXXXX")"
	export RIG_PORT=0
	RUST_VERSION="$(sed -n 's/^channel = "\([^"]*\)"/\1/p' "$here/../rust-toolchain.toml")"
	export RUST_VERSION
	project="${RIG_STATE##*.live-}"
	compose+=(-f "$here/compose.live.yaml" -p "sabnzbd-live-${project,,}" --profile live)
	trap cleanup_live EXIT
	trap 'exit 130' INT
	trap 'exit 143' TERM
	make_payload
	"${compose[@]}" build suite
	services=(sabnzbd fakenews api-port https-port)
	"${compose[@]}" create "${services[@]}"
	"${compose[@]}" cp "$here/scripts" sabnzbd:/scripts
	"${compose[@]}" cp "$here/fake_news.py" fakenews:/fake_news.py
	"${compose[@]}" cp "$RIG_STATE/nzb/." sabnzbd:/nzb
	"${compose[@]}" start "${services[@]}"

	# A containerized caller has its own loopback. Probe inside the rig.
	RIG_PORT=8080 wait_api "${compose[@]}" exec -T api-port
	"${compose[@]}" stop sabnzbd
	"${compose[@]}" run --rm -T --no-deps --user "$RIG_UID:$RIG_GID" --entrypoint python3 sabnzbd - <<'PY'
from configobj import ConfigObj

config = ConfigObj("/config/sabnzbd.ini", encoding="utf-8")
config["misc"]["enable_https"] = 1
config["misc"]["https_port"] = 9090
config["misc"]["script_dir"] = "/scripts"
config["misc"]["history_limit"] = 1
# Both servers stay disabled, so the suite never downloads anything.
server = {"host": "fakenews", "port": 1119, "enable": 0}
config["servers"] = {
    "fakenews": {"name": "fakenews", **server},
    "saved-password": {"name": "saved-password", "username": "rig-user", "password": "wrong", **server},
}
config.write()
PY
	"${compose[@]}" start sabnzbd
	RIG_PORT=8080 wait_api "${compose[@]}" exec -T api-port
	marker="$(python3 -c 'import secrets; print(secrets.token_hex(32))')"
	# The shell inside the container expands the marker argument.
	# shellcheck disable=SC2016
	printf '%s' "$marker" | "${compose[@]}" exec -T sabnzbd sh -c 'cat > "/app/sabnzbd/interfaces/Glitter/templates/static/live-$1.txt"' sh "$marker"
	if printf '%s' "$marker" | "${compose[@]}" run --rm -T --no-deps suite; then
		exit 0
	else
		suite_result=${PIPESTATUS[1]}
		if (( suite_result != 0 )); then
			report_live_failure || true
		fi
		exit "$suite_result"
	fi
	;;
settings-table)
	docker run --rm --network none --entrypoint cat "$image" /app/sabnzbd/sabnzbd/cfg.py |
		python3 "$here/settings_table.py"
	;;
up)
	"${compose[@]}" down -v --remove-orphans >/dev/null 2>&1 || true
	rm -rf "$RIG_STATE"
	make_payload
	"${compose[@]}" up -d
	wait_api
	echo "Capture rig ready on 127.0.0.1:$RIG_PORT"
	;;
down)
	"${compose[@]}" down -v --remove-orphans
	rm -rf "$RIG_STATE"
	;;
stop)
	"${compose[@]}" stop sabnzbd
	;;
start)
	"${compose[@]}" start sabnzbd
	wait_api
	;;
ini)
	sed -i "s|^$2 = .*|$2 = $3|" "$RIG_STATE/config/sabnzbd.ini"
	grep -n "^$2 = " "$RIG_STATE/config/sabnzbd.ini"
	;;
*)
	sed -n '2,11p' "$0"
	exit 2
	;;
esac
