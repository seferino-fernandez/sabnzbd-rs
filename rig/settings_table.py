"""Generate core's settings table from the pinned SABnzbd cfg.py on stdin."""

import ast
import re
import subprocess
import sys
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "crates/sabnzbd-core/src/instance_config/settings_table.rs"

KINDS = {
    "OptionBool": "Boolean",
    "OptionDir": "Text",
    "OptionList": "List",
    "OptionPassword": "Text",
    "OptionStr": "Text",
}

# OptionNumber uses the type of its default. These three names are defined
# as integers in SABnzbd 5.1.3's sabnzbd/constants.py.
INTEGER_DEFAULTS = {"DEF_SCANRATE", "DEF_FOLDER_MAX", "DEF_MAX_ASSEMBLER_QUEUE"}

# Text settings that core handles as secrets.
SECRET_SETTINGS = {
    ("misc", "api_key"),
    ("misc", "nzb_key"),
    ("misc", "password"),
    ("misc", "email_pwd"),
    ("prowl", "prowl_apikey"),
    ("pushover", "pushover_token"),
    ("pushover", "pushover_userkey"),
    ("pushbullet", "pushbullet_apikey"),
    ("apprise", "apprise_urls"),
}


def number_kind(args, keywords):
    default = args[2] if len(args) > 2 else keywords.get("default_val", ast.Constant(0))
    if isinstance(default, ast.Name) and default.id in INTEGER_DEFAULTS:
        return "Integer"
    value = ast.literal_eval(default)
    if type(value) is int:
        return "Integer"
    if type(value) is float:
        return "Decimal"
    raise ValueError(f"unsupported OptionNumber default {ast.unparse(default)}")


def flag(keywords, name, default):
    if name not in keywords:
        return default
    value = ast.literal_eval(keywords[name])
    if type(value) is not bool:
        raise ValueError(f"{name} must be a boolean literal")
    return value


def parse(source):
    settings = {}
    keys = set()
    public_sections = {}
    for statement in ast.parse(source, filename="cfg.py").body:
        if not isinstance(statement, ast.Assign):
            continue
        call = statement.value
        if not isinstance(call, ast.Call) or not isinstance(call.func, ast.Name):
            continue
        constructor = call.func.id
        if not constructor.startswith("Option"):
            continue

        try:
            section, name = (ast.literal_eval(arg) for arg in call.args[:2])
            for value in (section, name):
                if not isinstance(value, str) or not re.fullmatch(r"[a-z0-9_]+", value):
                    raise ValueError(f"unsupported setting identifier {value!r}")
            key = (section, name)
            if key in keys:
                raise ValueError(f"duplicate setting {section}.{name}")
            keys.add(key)
            keywords = {keyword.arg: keyword.value for keyword in call.keywords}
            kind = (
                number_kind(call.args, keywords)
                if constructor == "OptionNumber"
                else KINDS[constructor]
            )
            if flag(keywords, "public", True):
                if name in public_sections:
                    raise ValueError(
                        f"duplicate public setting name {name} in "
                        f"{public_sections[name]} and {section}"
                    )
                public_sections[name] = section
                settings[key] = (kind, flag(keywords, "protect", False))
        except (KeyError, ValueError) as error:
            raise ValueError(f"cfg.py:{call.lineno}: {error}") from error

    if len(keys) != 320 or len(settings) != 307:
        raise ValueError(
            f"expected 320 declarations and 307 public settings, "
            f"found {len(keys)} and {len(settings)}"
        )
    return settings


def render(settings):
    targets = {
        (section, name)
        for (section, name), (kind, _) in settings.items()
        if section == "apprise" and name.startswith("apprise_target_") and kind == "Text"
    }
    secrets = SECRET_SETTINGS | targets
    if len(targets) != 13 or any(
        key not in settings or settings[key][0] != "Text" for key in secrets
    ):
        raise ValueError("expected all 22 secret settings to be public text settings")

    lines = [
        "// Generated from SABnzbd 5.1.3 cfg.py by ./rig/rig.sh settings-table.",
        "",
        "use SettingKind::{Boolean, Decimal, Integer, List, Text};",
        "",
        "#[derive(Clone, Copy)]",
        "pub(super) enum SettingKind {",
        "    Boolean,",
        "    Integer,",
        "    Decimal,",
        "    Text,",
        "    List,",
        "}",
        "",
        "pub(super) struct Setting {",
        "    pub(super) section: &'static str,",
        "    pub(super) name: &'static str,",
        "    pub(super) kind: SettingKind,",
        "    pub(super) secret: bool,",
        "    pub(super) protected: bool,",
        "}",
        "",
        "impl Setting {",
        "    const fn new(",
        "        section: &'static str,",
        "        name: &'static str,",
        "        kind: SettingKind,",
        "        secret: bool,",
        "        protected: bool,",
        "    ) -> Self {",
        "        Self {",
        "            section,",
        "            name,",
        "            kind,",
        "            secret,",
        "            protected,",
        "        }",
        "    }",
        "}",
        "",
        "// Sorted by name for binary search in settings::lookup.",
        "pub(super) const SETTINGS_TABLE: &[Setting] = &[",
    ]
    for section, name in sorted(settings, key=lambda key: key[1]):
        kind, protected = settings[section, name]
        secret = (section, name) in secrets
        lines.append(
            f'    Setting::new("{section}", "{name}", {kind}, '
            f"{str(secret).lower()}, {str(protected).lower()}),"
        )
    return "\n".join([*lines, "];", ""])


def main():
    try:
        table = render(parse(sys.stdin.read()))
    except (SyntaxError, ValueError) as error:
        sys.exit(str(error))
    formatted = subprocess.run(
        ["rustfmt", "--edition", "2024"],
        cwd=ROOT,
        input=table,
        stdout=subprocess.PIPE,
        text=True,
        check=True,
    ).stdout
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(formatted, encoding="utf-8")


if __name__ == "__main__":
    main()
