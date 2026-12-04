"""Exercise the real MSI wizard using a separate product, registry namespace and inert launch probe."""
import ctypes as C
from ctypes import wintypes as W
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import time
import uuid
import winreg
from xml.etree import ElementTree as ET


ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("builder", ROOT / "checks/build-installer.py")
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)
NS = "{http://schemas.microsoft.com/wix/2006/wi}"
ET.register_namespace("", NS[1:-1])
family = uuid.uuid4()
name = "ScreenLinkQA-" + family.hex
work = ROOT / "checks/tmp" / name
folder = Path(os.environ["LOCALAPPDATA"]) / "Programs" / (name + " Test")
run_key = "Software\\" + name + "\\Run"
marker = folder / "window-opened.txt"
u = C.windll.user32
callback = C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
u.SendMessageW.argtypes = [W.HWND, W.UINT, W.WPARAM, W.LPARAM]
u.EnumDesktopWindows.argtypes = [W.HANDLE, callback, W.LPARAM]
u.EnumChildWindows.argtypes = [W.HWND, callback, W.LPARAM]
u.PostMessageW.argtypes = [W.HWND, W.UINT, W.WPARAM, W.LPARAM]
u.IsWindowEnabled.argtypes = [W.HWND]
u.CreateDesktopW.argtypes = [W.LPCWSTR, W.LPCWSTR, W.LPVOID, W.DWORD, W.DWORD, W.LPVOID]
u.CreateDesktopW.restype = W.HANDLE
u.OpenDesktopW.argtypes = [W.LPCWSTR, W.DWORD, W.BOOL, W.DWORD]
u.OpenDesktopW.restype = W.HANDLE
u.SetThreadDesktop.argtypes = [W.HANDLE]
u.GetThreadDesktop.restype = W.HANDLE


def wizard(package, log, properties=""):
    return subprocess.Popen([sys.executable, __file__, "--wizard", name, package, work / log, properties])


def run_wizard(desktop_name, package, log, properties):
    desktop = u.OpenDesktopW(desktop_name, 0, False, 0x1ff)
    if not desktop or not u.SetThreadDesktop(desktop):
        raise OSError("Could not connect to the test desktop")
    msi = C.windll.msi
    msi.MsiSetInternalUI(5, None)  # INSTALLUILEVEL_FULL
    msi.MsiEnableLogW(0x1fff, log, 2)
    return msi.MsiInstallProductW(package, properties)


def fixture(culture, version):
    product = ET.parse(ROOT / "checks/installer-legacy-user.wxs")
    builder.write_payload(machine=False, out=work)
    payload = ET.parse(work / "payload.wxs")
    for tree in (product, payload):
        for node in tree.iter():
            for key, value in list(node.attrib.items()):
                value = value.replace(r"Software\ScreenLink\Installer", "Software\\" + name + "\\Installer")
                value = value.replace(r"Software\Microsoft\Windows\CurrentVersion\Run", run_key)
                if key == "Guid" and value:
                    value = str(uuid.uuid5(family, value)).upper()
                node.set(key, value)
    product.find(NS + "Product").set("UpgradeCode", str(family))
    product.find(NS + "Product").set("Name", name)
    directories = {node.get("Id"): node for node in product.iter(NS + "Directory")}
    # Redirect both actual shortcut folders into this test installation.
    for directory, subfolder in (("ProgramMenuFolder", "Menu"), ("DesktopFolder", "Desktop")):
        node = directories[directory]
        directories["TARGETDIR"].remove(node)
        node.set("Id", "Test" + subfolder)
        node.set("Name", subfolder)
        directories["INSTALLFOLDER"].append(node)
    exe = next(node for node in payload.iter(NS + "File") if node.get("Name") == "ScreenLink.exe")
    exe.set("Source", str(work / "Probe.exe"))
    product.write(work / "wizard.wxs", encoding="utf-8")
    payload.write(work / "payload.wxs", encoding="utf-8")
    language, codepage = (1033, 1252) if culture == "en-us" else (1049, 1251)
    code = str(uuid.uuid5(family, version)).upper()
    subprocess.run([builder.WIX / "candle.exe", "-nologo", "-wx", "-arch", "x64",
                    f"-dVersion={version}", f"-dProductId={code}", f"-dLanguage={language}",
                    f"-dCodepage={codepage}", "-dExecutableId=" + exe.get("Id"),
                    work / "wizard.wxs", work / "payload.wxs"], cwd=work, check=True)
    package = work / f"{culture}.msi"
    subprocess.run([builder.WIX / "light.exe", "-nologo", "-wx", "-sval", "-spdb",
                    "-ext", builder.WIX / "WixUIExtension.dll", "-ext", builder.WIX / "WixUtilExtension.dll",
                    "-loc", ROOT / f"checks/installer-{culture}.wxl", "-cultures:" + culture,
                    "-out", package, work / "wizard.wixobj", work / "payload.wixobj"], cwd=ROOT, check=True)
    return package, "{" + code + "}"


