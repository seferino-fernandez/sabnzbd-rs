#!/usr/bin/env python3
"""Count persistent unread NNTP greetings during cold starts of the live rig."""

import argparse
import json
import re
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import ProxyHandler, build_opener


def unread_sockets():
    """Established client sockets with only the 20-byte greeting queued."""
    sockets = set()
    for table in ("tcp", "tcp6"):
        rows = Path("/proc/net", table).read_text().splitlines()[1:]
        for row in rows:
            local, peer, state, queues = row.split()[1:5]
            # /proc encodes the peer port and the transmit:receive queues in hex.
            if peer.endswith(":045F") and state == "01" and queues == "00000000:00000014":
                sockets.add((local, peer))
    return sockets


def sample():
    key = re.search(r"^api_key = (.+)$", Path("/config/sabnzbd.ini").read_text(), re.M)[1]

    loopback = build_opener(ProxyHandler({}))

    def call(mode, **fields):
        form = urlencode(dict(mode=mode, apikey=key, output="json", **fields)).encode()
        with loopback.open("http://127.0.0.1:8080/api", form, timeout=5) as response:
            body = json.load(response)
        if body.get("status") is False:
            raise RuntimeError(f"SABnzbd refused {mode}")
        return body

    reply = call(
        "set_config", section="servers", name="fakenews", host="fakenews",
        port=1119, connections=2, ssl=0, enable=1,
    )
    [server] = reply["config"]["servers"]
    ids = set()
    for name in ("tiny-01", "small"):
        reply = call(
            "addlocalfile", name=f"/nzb/{name}.nzb", nzbname=f"probe-{name}", script="None",
        )
        [added] = reply["nzo_ids"]
        ids.add(added)
    if len(ids) != 2:
        raise RuntimeError("expected two distinct seeded job IDs")

    start = time.monotonic()
    first_seen = {}
    longest = 0.0
    both_unread = 0.0
    completed = None
    while True:
        sockets = unread_sockets()
        now = time.monotonic()
        first_seen = {sock: first_seen.get(sock, now) for sock in sockets}
        if sockets:
            longest = max(longest, now - min(first_seen.values()))
        if len(sockets) == 2:
            both_unread = max(both_unread, now - max(first_seen.values()))
        if completed is None:
            history = call("history", nzo_ids=",".join(ids), status="Completed")["history"]
            if {job["nzo_id"] for job in history["slots"]} == ids and not int(history["ppslots"]):
                completed = time.monotonic() - start
        if completed is not None and not sockets:
            break
        if now - start >= 75:
            break
        time.sleep(0.25)
    print(json.dumps({
        "timeout": server["timeout"],
        "unread": longest,
        "both_unread": both_unread,
        "completed": completed,
        "still_unread": bool(sockets),
    }))


def trials():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", type=int)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("runs must be positive")
    # The 45-second cutoff mirrors HISTORY_TIMEOUT in crates/sabnzbd-core/tests/live/wait.rs.
    affected = both = missed = 0
    rig = Path(__file__).resolve().with_name("rig.sh")
    for trial in range(1, args.runs + 1):
        data = json.loads(subprocess.check_output([rig, "greeting-trial"]))
        longest = data["unread"]
        completed = data["completed"]
        affected += longest >= 1
        both += data["both_unread"] >= 1
        missed += completed is None or completed > 45
        duration = "incomplete at cutoff" if completed is None else f"{completed:.2f}s"
        suffix = " (still unread at cutoff)" if data["still_unread"] else ""
        print(f"trial {trial}: timeout {data['timeout']}s, two jobs {duration}, "
              f"longest observed unread {longest:.2f}s{suffix}, "
              f"both unread {data['both_unread']:.2f}s", flush=True)
    print(f"{affected}/{args.runs} trials with a greeting unread for at least 1s; "
          f"{both}/{args.runs} with both unread for at least 1s; {missed}/{args.runs} missed 45s")


if __name__ == "__main__":
    if sys.argv[0] == "-" and sys.argv[1:] == ["--sample"]:
        sample()
    else:
        trials()
