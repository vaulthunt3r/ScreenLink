"""Exercise the actual wizard controls on Win11. Full mode requires a clean per-user installation."""
from pathlib import Path
import ctypes as C
from ctypes import wintypes as W
import hashlib
import json
import os
import struct
import subprocess
import sys
import time
import uuid
import winreg

from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
SETUP = Path(sys.argv[1]).resolve()
PORTABLE_ONLY = "--portable-only" in sys.argv
RESULTS = ROOT / "checks/results"
WORK = ROOT / "checks/tmp" / f"setup-{uuid.uuid4().hex}"
WORK.mkdir(parents=True)
DIST = SETUP.parent / SETUP.name.removesuffix("-Setup.exe")
u, g, msi = C.windll.user32, C.windll.gdi32, C.windll.msi
send = u.SendMessageW
send.argtypes = (W.HWND, W.UINT, W.WPARAM, W.LPARAM)
send.restype = W.LPARAM
u.GetDlgItem.argtypes = (W.HWND, C.c_int)
u.GetDlgItem.restype = W.HWND
enum_cb = C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
u.EnumWindows.argtypes = (enum_cb, W.LPARAM)
FAMILY = "{55B147CA-4CFB-4A5B-9B93-1553C8A80112}"
LANGUAGE, PORTABLE, PATH, LOG, ACTION = 51, 53, 54, 56, 58
START_LINK, DESKTOP_LINK = 59, 60


def family():
    product = C.create_unicode_buffer(39)
    result = msi.MsiEnumRelatedProductsW(FAMILY, 0, 0, product)
    assert result in (0, 259), result
    return product.value


def shortcut(location="Programs"):
    folders = r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders"
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, folders) as key:
        programs, _ = winreg.QueryValueEx(key, location)
    return Path(os.path.expandvars(programs)) / "ScreenLink.lnk"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def get_text(control):
    length = send(control, 0x000E, 0, 0)  # WM_GETTEXTLENGTH
    text = C.create_unicode_buffer(length + 1)
    send(control, 0x000D, len(text), C.addressof(text))
    return text.value


def screenshot(hwnd, name):
    # Read only the wizard's own surface.
    u.SetProcessDPIAware()
    rect = W.RECT()
    assert u.GetWindowRect(hwnd, C.byref(rect))
    width, height = rect.right - rect.left, rect.bottom - rect.top
    dc = u.GetWindowDC(hwnd)
    memory = g.CreateCompatibleDC(dc)
    bitmap = g.CreateCompatibleBitmap(dc, width, height)
    previous = g.SelectObject(memory, bitmap)
    try:
        assert u.PrintWindow(hwnd, memory, 2)
        g.SelectObject(memory, previous)
        header = struct.pack("<IiiHHIIiiII", 40, width, -height, 1, 32, 0, 0, 0, 0, 0, 0)
        bits = C.create_string_buffer(width * height * 4)
        assert g.GetDIBits(dc, bitmap, 0, height, bits, C.create_string_buffer(header), 0)
        image = Image.frombytes("RGB", (width, height), bits.raw, "raw", "BGRX")
        assert len(image.getcolors(width * height)) > 15
        image.save(RESULTS / name)
    finally:
        g.SelectObject(memory, previous)
        g.DeleteObject(bitmap)
        g.DeleteDC(memory)
        u.ReleaseDC(hwnd, dc)


def wait(check, seconds=40):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(0.06)
    raise AssertionError("Timed out waiting for the wizard")


