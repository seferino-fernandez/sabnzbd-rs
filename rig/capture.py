#!/usr/bin/env python3
"""Capture raw SABnzbd API exchanges from the throwaway rig.

    capture.py PHASE [PHASE ...]
    capture.py --index-only

Phases live in `phases.py`. Each phase rewrites one directory under
`../captures/`; every exchange becomes two files:

    NN-slug.http    the request and the response head, curl -v style
    NN-slug.<ext>   the response body, byte for byte (absent when empty)

Standard library only. The target is always 127.0.0.1:$RIG_PORT; never
point this at a real instance.
"""

import gzip
import http.client
import json
import os
import shutil
import subprocess
import sys
import time
import urllib.parse
from pathlib import Path

from recording import KEY_FIELDS, RecordedKeys

HERE = os.path.dirname(os.path.abspath(__file__))
STATE = os.environ.get("RIG_STATE", os.path.join(HERE, ".state"))
PORT = int(os.environ.get("RIG_PORT", "18080"))
OUT = os.path.join(os.path.dirname(HERE), "captures")
INI = os.path.join(STATE, "config", "sabnzbd.ini")
NZB_DIR = os.path.join(STATE, "nzb")
BOUNDARY = "----rig-capture-boundary"
EXTENSIONS = {
    "application/json": "json",
    "text/html": "html",
    "text/plain": "txt",
    "text/xml": "xml",
    "application/xml": "xml",
}


class Reply:
    def __init__(self, status, reason, headers, body):
        self.status, self.reason, self.headers, self.body = status, reason, headers, body

    def header(self, name):
        for key, value in self.headers:
            if key.lower() == name.lower():
                return value
        return ""

    @property
    def json(self):
        try:
            return json.loads(self.body)
        except ValueError:
            return None


