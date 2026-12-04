"""Build the bilingual Windows 7 SP1/10/11 x64 MSI from the verified portable release."""
from pathlib import Path
from xml.etree import ElementTree as ET
import hashlib
import json
import msilib
import re
import shutil
import subprocess
import tomllib
import uuid

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
BASE = f"ScreenLink-{VERSION}-x64"
DIST = ROOT / "dist"
PAYLOAD = DIST / BASE
OUT = ROOT / "checks/tmp" / f"msi-{VERSION}"
WIX = ROOT / ".tools/wix3141"
NAMESPACE = uuid.UUID("55b147ca-4cfb-4a5b-9b93-1553c8a80112")


def guid(key):
    return str(uuid.uuid5(NAMESPACE, key)).upper()


def write_payload(machine=False, out=OUT):
    # Component IDs and paths are stable across releases; Windows Installer owns
    # only the enumerated files and removes directories only when they are empty.
    tree = ET.Element("Wix", xmlns="http://schemas.microsoft.com/wix/2006/wi")
    fragment = ET.SubElement(tree, "Fragment")
    folder_id = "MachineFolder" if machine else "INSTALLFOLDER"
    root_dir = ET.SubElement(fragment, "DirectoryRef", Id=folder_id)
    group = ET.SubElement(fragment, "ComponentGroup", Id="Payload")
    files = [PAYLOAD / name for name in (
        "ScreenLink.exe", "LICENSE.txt", "README.txt", "README-RU.txt", "THIRD-PARTY-NOTICES.txt"
    )]
    files.extend(sorted(p for p in (PAYLOAD / "licenses").rglob("*") if p.is_file()))
    dirs = {Path(): (root_dir, folder_id)}
    components = {}
    for file in files:
        rel = file.relative_to(PAYLOAD)
        for parent in reversed(rel.parents):
            if parent not in dirs:
                did = "D" + guid(parent.as_posix()).replace("-", "")
                node = ET.SubElement(dirs[parent.parent][0], "Directory", Id=did, Name=parent.name)
                dirs[parent] = (node, did)
        if rel.parent not in components:
            node, did = dirs[rel.parent]
            cid = "C" + did
            prefix = "machine/dir/" if machine else "dir/"
            comp = ET.SubElement(node, "Component", Id=cid, Guid=guid(prefix + did), Win64="yes")
            if not machine:
                ET.SubElement(comp, "RegistryValue", Root="HKCU", Key=r"Software\ScreenLink\Installer\Files",
                              Name=did, Value=f"[{did}]", Type="string", KeyPath="yes")
            ET.SubElement(comp, "RemoveFolder", Id="R" + did, On="uninstall")
            ET.SubElement(group, "ComponentRef", Id=cid)
            components[rel.parent] = comp
        fid = "F" + guid(rel.as_posix()).replace("-", "")
        ET.SubElement(components[rel.parent], "File", Id=fid, Name=file.name, Source=str(file))
    ET.indent(tree)
    ET.ElementTree(tree).write(out / "payload.wxs", encoding="utf-8", xml_declaration=True)


def read_labels(db, table, keys, field):
    columns = ", ".join(f"{chr(96)}{c}{chr(96)}" for c in (*keys, field))
    view = db.OpenView(f"SELECT {columns} FROM {table}")
    view.Execute(None)
    labels = {}
    while row := view.Fetch():
        key = tuple(row.GetString(i + 1) for i in range(len(keys)))
        labels[key] = row.GetString(len(keys) + 1)
    view.Close()
    return labels


