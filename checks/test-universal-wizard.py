"""Open the release MSI on a private desktop, exercise options and cancel before installation."""
from pathlib import Path
import runpy
import subprocess
import sys
import uuid
import winreg

ROOT = Path(__file__).resolve().parents[1]
qa = runpy.run_path(str(ROOT / "checks/test-msi-options.py"))
u = qa["u"]
desktop_name = "ScreenLink-Wizard-" + uuid.uuid4().hex
desktop = u.CreateDesktopW(desktop_name, None, None, 0, 0x1ff, None)
if not desktop or not u.SetThreadDesktop(desktop):
    raise OSError("Unable to isolate the installer UI")

package = Path(sys.argv[1])
def existing(name):
    try:
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\ScreenLink\Machine",
                            0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as marker:
            return winreg.QueryValueEx(marker, name)[0]
    except FileNotFoundError:
        return None


for ru in (False, True):
    button = ("Запускать от администратора при входе в Windows (в трей)" if ru else
              "Run as administrator at sign-in (in the system tray)")
    args = [sys.executable, str(ROOT / "checks/test-msi-options.py"), "--wizard", desktop_name,
            str(package.resolve()), str(ROOT / "checks/tmp" / (package.stem + ("-ru" if ru else "-en") + "-preview.log")), ""]
    process = subprocess.Popen(args)
    try:
        qa["click"](process, "Русский" if ru else "English")
        control = qa["control"](process, button)
        selected = bool(existing("Owner"))
        assert qa["checked"](process, button) == selected
        assert qa["checked"](process, "Создать ярлык в меню «Пуск»" if ru else "Create a Start menu shortcut") == (not existing("Product") or bool(existing("Menu")))
        assert qa["checked"](process, "Создать ярлык на рабочем столе" if ru else "Create a desktop shortcut") == bool(existing("Desktop"))
        was_enabled = bool(u.IsWindowEnabled(control))
        if was_enabled:
            qa["click"](process, button)
            assert qa["checked"](process, button) != selected
        assert any("Program Files\\ScreenLink" in caption for caption in qa["controls"](process.pid))
        qa["click"](process, "Отмена" if ru else "Cancel")
        qa["click"](process, "Да" if ru else "Yes")
        qa["click"](process, "Готово" if ru else "Finish")
        assert process.wait(15) == 1602
        print(f"{package.name} ({'ru' if ru else 'en'}): wizard defaults and cancellation passed; admin checkbox enabled={was_enabled}")
    finally:
        if process.poll() is None:
            process.terminate()