class Rig:
    def __init__(self):
        self.state = STATE
        self.keys = {}
        published = subprocess.check_output(
            ["docker", "compose", "-f", os.path.join(HERE, "compose.yaml"), "port", "api-port", "8080"], text=True
        ).strip()
        if published != f"127.0.0.1:{PORT}":
            raise ValueError(f"rig relay is published on {published!r}, expected 127.0.0.1:{PORT}")
        self.recorded_keys = RecordedKeys(Path(STATE) / "recorded-keys")
        self.group = None
        self.count = 0
        self.read_keys()

    # ---- rig control -------------------------------------------------

    def read_keys(self):
        with open(INI, encoding="utf-8") as handle:
            for line in handle:
                if line.startswith("api_key = "):
                    self.keys["api"] = line.split(" = ", 1)[1].strip()
                elif line.startswith("nzb_key = "):
                    self.keys["nzb"] = line.split(" = ", 1)[1].strip()
        for kind in KEY_FIELDS:
            self.recorded_keys.remember(kind, self.keys[kind])
        self.keys["wrong"] = "incorrect-rig-key"

    def rig(self, *args):
        subprocess.run([os.path.join(HERE, "rig.sh"), *args], check=True, stdout=subprocess.DEVNULL)

    def begin(self, group):
        self.group, self.count = group, 0
        shutil.rmtree(os.path.join(OUT, group), ignore_errors=True)
        os.makedirs(os.path.join(OUT, group))
        print(f"== {group}")

    # ---- request building --------------------------------------------

    def pairs(self, mode, name, p, key, output):
        pairs = []
        if mode is not None:
            pairs.append(("mode", mode))
        if name is not None:
            pairs.append(("name", name))
        pairs.extend(p.items() if isinstance(p, dict) else (p or []))
        if output is not None:
            pairs.append(("output", output))
        if key is not None:
            pairs.append(("apikey", self.keys.get(key, key)))
        return [(k, str(v)) for k, v in pairs]

    def request(self, mode=None, name=None, p=None, *, key="api", output="json", via="query",
                method=None, path="/api", headers=None, files=None, query=None, body=None, skip_host=False):
        """Build (method, target, headers, body_bytes, body_text_for_the_record)."""
        pairs = self.pairs(mode, name, p, key, output)
        sent = [("User-Agent", "sabnzbd-rs-captures")]
        shown = ""
        if via == "query":
            query = pairs + list(query or [])
        elif via == "form":
            body = urllib.parse.urlencode(pairs).encode()
            shown = body.decode()
            sent.append(("Content-Type", "application/x-www-form-urlencoded"))
        elif via == "multipart":
            chunks, lines = [], []
            for key_, value in pairs:
                part = f'--{BOUNDARY}\r\nContent-Disposition: form-data; name="{key_}"\r\n\r\n{value}\r\n'
                chunks.append(part.encode())
                lines.append(part)
            for field, filename, data in files or []:
                head = (f'--{BOUNDARY}\r\nContent-Disposition: form-data; name="{field}"; '
                        f'filename="{filename}"\r\nContent-Type: application/octet-stream\r\n\r\n')
                chunks.append(head.encode() + data + b"\r\n")
                lines.append(f"{head}<{len(data)} bytes: rig NZB file {filename}>\r\n")
            chunks.append(f"--{BOUNDARY}--\r\n".encode())
            lines.append(f"--{BOUNDARY}--\r\n")
            body = b"".join(chunks)
            shown = "".join(lines)
            sent.append(("Content-Type", f"multipart/form-data; boundary={BOUNDARY}"))
        elif via == "raw":
            shown = (body or b"").decode("utf-8", "replace")
        target = path
        if query:
            target += "?" + urllib.parse.urlencode(query)
        sent.extend(headers or [])
        if body is not None:
            sent.append(("Content-Length", str(len(body))))
        return method or ("GET" if via == "query" else "POST"), target, sent, body, shown, skip_host

    def send(self, method, target, headers, body, _shown=None, skip_host=False):
        conn = http.client.HTTPConnection("127.0.0.1", PORT, timeout=180)
        try:
            conn.putrequest(method, target, skip_host=skip_host, skip_accept_encoding=True)
            for key, value in headers:
                conn.putheader(key, value)
            conn.endheaders(body)
            response = conn.getresponse()
            cut_short = ""
            try:
                data = response.read()
            except http.client.IncompleteRead as error:
                data = error.partial
                cut_short = f"connection closed after {len(data)} of {len(data) + (error.expected or 0)} body bytes"
            reply = Reply(response.status, response.reason, response.getheaders(), data)
            reply.cut_short = cut_short
            return reply
        finally:
            conn.close()

    # ---- the two verbs phases use ------------------------------------

    def quiet(self, mode=None, name=None, p=None, **kw):
        """Call without recording; returns the parsed JSON (or None)."""
        return self.send(*self.request(mode, name, p, **kw)).json

    def cap(self, slug, mode=None, name=None, p=None, note="", **kw):
        """Call and record the exchange under the current group."""
        built = self.request(mode, name, p, **kw)
        method, target, headers, _body, shown, skip_host = built
        reply = self.send(*built)
        self.count += 1
        stem = f"{self.count:02}-{slug}"
        content_type = reply.header("Content-Type").split(";")[0].strip().lower()
        extension = EXTENSIONS.get(content_type, "bin")
        if reply.header("Content-Encoding"):
            extension += "." + reply.header("Content-Encoding")
        body_ref = "(empty)"
        if mode == "config" and name in ("set_apikey", "set_nzbkey") and isinstance(reply.json, dict):
            kind = "api" if name == "set_apikey" else "nzb"
            field = kind + "key"
            if field in reply.json:
                self.recorded_keys.remember(kind, reply.json[field])
        stored = self.recorded_keys.body(reply.body, reply.header("Content-Encoding"))
        if reply.body:
            body_ref = f"{stem}.{extension} ({len(reply.body)} bytes)"
            if reply.header("Content-Disposition").startswith("attachment"):
                # A downloaded file (the server log): third-party text, stored compressed so
                # that the repository's spelling gate does not read it as our prose.
                extension += ".gz"
                stored = gzip.compress(stored, mtime=0)
                body_ref = f"{stem}.{extension} ({len(reply.body)} bytes, stored gzip-compressed)"
            with open(os.path.join(OUT, self.group, f"{stem}.{extension}"), "wb") as handle:
                handle.write(stored)
        if getattr(reply, "cut_short", ""):
            body_ref += f"; {reply.cut_short}"
        call = mode or "(no mode)"
        if name and mode in ("config", "queue", "history", "warnings", "status", "move_nzf_bulk"):
            call += "/" + name
        lines = [f"# call: {call}", f"# note: {note}", f"# body: {body_ref}", "", f"> {method} {target} HTTP/1.1"]
        if not skip_host:
            lines.append(f"> Host: 127.0.0.1:{PORT}")
        lines += [f"> {k}: {v}" for k, v in headers]
        lines.append(">")
        lines += [f"> {line}".rstrip() for line in shown.splitlines()]
        lines += ["", f"< HTTP/1.1 {reply.status} {reply.reason}"]
        lines += [f"< {k}: {v}" for k, v in reply.headers]
        with open(os.path.join(OUT, self.group, f"{stem}.http"), "wb") as handle:
            handle.write(self.recorded_keys.scrub(("\n".join(lines) + "\n").encode()))
        print(f"{stem:<44} {reply.status} {content_type:<18} {len(reply.body):>6}")
        return reply

    def wait(self, what, check, timeout=120, every=1.0):
        deadline = time.time() + timeout
        while time.time() < deadline:
            value = check()
            if value:
                return value
            time.sleep(every)
        print(f"!! timed out waiting for {what}")
        return None

    # ---- job helpers --------------------------------------------------

    def nzb(self, filename):
        with open(os.path.join(NZB_DIR, filename), "rb") as handle:
            return handle.read()

    def upload(self, filename, field="name", as_name=None):
        return [(field, as_name or filename, self.nzb(filename))]

    def add(self, filename, **options):
        """Quietly upload an NZB; returns the first new job id."""
        reply = self.quiet("addfile", p=options, via="multipart", files=self.upload(filename))
        if not reply or not reply.get("nzo_ids"):
            print(f"!! add {filename} failed: {reply}")
            return None
        return reply["nzo_ids"][0]

    def slots(self):
        return self.quiet("queue", p={"limit": 0})["queue"]["slots"]

    def history(self, **p):
        return self.quiet("history", p={"limit": 500, **p})["history"]["slots"]

    def slot(self, nzo_id):
        return next((s for s in self.slots() if s["nzo_id"] == nzo_id), None)

    def entry(self, nzo_id):
        return next((s for s in self.history() if s["nzo_id"] == nzo_id), None)

    def finished(self, nzo_ids, timeout=180):
        """Wait until every id is Completed or Failed in history."""
        def check():
            done = {s["nzo_id"] for s in self.history() if s["status"] in ("Completed", "Failed")}
            return all(i in done for i in nzo_ids)
        return self.wait(f"{len(nzo_ids)} jobs to finish", check, timeout)

    def clean(self):
        """Empty the queue, the history and the archive, and undo pauses and limits."""
        self.quiet("queue", "delete", {"value": "all", "del_files": 1})
        self.wait("post-processing to drain", lambda: not self.quiet("history")["history"]["ppslots"], 240)
        for archive in (0, 1):
            self.quiet("history", "delete", {"value": "all", "archive": archive, "del_files": 1})
        self.quiet("history", "delete", {"value": "all", "archive": 0, "del_files": 1})
        self.quiet("config", "set_pause", {"value": 0})
        self.quiet("config", "speedlimit", {"value": 0})
        self.quiet("resume_pp")
        self.quiet("resume")