class Wizard:
    def __init__(self):
        start = subprocess.STARTUPINFO()
        start.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        start.wShowWindow = 0
        env = {**os.environ, "LOCALAPPDATA": str(WORK / "local")}
        self.proc = subprocess.Popen([SETUP], startupinfo=start, env=env)
        self.hwnd = wait(self.find_window)
        u.ShowWindow(self.hwnd, 4)  # Show without activating.
        u.UpdateWindow(self.hwnd)
        assert get_text(self.hwnd) == "ScreenLink Setup"
        assert send(self.control(LANGUAGE), 0x147, 0, 0) == 0  # CB_GETCURSEL

    def find_window(self):
        assert self.proc.poll() is None
        found = []

        @enum_cb
        def inspect(window, _):
            pid = W.DWORD()
            u.GetWindowThreadProcessId(window, C.byref(pid))
            if pid.value == self.proc.pid and u.GetDlgItem(window, ACTION):
                found.append(window)
            return True

        u.EnumWindows(inspect, 0)
        return next(iter(found), None)

    def control(self, control_id):
        return u.GetDlgItem(self.hwnd, control_id)

    def click(self, control_id):
        send(self.control(control_id), 0x00F5, 0, 0)  # BM_CLICK

    def checked(self, control_id):
        return send(self.control(control_id), 0x00F0, 0, 0) == 1  # BM_GETCHECK

    def russian(self):
        control = self.control(LANGUAGE)
        send(control, 0x14E, 1, 0)  # CB_SETCURSEL
        send(self.hwnd, 0x111, LANGUAGE | (1 << 16), control)  # CBN_SELCHANGE
        assert get_text(self.hwnd) == "Установка ScreenLink"

    def destination(self, path):
        text = C.create_unicode_buffer(str(path))
        send(self.control(PATH), 0x000C, 0, C.addressof(text))

    def perform(self, expected_button, logname):
        self.click(ACTION)
        terminal = ("Open ScreenLink", "Открыть ScreenLink", "Back to setup", "К настройкам")
        wait(lambda: get_text(self.control(ACTION)) in terminal)
        log = get_text(self.control(LOG))
        (WORK / logname).write_text(log, encoding="utf8")
        assert get_text(self.control(ACTION)) == expected_button, log[-2000:]
        return log

    def close(self):
        if self.proc.poll() is None:
            u.PostMessageW(self.hwnd, 0x10, 0, 0)
            self.proc.wait(timeout=10)


def verify_files(folder):
    names = ["ScreenLink.exe", "README.txt", "README-RU.txt", "THIRD-PARTY-NOTICES.txt"]
    files = [DIST / name for name in names]
    files.extend(path for path in (DIST / "licenses").rglob("*") if path.is_file())
    for original in files:
        installed = folder / original.relative_to(DIST)
        assert digest(original) == digest(installed), installed
    return len(files)


def portable():
    previous_product = family()
    folder = WORK / "Portable с пробелами"
    folder.mkdir()
    unrelated = folder / "my-file.txt"
    unrelated.write_bytes(b"keep")
    exe = folder / "ScreenLink.exe"
    exe.write_bytes(b"previous copy")
    wizard = Wizard()
    try:
        wizard.destination(Path(os.environ["LOCALAPPDATA"]) / "Programs/ScreenLink")
        screenshot(wizard.hwnd, "setup-en.png")
        wizard.russian()
        assert u.IsWindowVisible(wizard.control(START_LINK)) and u.IsWindowVisible(wizard.control(DESKTOP_LINK))
        screenshot(wizard.hwnd, "setup-ru-shortcuts.png")
        wizard.click(PORTABLE)
        assert not u.IsWindowVisible(wizard.control(START_LINK)) and not u.IsWindowVisible(wizard.control(DESKTOP_LINK))
        wizard.destination(folder)
        screenshot(wizard.hwnd, "setup-ru.png")
        # Fail after the existing exe was replaced, then retry through the UI.
        obstruction = folder / "README.txt"
        obstruction.mkdir()
        wizard.perform("К настройкам", "rollback.log")
        assert exe.read_bytes() == b"previous copy" and unrelated.read_bytes() == b"keep"
        obstruction.rmdir()
        wizard.click(ACTION)
        log = wizard.perform("Открыть ScreenLink", "portable.log")
        count = verify_files(folder)
        assert "ScreenLink.exe" in log and "licenses" in log and log.count("[+]") == count
        assert family() == previous_product and unrelated.read_bytes() == b"keep"
        screenshot(wizard.hwnd, "setup-portable-complete.png")
        return count
    finally:
        wizard.close()


