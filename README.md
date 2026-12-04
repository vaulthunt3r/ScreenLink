# ScreenLink

Use one mouse and keyboard across Windows PCs on the same LAN. Arrange the screens in desk order, hold **Shift** and move through an edge to reach the next PC. Release Shift to keep working there.

[Download for Windows x64](https://github.com/vaulthunt3r/ScreenLink/releases/latest) · [Watch the feature tour](https://vaulthunt3r.github.io/ScreenLink/#tour) · [Русская инструкция](checks/seamless-portable-readme.txt)

[![Play the 64-second ScreenLink feature tour](docs/media/feature-tour-poster.png)](docs/media/feature-tour.mp4)

**In the video** · 0:05 pair two PCs · 0:14 arrange screens · 0:22 cross an edge · 0:31 copy and paste · 0:42 assign a shortcut or pause switching · 0:52 change the theme and language.

[Watch with English or Russian captions](https://vaulthunt3r.github.io/ScreenLink/#tour) · [12-second switching demo](https://vaulthunt3r.github.io/ScreenLink/#demo)

## Get connected

1. On each PC, install the **MSI** or extract the **portable ZIP** and run `ScreenLink.exe`. The same x64 build supports Windows 7 SP1, Windows 10 and Windows 11.
2. On the PC with the keyboard and mouse you want to share, open **Settings → Input & clipboard** and enable sharing this PC’s mouse and keyboard.
3. In **Status → Add PC**, choose a discovered computer. Compare the **entire pairing code** on both screens and choose **Allow** on both. Repeat for each receiving PC.
4. Drag the screens into the order they sit on your desk. Hold **Shift**, move past the left or right edge, then release. **Ctrl+Alt+F12** returns control to the main PC.

## At your desk

![ScreenLink showing three paired Windows PCs in a horizontal layout](docs/media/screenlink.png)

| Action | How |
| --- | --- |
| Pause switching but keep typing on the current screen | **Ctrl+Alt+F10** by default. The tray icon shows two bars while paused. Hover to see your assigned shortcut. |
| Jump directly to a screen | Choose **General** or **Per screen** under **Settings → Shortcuts**. |
| Share a clipboard | Enable **Shared clipboard** on each participating PC, then make a new copy. Text, images, and files or folders copied in Explorer are supported. |
| Find a PC manually | Use its local IPv4 address from the Status page. Discovery uses UDP 48801; connections default to TCP 48800. |
| Remove a trusted computer | Choose **Forget** in the computers list. Pairing it again requires confirmation on both PCs. |

Pairing and input use TLS 1.3. ScreenLink stores identity and trust under the current Windows account using DPAPI. Input works on the ordinary Windows desktop. To control an elevated application, run ScreenLink at the same privilege level.

[Usage and limits](checks/seamless-portable-readme-en.txt) · [Build from source](BUILDING.md) · [MIT license](LICENSE)