def bilingual_wizard(english, russian):
    """Use native MSI formatted captions and control events in a single product."""
    db = msilib.OpenDatabase(str(english), msilib.MSIDBOPEN_TRANSACT)
    ru = msilib.OpenDatabase(str(russian), msilib.MSIDBOPEN_READONLY)
    properties, events = [], []
    order = 10
    for table, keys, field in (("Control", ("Dialog_", "Control"), "Text"),
                               ("Dialog", ("Dialog",), "Title"),
                               ("Property", ("Property",), "Value")):
        en_labels = read_labels(db, table, keys, field)
        ru_labels = read_labels(ru, table, keys, field)
        for key, en in en_labels.items():
            localized = ru_labels[key]
            if en == localized or (table == "Property" and key != ("WIXUI_EXITDIALOGOPTIONALCHECKBOXTEXT",)):
                continue
            binding = key[0] if table == "Property" else f"SLText{order}"
            if table != "Property":
                # Keep font markup in the control itself, where MSI parses it.
                prefix = re.match(r"^\{\\[^}]+\}", en)
                style = prefix[0] if prefix else ""
                en = en.removeprefix(style)
                localized = localized.removeprefix(style)
                criteria = " AND ".join(f"{col}=?" for col in keys)
                update = db.OpenView(f"UPDATE {table} SET {field}=? WHERE {criteria}")
                args = msilib.CreateRecord(len(keys) + 1)
                for i, value in enumerate((style + f"[{binding}]", *key), start=1):
                    args.SetString(i, value)
                update.Execute(args)
                update.Close()
                properties.append((binding, en.replace("[ProductName]", "ScreenLink")))
            for button, label in (("English", en), ("Russian", localized)):
                # The product name is fixed. Resolve the selected installation
                # directory in the live UI after CostFinalize.
                label = label.replace("[ProductName]", "ScreenLink")
                if len(label) > 255:
                    assert "[" not in label, "Long caption needs run-time formatting"
                    source = f"SL{button}{order}"
                    properties.append((source, label))
                    label = f"[{source}]"
                events.append(("LanguageDlg", button, f"[{binding}]", label, "1", order))
            order += 1
    msilib.add_data(db, "Property", properties)
    msilib.add_data(db, "ControlEvent", events)
    db.Commit()
    db.Close()
    ru.Close()


def build():
    receipt = json.loads((ROOT / "checks/results/seamless-package-check.json").read_text(encoding="utf-8-sig"))
    digest = hashlib.sha256((PAYLOAD / "ScreenLink.exe").read_bytes()).hexdigest()
    if receipt["archive_sha256"] != hashlib.sha256((DIST / (BASE + ".zip")).read_bytes()).hexdigest():
        raise SystemExit("Portable ZIP changed after validation.")
    if not receipt["matches_tested_exe"] or receipt["exe_sha256"] != digest or Path(receipt["archive"]) != DIST / (BASE + ".zip"):
        raise SystemExit("Build and validate the matching portable release first.")
    if not (WIX / "candle.exe").is_file():
        raise SystemExit("Extract WiX 3.14.1 wix314-binaries.zip into .tools/wix3141.")
    out = OUT / "machine"
    out.mkdir(parents=True, exist_ok=True)
    write_payload(True, out)
    dll = out / "ScreenLink.Startup.dll"
    subprocess.run(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "RemoteSigned",
                    "-File", str(ROOT / "checks/build-startup-dll.ps1"), str(dll)], check=True, cwd=ROOT)
    for culture, language in (("en-us", 1033), ("ru-ru", 1049)):
        subprocess.run([WIX / "candle.exe", "-nologo", "-wx", "-arch", "x64",
                        f"-dVersion={VERSION}", f"-dProductId={guid('machine/' + VERSION)}",
                        f"-dLanguage={language}", "-dCodepage=1251",
                        "-dExecutableId=F" + guid("ScreenLink.exe").replace("-", ""),
                        f"-dStartupDll={dll}", "-out", str(out) + "\\", ROOT / "checks/installer.wxs", out / "payload.wxs"],
                       cwd=ROOT, check=True)
        result = out / (culture + ".msi")
        subprocess.run([WIX / "light.exe", "-nologo", "-sval", "-spdb", "-wx",
                        "-cultures:" + culture, "-loc", ROOT / f"checks/installer-{culture}.wxl",
                        "-ext", WIX / "WixUIExtension.dll", "-ext", WIX / "WixUtilExtension.dll",
                        "-out", result, out / "installer.wixobj", out / "payload.wixobj"],
                       cwd=ROOT, check=True)
    bilingual_wizard(out / "en-us.msi", out / "ru-ru.msi")
    result = DIST / (BASE + ".msi")
    staged = result.with_suffix(".msi.tmp")
    shutil.copyfile(out / "en-us.msi", staged)
    staged.replace(result)
    print(result)


if __name__ == "__main__":
    build()