def uninstall_test_copy(folder):
    product = family()
    if not product:
        return
    version = DIST.name.removeprefix("ScreenLink-").removesuffix("-x64")
    expected = {uuid.uuid5(uuid.UUID(FAMILY), prefix + version) for prefix in ("product/shortcuts/", "product/")}
    assert uuid.UUID(product) in expected, "Unexpected product registered during test"
    registered = C.create_unicode_buffer(32768)
    size = W.DWORD(len(registered))
    assert msi.MsiGetProductInfoW(product, "InstallLocation", registered, C.byref(size)) == 0
    assert Path(registered.value).resolve() == folder.resolve(), "Refusing to remove a different installation"
    subprocess.run(["msiexec", "/x", product, "/qn", "/norestart", "/L*v", str(WORK / "uninstall.log")], check=True)


def full(legacy=None):
    start, desktop = shortcut(), shortcut("Desktop")
    assert not family() and not start.exists() and not desktop.exists(), "Full lifecycle test needs a clean account"
    folder = WORK / ("Upgrade copy" if legacy else "Installed copy")
    if legacy:
        previous_ui = msi.MsiSetInternalUI(2, None)  # INSTALLUILEVEL_NONE
        try:
            result = msi.MsiInstallProductW(str(legacy), f'REBOOT=ReallySuppress INSTALLFOLDER="{folder}"')
            assert result == 0, f"Legacy MSI returned {result}"
        finally:
            msi.MsiSetInternalUI(previous_ui, None)
    wizard = Wizard()
    try:
        assert wizard.checked(START_LINK) and not wizard.checked(DESKTOP_LINK)
        if legacy:
            assert get_text(wizard.control(ACTION)) == "Update"
            assert Path(get_text(wizard.control(PATH))) == folder and start.is_file()
        else:
            wizard.destination(folder)
        log = wizard.perform("Open ScreenLink", "full.log")
        assert "ScreenLink.exe" in log and "Installing application files" in log, log[-1400:]
        assert start.is_file() and not desktop.exists() and family() and str(start) in log
        assert log.count("[ok]") == verify_files(folder)
        screenshot(wizard.hwnd, "setup-full-complete.png")
        wizard.close()
        (folder / "README.txt").unlink()
        wizard = Wizard()
        assert get_text(wizard.control(ACTION)) == "Repair"
        assert Path(get_text(wizard.control(PATH))) == folder
        wizard.russian()
        wizard.click(DESKTOP_LINK)
        log = wizard.perform("Открыть ScreenLink", "repair.log")
        assert all(path.is_file() and str(path) in log for path in (start, desktop))
        verify_files(folder)
        wizard.close()
        wizard = Wizard()
        assert wizard.checked(START_LINK) and wizard.checked(DESKTOP_LINK)
        wizard.click(START_LINK)
        wizard.click(DESKTOP_LINK)
        wizard.perform("Open ScreenLink", "remove-shortcuts.log")
        assert not start.exists() and not desktop.exists()
        wizard.close()
        wizard = Wizard()
        assert not wizard.checked(START_LINK) and not wizard.checked(DESKTOP_LINK)
        wizard.click(DESKTOP_LINK)
        wizard.perform("Open ScreenLink", "desktop-only.log")
        assert not start.exists() and desktop.is_file()
    finally:
        wizard.close()
        uninstall_test_copy(folder)
    assert not family() and not start.exists() and not desktop.exists() and not (folder / "ScreenLink.exe").exists()


count = portable()
if not PORTABLE_ONLY:
    full()
    if "--upgrade-from" in sys.argv:
        full(Path(sys.argv[sys.argv.index("--upgrade-from") + 1]).resolve())
report = {
    "setup": SETUP.name,
    "sha256": digest(SETUP),
    "windows_build": sys.getwindowsversion().build,
    "portable_files": count,
    "rollback": True,
    "english_russian": True,
    "full_install_repair_uninstall": not PORTABLE_ONLY,
    "shortcut_combinations": 0 if PORTABLE_ONLY else 4,
    "legacy_upgrade": not PORTABLE_ONLY and "--upgrade-from" in sys.argv,
}
name = "setup-portable-test.json" if PORTABLE_ONLY else "setup-lifecycle.json"
(RESULTS / name).write_text(json.dumps(report, indent=2) + "\n", encoding="utf8")
print(json.dumps(report, indent=2))
