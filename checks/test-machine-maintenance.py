"""Run the machine MSI's feature transitions with isolated per-user paths and read-only task actions."""
from pathlib import Path
import ctypes
import os
import re
import runpy
import subprocess
import uuid
import winreg
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
b = runpy.run_path(str(ROOT / "checks/build-installer.py"))
family = uuid.uuid4()
name = "ScreenLink-QA-" + family.hex
product = "{" + str(uuid.uuid4()).upper() + "}"
work = ROOT / "checks/tmp" / name
work.mkdir()
ns = "{http://schemas.microsoft.com/wix/2006/wi}"
ET.register_namespace("", ns[1:-1])
tree = ET.parse(ROOT / "checks/installer.wxs")
p = tree.find(ns + "Product")
p.attrib.update(Id=product, Name=name, UpgradeCode=str(family))
p.find(ns + "Package").attrib.update(InstallScope="perUser", InstallPrivileges="limited")
dirs = {d.get("Id"): d for d in p.iter(ns + "Directory")}
dirs["ProgramFiles64Folder"].set("Id", "LocalAppDataFolder")
dirs["MachineFolder"].set("Name", name)
for original, new in (("DesktopFolder","TestDesktop"), ("ProgramMenuFolder","TestMenu")):
    d = dirs[original]
    dirs["TARGETDIR"].remove(d)
    d.attrib.update(Id=new, Name=new)
    dirs["MachineFolder"].append(d)

# The only native action executed in this fixture reads the Program Files ACL.
# Keep the real deferred/rollback action IDs, types, conditions and sequencing.
for ca in p.iter(ns + "CustomAction"):
    if ca.get("DllEntry"):
        ca.set("DllEntry", "CheckLocation")
        ca.set("BinaryKey", "StartupCA")
for node in p.iter():
    if node.get("Guid"):
        node.set("Guid", str(uuid.uuid5(family, node.get("Id"))))
    if node.get("Key") in (r"SOFTWARE\ScreenLink\Machine", r"Software\Microsoft\Windows\CurrentVersion\Run"):
        key = "Run" if node.get("Key").endswith(r"\Run") else "Machine"
        node.attrib.update(Root="HKCU", Key=rf"Software\{name}\{key}")
    if node.get("Id") == "RemoveOwnedStartup":
        node.set("ExeCommand", node.get("ExeCommand").replace(
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", rf"HKCU\Software\{name}\Run"))

ET.SubElement(p, ns + "CustomAction", Id="TestFailure", Error="Requested rollback")
ET.SubElement(p.find(ns+"InstallExecuteSequence"), ns+"Custom", Action="TestFailure",
              Before="InstallFinalize").text = "FAILFIXTURE"
tree.write(work / "fixture.wxs", encoding="utf-8")
payload = ET.Element(ns + "Wix")
fragment = ET.SubElement(payload, ns+"Fragment")
d = ET.SubElement(fragment, ns+"DirectoryRef", Id="MachineFolder")
c = ET.SubElement(d, ns+"Component", Id="TestExe", Guid=str(uuid.uuid4()), Win64="yes")
ET.SubElement(c, ns+"File", Id="TestFile", Name="ScreenLink.exe", Source=str(work/"inert.txt"), KeyPath="yes")
ET.SubElement(ET.SubElement(fragment, ns+"ComponentGroup", Id="Payload"), ns+"ComponentRef", Id="TestExe")
ET.ElementTree(payload).write(work/"payload.wxs", encoding="utf-8")
(work/"inert.txt").write_text("This fixture has no executable.", encoding="ascii")
package = work / "fixture.msi"
wix = b["WIX"]
subprocess.run([wix/"candle.exe","-nologo","-wx","-arch","x64","-dVersion=0.0.1","-dLanguage=1033",
                "-dCodepage=1251","-dExecutableId=TestFile","-dStartupDll="+str(b["OUT"]/"machine"/"ScreenLink.Startup.dll"),
                "fixture.wxs","payload.wxs"],cwd=work,check=True)
subprocess.run([wix/"light.exe","-nologo","-wx","-sval","-spdb","-cultures:en-us",
                "-loc",ROOT/"checks/installer-en-us.wxl","-ext",wix/"WixUIExtension.dll",
                "-ext",wix/"WixUtilExtension.dll","-out",package,work/"fixture.wixobj",work/"payload.wixobj"],
               cwd=ROOT,check=True)

def run(label, args, expect=0):
    log = work/(label+".log")
    result = subprocess.run(["msiexec.exe",*args,"/qn","/norestart","/l*v",str(log)], timeout=60)
    assert result.returncode == expect, (label, result.returncode, log)
    return log.read_text(encoding="utf-16",errors="replace")

def owner():
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER,rf"Software\{name}\Machine") as key:
            return winreg.QueryValueEx(key,"Owner")[0]
    except FileNotFoundError:
        return None

def verify_action(log, action, sid):
    assert re.search(r"CustomActionSchedule\(Action="+action+r",[^)\r\n]*CustomActionData="+re.escape(sid),log), action

try:
    run("default",["/i",str(package)])
    assert owner() is None
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER,rf"Software\{name}\Run") as key:
        winreg.SetValueEx(key,"ScreenLink",0,winreg.REG_SZ,"test ordinary startup")
    enabled = run("enable",["/i",product,"ADDLOCAL=AdminLogin"])
    sid = owner()
    assert sid and sid.startswith("S-1-")
    verify_action(enabled,"CreateLogin",sid)
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER,rf"Software\{name}\Run") as key:
            winreg.QueryValueEx(key,"ScreenLink")
        raise AssertionError("Duplicate ordinary startup")
    except FileNotFoundError:
        pass
    verify_action(run("repair",["/fomus",product]),"CreateLogin",sid)
    rolled = run("rollback",["/i",product,"REMOVE=AdminLogin","FAILFIXTURE=1"],1603)
    assert owner() == sid and "UndoDelete" in rolled
    verify_action(run("disable",["/i",product,"REMOVE=AdminLogin"]),"DeleteLogin",sid)
    assert owner() is None
    run("enable-again",["/i",product,"ADDLOCAL=AdminLogin"])
    verify_action(run("uninstall",["/x",product]),"DeleteLogin",sid)
    assert owner() is None and not (Path(os.environ["LOCALAPPDATA"])/name/"ScreenLink.exe").exists()
    run("ordinary", ["/i", str(package), "STARTATLOGIN=1"])
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, rf"Software\{name}\Run") as key:
        command = winreg.QueryValueEx(key, "ScreenLink")[0]
        assert command == f'"{Path(os.environ["LOCALAPPDATA"]) / name / "ScreenLink.exe"}" --tray'
    run("ordinary-uninstall", ["/x", product])
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, rf"Software\{name}\Run") as key:
            winreg.QueryValueEx(key, "ScreenLink")
        raise AssertionError("Ordinary startup survived uninstall")
    except FileNotFoundError:
        pass
    print("MSI: regular and administrator startup, repair, rollback, disable, re-enable and uninstall passed (isolated fixture).")
finally:
    if ctypes.windll.msi.MsiQueryProductStateW(product) == 5:
        run("cleanup",["/x",product])
    for sub in ("Run","Machine",""):
        try:
            winreg.DeleteKey(winreg.HKEY_CURRENT_USER, (rf"Software\{name}" + "\\" + sub).rstrip("\\"))
        except FileNotFoundError:
            pass
