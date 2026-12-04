"""Check the shipped MSI's OS condition and compare its extracted EXE with the release ZIP."""
import ctypes
from ctypes import wintypes
import hashlib
import msilib
from pathlib import Path
import runpy
import subprocess
import zipfile

build = runpy.run_path(str(Path(__file__).with_name("build-installer.py")))
package = build["DIST"] / (build["BASE"] + ".msi")
db = msilib.OpenDatabase(str(package), msilib.MSIDBOPEN_READONLY)
query = db.OpenView("SELECT Condition FROM LaunchCondition")
query.Execute(None)
conditions = []
while row := query.Fetch():
    conditions.append(row.GetString(1))
query.Close()
db.Close()

msi = ctypes.WinDLL("msi")
msi.MsiOpenPackageExW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, ctypes.POINTER(wintypes.UINT)]
msi.MsiSetPropertyW.argtypes = [wintypes.UINT, wintypes.LPCWSTR, wintypes.LPCWSTR]
msi.MsiEvaluateConditionW.argtypes = [wintypes.UINT, wintypes.LPCWSTR]
msi.MsiSetInternalUI(2, None)
session = wintypes.UINT()
assert msi.MsiOpenPackageExW(str(package), 1, ctypes.byref(session)) == 0
try:
    for name, version, sp, expected in (
        ("Windows 7 x64 SP0", "601", "", False), ("Windows 7 x64 SP1", "601", "1", True),
        ("Windows 10/11 x64 (compatibility version)", "603", "", True),
        ("Windows 10/11 x64 (native version)", "1000", "", True), ("Windows x86", "", "1", False),
    ):
        for key, value in (("VersionNT64", version), ("ServicePackLevel", sp), ("Installed", "")):
            assert msi.MsiSetPropertyW(session, key, value) == 0
        results = [msi.MsiEvaluateConditionW(session, condition) for condition in conditions]
        assert all(r in (0, 1) for r in results) and all(results) == expected, (name, results)
        print(f"{name}: {'accepted' if expected else 'excluded'}")
finally:
    msi.MsiCloseHandle(session)

out = build["OUT"] / "extracted"
subprocess.run([build["WIX"] / "dark.exe", "-nologo", "-x", out, package, "-o",
                build["OUT"] / "extracted.wxs"], check=True, stdout=subprocess.PIPE)
exe_id = "F" + build["guid"]("ScreenLink.exe").replace("-", "")
with zipfile.ZipFile(package.with_suffix(".zip")) as archive:
    exe, = [name for name in archive.namelist() if name.endswith("/ScreenLink.exe")]
    assert archive.read(exe) == (out / "File" / exe_id).read_bytes()
    # Compare every installed payload file with the verified ZIP. The MSI has
    # one additional installed file, its signed-in-user startup bridge.
    expected = {"AdminBridge"}
    for item in archive.infolist():
        if item.is_dir():
            continue
        prefix = build["BASE"] + "/"
        assert item.filename.startswith(prefix)
        rel = item.filename[len(prefix):]
        if rel == "SHA256SUMS.txt":
            continue
        ident = "F" + build["guid"](rel).replace("-", "")
        assert archive.read(item) == (out / "File" / ident).read_bytes(), rel
        expected.add(ident)
    query_db = msilib.OpenDatabase(str(package), msilib.MSIDBOPEN_READONLY)
    view = query_db.OpenView("SELECT File FROM File")
    view.Execute(None)
    actual = set()
    while row := view.Fetch():
        actual.add(row.GetString(1))
    view.Close()
    query_db.Close()
    assert actual == expected, actual ^ expected
assert (out / "File/AdminBridge").read_bytes() == (out / "Binary/StartupCA").read_bytes()
print("Identical MSI and ZIP executable SHA-256:", hashlib.sha256((out / "File" / exe_id).read_bytes()).hexdigest())
