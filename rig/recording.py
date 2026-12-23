"""Public representations of credentials and observed JSON shapes for the rig."""

import gzip
import json
import os
import re
from pathlib import Path

SECRETS = json.loads(Path(__file__).with_name("secret-values.json").read_text())
KEY_FIELDS = {"api": "api_key", "nzb": "nzb_key"}


class RecordedKeys:
    """Keep every generation until the last capture (logs may quote an old key)."""

    def __init__(self, journal):
        self.journal = journal
        self.replacements = {}
        if journal.exists():
            for line in journal.read_text().splitlines():
                kind, value = line.split()
                self.remember(kind, value, save=False)

    def remember(self, kind, value, save=True):
        placeholder = SECRETS["settings"]["misc"][KEY_FIELDS[kind]]
        if not isinstance(value, str) or not re.fullmatch(r"[a-f0-9]{32}", value) or len(value) != len(placeholder):
            raise ValueError(f"unexpected {kind} key format")
        if value.encode() in self.replacements:
            return
        if save:
            fd = os.open(self.journal, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
            with os.fdopen(fd, "a") as handle:
                handle.write(f"{kind} {value}\n")
        self.replacements[value.encode()] = placeholder.encode()

    def scrub(self, data):
        for key, placeholder in self.replacements.items():
            data = data.replace(key, placeholder)
        return data

    def body(self, data, encoding):
        if not encoding or not data:
            return self.scrub(data)
        if encoding != "gzip":
            raise ValueError(f"cannot redact content encoding {encoding!r}")
        plain = gzip.decompress(data)
        scrubbed = self.scrub(plain)
        return data if plain == scrubbed else gzip.compress(scrubbed, mtime=0)


def observe(fields, value, path="$"):
    """Collect JSON types by field path, merging every element of each array."""
    kind = {dict: "object", list: "array", str: "string", int: "number", float: "number",
            bool: "boolean", type(None): "null"}[type(value)]
    fields.setdefault(path, set()).add(kind)
    if isinstance(value, dict):
        for key, child in value.items():
            observe(fields, child, f"{path}[{json.dumps(key)}]")
    elif isinstance(value, list):
        for child in value:
            observe(fields, child, path + "[*]")