def controls(pid):
    found = {}

    @callback
    def child(hwnd, _):
        if u.IsWindowVisible(hwnd):
            buf = C.create_unicode_buffer(1024)
            u.SendMessageW(hwnd, 0x000D, len(buf), C.addressof(buf))
            if buf.value:
                found[buf.value.replace("&", "").strip()] = hwnd
        return True

    @callback
    def parent(hwnd, _):
        owner = W.DWORD()
        u.GetWindowThreadProcessId(hwnd, C.byref(owner))
        if owner.value == pid and u.IsWindowVisible(hwnd):
            u.EnumChildWindows(hwnd, child, 0)
        return True

    u.EnumDesktopWindows(u.GetThreadDesktop(C.windll.kernel32.GetCurrentThreadId()), parent, 0)
    return found


def control(process, label):
    until = time.monotonic() + 25
    while process.poll() is None and time.monotonic() < until:
        buttons = controls(process.pid)
        if label in buttons:
            return buttons[label]
        time.sleep(.08)
    raise RuntimeError(f"Missing {label!r}, exit={process.poll()}, controls={list(controls(process.pid))}")


def click(process, label):
    until = time.monotonic() + 10
    hwnd = control(process, label)
    while not u.IsWindowEnabled(hwnd) and time.monotonic() < until:
        time.sleep(.08)
        hwnd = control(process, label)
    if not u.IsWindowEnabled(hwnd) or not u.PostMessageW(hwnd, 0x00F5, 0, 0):
        raise OSError("BM_CLICK")


def checked(process, label):
    return u.SendMessageW(control(process, label), 0x00F0, 0, 0) == 1


def msi_command(args):
    # MSI requires quotes around a property value containing spaces, after the '='.
    return "msiexec.exe " + " ".join(
        'INSTALLFOLDER="' + str(folder) + '"' if str(arg).startswith("INSTALLFOLDER=")
        else subprocess.list2cmdline([str(arg)]) for arg in args)


def initial_ui(package):
    p = wizard(package, "fresh.log", f'INSTALLFOLDER="{folder}"')
    try:
        control(p, f"Welcome to the {name} Setup Wizard")
        click(p, "Next")
        control(p, "Change...")
        click(p, "Next")
        start = "Create a Start menu shortcut"
        desktop = "Create a desktop shortcut"
        login = "Start ScreenLink in the system tray when I sign in"
        assert checked(p, start) and not checked(p, desktop) and not checked(p, login)
        click(p, start)
        click(p, desktop)
        click(p, login)
        click(p, "Next")
        click(p, "Install")
        assert checked(p, "Open the ScreenLink window now")
        click(p, "Finish")
        assert p.wait(25) == 0
    finally:
        if p.poll() is None:
            p.terminate()