def write_index():
    rows = []
    for group in sorted(os.listdir(OUT)):
        directory = os.path.join(OUT, group)
        if not os.path.isdir(directory):
            continue
        for filename in sorted(n for n in os.listdir(directory) if n.endswith(".http")):
            note = request = status = body = call = ""
            with open(os.path.join(directory, filename), encoding="utf-8") as handle:
                for line in handle:
                    line = line.rstrip("\n")
                    if line.startswith("# call: "):
                        call = line[8:]
                    elif line.startswith("# note: "):
                        note = line[8:]
                    elif line.startswith("# body: "):
                        body = line[8:]
                    elif line.startswith("> ") and not request:
                        request = line[2:].rsplit(" ", 1)[0]
                    elif line.startswith("< ") and not status:
                        status = line[2:].split(" ", 2)[1]
            if not call:
                raise ValueError(f"{group}/{filename} is missing its call label")
            request = request.replace("|", "\\|")
            if len(request) > 150:
                request = request[: request.rfind("&", 0, 150)] + "&..."
            rows.append(f"| [{group}/{filename[:-5]}]({group}/{filename}) | `{call}` | `{request}` | {status} | {body} | {note} |")
    with open(os.path.join(OUT, "INDEX.md"), "w", encoding="utf-8") as handle:
        handle.write("# Capture index\n\nGenerated by `rig/capture.py`. One row per exchange, in capture order.\n\n")
        handle.write("| Capture | Call | Request | HTTP | Body | Note |\n|---|---|---|---|---|---|\n")
        handle.write("\n".join(rows) + "\n")
    print(f"index: {len(rows)} captures")


def main():
    names = sys.argv[1:]
    if names == ["--index-only"]:
        write_index()
        return

    import phases

    if not names:
        sys.exit("usage: capture.py --index-only | PHASE [PHASE ...]\nphases: " + " ".join(phases.PHASES))
    rig = Rig()
    for name in names:
        phases.PHASES[name](rig)
    write_index()


if __name__ == "__main__":
    main()
