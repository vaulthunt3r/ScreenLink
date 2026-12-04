"""Check bundled English coverage for production UI copy and worker messages."""
from pathlib import Path
import json
import re
import sys

sys.stdout.reconfigure(encoding="utf-8")
root = Path(__file__).resolve().parent.parent
catalog = json.loads((root / "src/i18n/en.json").read_text(encoding="utf-8"))
files = ["desktop_gui.rs", "desktop_gui/appearance.rs", "desktop_gui/pairing.rs",
         "config.rs", "clipboard.rs", "discovery.rs", "input.rs", "input_link.rs",
         "lan.rs", "trust.rs", "seamless.rs", "display.rs", "instance.rs",
         "reporting.rs", "security.rs", "main.rs", "navigation.rs", "settings_transfer.rs", "startup.rs", "tray.rs",
         "theme.rs", "indication.rs", "desktop_gui/sections.rs", "desktop_gui/preferences.rs", "desktop_gui/hotkey.rs"]
missing = set()
for name in files:
    source = (root / "src" / name).read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    if name == "desktop_gui.rs":
        source = source[:source.index("/// Uses the production GUI")] + source[source.index("pub fn run("):]
    for match in re.finditer(r'"((?:\\.|[^"\\])*)"', source):
        raw = match.group(1)
        if not re.search("[А-Яа-яЁё]", raw):
            continue
        try:
            text = json.loads('"' + raw.replace("\n", "\\n").replace("\r", "\\r") + '"')
        except ValueError:
            continue
        if len(text) > 400:
            continue
        key = re.sub(r"\{[^{}]*\}", "{}", text)
        if key not in catalog and key != "Русский":
            missing.add((name, key))
for name, key in sorted(missing):
    print(f"{name}: {key}")
if missing:
    raise SystemExit(1)
print(f"English catalog: {len(catalog)} entries; production copy coverage passed.")