def upgrade_ui(package):
    p = wizard(package, "upgrade.log")
    try:
        # The preparation dialog also has a disabled Next button.
        click(p, "Далее")
        assert not checked(p, "Создать ярлык в меню «Пуск»")
        assert checked(p, "Создать ярлык на рабочем столе")
        control(p, "Текущая запись автозагрузки сохранится. Изменить её можно в разделе «Общие» настроек ScreenLink.")
        click(p, "Далее")
        click(p, "Установить")
        finish = "Открыть окно ScreenLink сейчас"
        assert checked(p, finish)
        click(p, finish)
        click(p, "Готово")
        assert p.wait(25) == 0
    finally:
        if p.poll() is None:
            p.terminate()


def startup():
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, run_key) as key:
            return winreg.QueryValueEx(key, "ScreenLink")[0]
    except FileNotFoundError:
        return None


def quiet(args, log):
    return subprocess.run(msi_command([*args, "/qn", "/norestart", "/l*v", work / (log + ".log")]), timeout=45).returncode


def main():
    work.mkdir(parents=True)
    desktop = u.CreateDesktopW(name, None, None, 0, 0x1ff, None)
    if not desktop or not u.SetThreadDesktop(desktop):
        raise OSError("Could not isolate the test windows on a private desktop")
    compiler = Path(os.environ["WINDIR"]) / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
    source = work / "Probe.cs"
    source.write_text('using System; using System.IO; class Probe { static void Main(string[] args) { '
                      'File.WriteAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, '
                      '"window-opened.txt"), string.Join(" ",args)); } }', encoding="ascii")
    subprocess.run([compiler, "/nologo", "/target:winexe", "/out:" + str(work / "Probe.exe"), source], check=True)
    en, old = fixture("en-us", "0.0.1")
    ru, new = fixture("ru-ru", builder.VERSION)
    try:
        initial_ui(en)
        exe = folder / "ScreenLink.exe"
        assert startup() == f'"{exe}" --tray', startup()
        assert not (folder / "Menu/ScreenLink.lnk").exists() and (folder / "Desktop/ScreenLink.lnk").is_file()
        for _ in range(50):
            if marker.exists():
                break
            time.sleep(.1)
        assert marker.read_text() == ""
        marker.unlink()
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, run_key, 0, winreg.KEY_SET_VALUE) as key:
            winreg.SetValueEx(key, "ScreenLink", 0, winreg.REG_SZ, f'"{exe}"')
        upgrade_ui(ru)
        assert startup() == f'"{exe}"' and not marker.exists()
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, run_key, 0, winreg.KEY_SET_VALUE) as key:
            winreg.DeleteValue(key, "ScreenLink")
        assert quiet(["/fomus", new], "repair") == 0
        assert startup() is None and not marker.exists()
        assert quiet(["/x", new], "uninstall") == 0
        assert not exe.exists() and not (folder / "Desktop/ScreenLink.lnk").exists()
        assert quiet(["/i", ru, f"INSTALLFOLDER={folder}"], "default-install") == 0
        assert startup() is None and not marker.exists()
        assert (folder / "Menu/ScreenLink.lnk").is_file()
        assert quiet(["/x", new], "default-uninstall") == 0
        assert quiet(["/i", ru, f"INSTALLFOLDER={folder}", "STARTATLOGIN=1"], "opt-in") == 0
        assert startup() == f'"{exe}" --tray'
        assert quiet(["/x", new], "opt-in-uninstall") == 0 and startup() is None
        print("EN/RU wizard, shortcuts, opt-in tray startup, first window, upgrade, repair, silent defaults and uninstall passed.")
    finally:
        for code in (old, new):
            if C.windll.msi.MsiQueryProductStateW(code) == 5:
                quiet(["/x", code], "cleanup-" + code)
        for sub in ("Run", "Installer\\Files", "Installer", ""):
            try:
                winreg.DeleteKey(winreg.HKEY_CURRENT_USER, ("Software\\" + name + "\\" + sub).rstrip("\\"))
            except FileNotFoundError:
                pass


if __name__ == "__main__":
    if sys.argv[1:2] == ["--wizard"]:
        sys.exit(run_wizard(*sys.argv[2:]))
    main()
