#!/usr/bin/env python3
"""Fake news server for the capture rig.

NNTP on port 1119 and an NZB web host on port 8000, standard library only.

The NNTP side needs no state: everything it must know about an article is
encoded in the message id, which `make_rig.py` writes into the NZB files:

    <BEHAVIOUR-PART-TOTAL-PARTSIZE-FILE@rig.invalid>

    BEHAVIOUR  ok      serve the article
               gone    answer 430 (no such article)
               slowN   sleep N seconds, then serve the article
    PART       1-based part number
    TOTAL      number of parts of the file
    PARTSIZE   bytes per part (the last part may be shorter)
    FILE       file name inside PAYLOAD_DIR

Any other message id answers 430.

The HTTP side serves:

    /nzb/NAME          the file NAME from NZB_DIR
    /slow/SECS/NAME    the same, after sleeping SECS seconds
    /status/CODE       an empty response with that status code
"""

import binascii
import http.server
import os
import socketserver
import threading
import time

PAYLOAD_DIR = os.environ.get("PAYLOAD_DIR", "payload")
NZB_DIR = os.environ.get("NZB_DIR", "nzb")
NNTP_PORT = int(os.environ.get("NNTP_PORT", "1119"))
HTTP_PORT = int(os.environ.get("HTTP_PORT", "8000"))
GREETING_DELAY = float(os.environ.get("NNTP_GREETING_DELAY", "0"))
LINE_LENGTH = 128
# Escaped beyond the yEnc minimum (NUL, LF, CR, '=') so that no line can start
# with a dot or carry leading or trailing whitespace.
ESCAPED = {0x00, 0x09, 0x0A, 0x0D, 0x20, 0x2E, 0x3D}


def yenc_lines(data):
    """Encode `data` as a list of yEnc body lines."""
    out = []
    line = bytearray()
    for byte in data:
        encoded = (byte + 42) & 0xFF
        if encoded in ESCAPED:
            line.append(0x3D)
            line.append((encoded + 64) & 0xFF)
        else:
            line.append(encoded)
        if len(line) >= LINE_LENGTH:
            out.append(bytes(line))
            line = bytearray()
    if line:
        out.append(bytes(line))
    return out


def article_body(message_id):
    """Return (delay_seconds, body_lines), or None when the article is absent."""
    try:
        local, domain = message_id.strip("<>").split("@", 1)
        behaviour, part, total, part_size, name = local.split("-", 4)
        part, total, part_size = int(part), int(total), int(part_size)
    except ValueError:
        return None
    if domain != "rig.invalid" or behaviour == "gone" or "/" in name:
        return None
    delay = 0
    if behaviour.startswith("slow"):
        delay = int(behaviour[4:] or 1)
    elif behaviour != "ok":
        return None
    path = os.path.join(PAYLOAD_DIR, name)
    if not os.path.isfile(path):
        return None
    file_size = os.path.getsize(path)
    begin = (part - 1) * part_size
    with open(path, "rb") as handle:
        handle.seek(begin)
        data = handle.read(part_size)
    if not data:
        return None
    crc = binascii.crc32(data) & 0xFFFFFFFF
    lines = [
        f"=ybegin part={part} total={total} line={LINE_LENGTH} size={file_size} name={name}".encode(),
        f"=ypart begin={begin + 1} end={begin + len(data)}".encode(),
        *yenc_lines(data),
        f"=yend size={len(data)} part={part} pcrc32={crc:08x}".encode(),
    ]
    return delay, lines


class NntpHandler(socketserver.StreamRequestHandler):
    def send(self, *lines):
        self.wfile.write(b"".join(line + b"\r\n" for line in lines))
        self.wfile.flush()

    def handle(self):
        if GREETING_DELAY:
            time.sleep(GREETING_DELAY)
        self.send(b"200 fakenews ready")
        while True:
            raw = self.rfile.readline()
            if not raw:
                return
            words = raw.decode("utf-8", "replace").strip().split()
            if not words:
                continue
            command = words[0].upper()
            argument = words[-1] if len(words) > 1 else ""
            if command == "QUIT":
                self.send(b"205 bye")
                return
            if command == "AUTHINFO":
                if words[1].upper() == "USER":
                    self.send(b"381 password required")
                elif argument == "wrong":
                    self.send(b"481 authentication failed")
                else:
                    self.send(b"281 authentication accepted")
            elif command == "CAPABILITIES":
                self.send(b"101 capability list:", b"VERSION 2", b"READER", b".")
            elif command == "MODE":
                self.send(b"200 reader mode")
            elif command == "DATE":
                self.send(time.strftime("111 %Y%m%d%H%M%S", time.gmtime()).encode())
            elif command == "GROUP":
                self.send(f"211 1 1 1 {argument}".encode())
            elif command in ("STAT", "HEAD", "BODY", "ARTICLE"):
                self.article(command, argument)
            else:
                self.send(b"500 unknown command")

    def article(self, command, message_id):
        found = article_body(message_id)
        if found is None:
            self.send(b"430 no such article")
            return
        delay, body = found
        if delay:
            time.sleep(delay)
        if command == "STAT":
            self.send(f"223 0 {message_id}".encode())
            return
        headers = [
            b"From: rig@rig.invalid",
            b"Newsgroups: alt.binaries.rig",
            b"Subject: rig article",
            f"Message-ID: {message_id}".encode(),
        ]
        if command == "HEAD":
            self.send(f"221 0 {message_id}".encode(), *headers, b".")
        elif command == "BODY":
            self.send(f"222 0 {message_id}".encode(), *body, b".")
        else:
            self.send(f"220 0 {message_id}".encode(), *headers, b"", *body, b".")


class HttpHandler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        parts = self.path.split("?", 1)[0].strip("/").split("/")
        if parts[0] == "status" and len(parts) == 2 and parts[1].isdigit():
            self.send_response(int(parts[1]))
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if parts[0] == "slow" and len(parts) == 3 and parts[1].isdigit():
            time.sleep(int(parts[1]))
            parts = ["nzb", parts[2]]
        path = os.path.join(NZB_DIR, parts[-1])
        if parts[0] != "nzb" or len(parts) != 2 or not os.path.isfile(path):
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        with open(path, "rb") as handle:
            data = handle.read()
        self.send_response(200)
        self.send_header("Content-Type", "application/x-nzb")
        self.send_header("Content-Disposition", f'attachment; filename="{parts[-1]}"')
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass


class Threaded(socketserver.ThreadingMixIn, socketserver.TCPServer):
    allow_reuse_address = True
    daemon_threads = True


def main():
    web = Threaded(("0.0.0.0", HTTP_PORT), HttpHandler)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    with Threaded(("0.0.0.0", NNTP_PORT), NntpHandler) as news:
        print(f"fakenews: NNTP on {NNTP_PORT}, HTTP on {HTTP_PORT}", flush=True)
        news.serve_forever()


if __name__ == "__main__":
    main()
