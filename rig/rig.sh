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

report_live_failure() {
	python3 - "$RIG_STATE/initial-keys" "${compose[@]}" >&2 <<'PY'
import os
from pathlib import Path
import re
import subprocess
import sys


def read(*command, merge_stderr=False):
    return subprocess.run(command, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT if merge_stderr else subprocess.PIPE)


def keys_from(ini):
    return dict(re.findall(rb"^(api_key|nzb_key) = ([^\r\n]+)", ini, re.M))


initial_keys, *compose = sys.argv[1:]
keys = set(keys_from(Path(initial_keys).read_bytes()).values())
volume = [*compose, "run", "--rm", "-T", "--no-deps", "--user", f"{os.getuid()}:{os.getgid()}"]
lookup = read(*compose, "ps", "--all", "--quiet", "sabnzbd")
container = lookup.stdout.strip()
if lookup.returncode or not container:
    missing = lookup.stderr.strip() or b"Compose found no sabnzbd container"
    state = output = subprocess.CompletedProcess(lookup.args, 1, b"", missing)
else:
    state = read("docker", "inspect", "--format",
                 "status={{.State.Status}} exit_code={{.State.ExitCode}} started_at={{.State.StartedAt}}",
                 container)
    output = read("docker", "logs", "--tail", "80", container, merge_stderr=True)

# Read the volume independently so it is available even after SABnzbd exits.
ini = read(*volume, "--entrypoint", "cat", "sabnzbd", "/config/sabnzbd.ini")
log = read(*volume, "--entrypoint", "tail", "sabnzbd", "-n", "80", "/config/logs/sabnzbd.log")
current_keys = keys_from(ini.stdout) if ini.returncode == 0 else {}
keys.update(current_keys.values())


def emit(data):
    for key in keys:
        data = data.replace(key, b"<redacted>")
    sys.stderr.buffer.write(data.rstrip(b"\n") + b"\n")


def section(title, result, *, contains_logs=False):
    emit(b"--- " + title + b" ---")
    if result.returncode:
        emit(b"Read failed: " + (result.stderr or result.stdout or b"no error text"))
    elif contains_logs and len(current_keys) != 2:
        emit(b"Log withheld because the current keys could not be read for redaction.")
    elif result.stdout:
        emit(result.stdout)


emit(b"=== SABnzbd live suite failure ===")
if ini.returncode:
    emit(b"Could not read keys from sabnzbd.ini: " + ini.stderr)
elif len(current_keys) != 2:
    emit(b"Could not read both keys from sabnzbd.ini.")
section(b"SABnzbd container state", state)
section(b"SABnzbd container output (last 80 lines)", output, contains_logs=True)
section(b"SABnzbd instance log (last 80 lines)", log, contains_logs=True)
PY
}

case "${1:-}" in
capture)
	trap '"$here/rig.sh" down' EXIT
	"$here/rig.sh" up
	PYTHONDONTWRITEBYTECODE=1 python3 -u "$here/capture.py" fresh setup gates errors queue files history status config resets odd control locked silent exposed
	;;
integration | greeting-trial)
	if [[ $1 == greeting-trial ]]; then
		# Reserve stdout for the sample, including during EXIT cleanup.
		exec 3>&1 >&2
	fi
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
	if [[ $1 == integration ]]; then
		"${compose[@]}" build suite
	fi
	services=(sabnzbd fakenews api-port https-port)
	"${compose[@]}" create "${services[@]}"
	"${compose[@]}" cp "$here/scripts" sabnzbd:/scripts
	"${compose[@]}" cp "$here/fake_news.py" fakenews:/fake_news.py
	"${compose[@]}" cp "$RIG_STATE/payload" fakenews:/state/payload
	"${compose[@]}" cp "$RIG_STATE/nzb/." fakenews:/state/nzb
	"${compose[@]}" start "${services[@]}"

	# A containerized caller has its own loopback. Probe inside the rig.
	RIG_PORT=8080 wait_api "${compose[@]}" exec -T api-port
	"${compose[@]}" stop sabnzbd
	"${compose[@]}" run --rm -T --no-deps --user "$RIG_UID:$RIG_GID" --entrypoint python3 sabnzbd - > "$RIG_STATE/initial-keys" <<'PY'
from configobj import ConfigObj

config = ConfigObj("/config/sabnzbd.ini", encoding="utf-8")
config["misc"]["enable_https"] = 1
config["misc"]["https_port"] = 9090
config["misc"]["auto_disconnect"] = 0
# Resolve and bind the instance's live-network address in the connect worker,
# giving the downloader time to store its socket before the worker registers it.
config["misc"]["outgoing_nntp_ip"] = "live-nntp-source"
# A fast connect can miss socket registration until the server timeout expires.
# Use SABnzbd's minimum for this local server. The suite supplies the host and enables it.
config["servers"] = {"fakenews": {"enable": 0, "timeout": 20}}
config.write()
# The suite can rotate both keys. Keep the starting values to scrub older log lines.
for name in ("api_key", "nzb_key"):
    print(f"{name} = {config['misc'][name]}")
PY
	"${compose[@]}" start sabnzbd
	RIG_PORT=8080 wait_api "${compose[@]}" exec -T api-port
	if [[ $1 == greeting-trial ]]; then
		"${compose[@]}" exec -T sabnzbd python3 - --sample < "$here/check_greetings.py" >&3
		exit
	fi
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
