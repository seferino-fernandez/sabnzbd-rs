#!/usr/bin/env python3
"""Generate the payload files and NZB files the capture rig needs.

    make_rig.py STATE_DIR

Writes STATE_DIR/payload (what the fake news server serves) and STATE_DIR/nzb
(what gets added to SABnzbd). Everything is deterministic except `fresh.nzb`,
whose article dates are "now" so the propagation delay holds it.

`pack.7z` and its par2 set must already exist in STATE_DIR/payload; `rig.sh`
creates them with the 7z and par2 binaries inside the SABnzbd image.
"""

import io
import os
import random
import sys
import time
import zipfile
from xml.sax.saxutils import escape

from recording import SECRETS

OLD_DATE = 1_700_000_000  # 2023-11-14, far outside any propagation delay


def payload(directory, name, size, seed):
    path = os.path.join(directory, name)
    if not os.path.exists(path):
        with open(path, "wb") as handle:
            handle.write(random.Random(seed).randbytes(size))


def nzb(payload_dir, files, *, behaviour="ok", gone=(), part_size=65536, date=OLD_DATE, password=None):
    """Build an NZB for `files`. `gone` holds (file, part) pairs answered with 430."""
    out = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        '<!DOCTYPE nzb PUBLIC "-//newzBin//DTD NZB 1.1//EN" "http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd">',
        '<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">',
    ]
    if password:
        out.append(f'<head><meta type="password">{escape(password)}</meta></head>')
    for index, name in enumerate(files, 1):
        size = os.path.getsize(os.path.join(payload_dir, name))
        total = max(1, -(-size // part_size))
        subject = escape(f'[{index}/{len(files)}] - "{name}" yEnc (1/{total})', {'"': "&quot;"})
        out.append(f'<file poster="rig@rig.invalid" date="{date}" subject="{subject}">')
        out.append("<groups><group>alt.binaries.rig</group></groups><segments>")
        for part in range(1, total + 1):
            length = min(part_size, size - (part - 1) * part_size)
            kind = "gone" if behaviour == "gone" or (name, part) in gone else behaviour
            message_id = f"{kind}-{part}-{total}-{part_size}-{name}@rig.invalid"
            out.append(f'<segment bytes="{length}" number="{part}">{escape(message_id)}</segment>')
        out.append("</segments></file>")
    out.append("</nzb>")
    return "\n".join(out).encode() + b"\n"


def main():
    state = sys.argv[1]
    payload_dir = os.path.join(state, "payload")
    nzb_dir = os.path.join(state, "nzb")
    os.makedirs(payload_dir, exist_ok=True)
    os.makedirs(nzb_dir, exist_ok=True)

    payload(payload_dir, "tiny.bin", 20 * 1024, 1)
    payload(payload_dir, "small.bin", 200 * 1024, 2)
    payload(payload_dir, "medium.bin", 3 * 1024 * 1024, 3)

    pack = sorted(n for n in os.listdir(payload_dir) if n.startswith("pack.7z"))
    if "pack.7z" not in pack:
        sys.exit("pack.7z is missing from the payload directory; run rig.sh payload first")
    # Main archive first, then the index par2, then the recovery volumes.
    pack.sort(key=lambda n: (n != "pack.7z", "vol" in n, n))

    slow = {"behaviour": "slow4", "part_size": 32768}
    books = {f"tiny-{n:02}.nzb": nzb(payload_dir, ["tiny.bin"]) for n in range(1, 13)}
    books.update(
        {
            "small.nzb": nzb(payload_dir, ["small.bin"]),
            "gone.nzb": nzb(payload_dir, ["small.bin"], behaviour="gone"),
            "gone-2.nzb": nzb(payload_dir, ["small.bin", "tiny.bin"], behaviour="gone"),
            "password.nzb": nzb(payload_dir, ["small.bin"], password=SECRETS["other"]["metadata_password"]),
            "pack.nzb": nzb(payload_dir, pack),
            "pack-damaged.nzb": nzb(payload_dir, pack, gone={("pack.7z", 2)}),
            "pack-slow.nzb": nzb(payload_dir, pack, **slow),
            "fresh.nzb": nzb(payload_dir, ["medium.bin"], date=int(time.time()), **slow),
            "future.nzb": nzb(payload_dir, ["small.bin"], date=int(time.time()) + 2 * 86400),
            "empty.nzb": nzb(payload_dir, []),
            "garbage.nzb": b"this is not an nzb file\n",
        }
    )
    for name in ("alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel"):
        books[f"slow-{name}.nzb"] = nzb(payload_dir, ["medium.bin"], **slow)

    bundle = io.BytesIO()
    with zipfile.ZipFile(bundle, "w") as archive:
        for name in ("slow-golf.nzb", "slow-hotel.nzb"):
            archive.writestr(zipfile.ZipInfo(name, (2023, 11, 14, 0, 0, 0)), books[name])
    books["bundle.zip"] = bundle.getvalue()

    for name, data in books.items():
        with open(os.path.join(nzb_dir, name), "wb") as handle:
            handle.write(data)
    print(f"wrote {len(books)} files to {nzb_dir}")


if __name__ == "__main__":
    main()
