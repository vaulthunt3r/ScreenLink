ScreenLink 0.7.16 — Windows 7 SP1 / Windows 10 / Windows 11, x64

While switching is paused, the controller’s tray icon shows two bars. Hover over it for the current status and shortcut. In Settings → Notifications, enable “Show pause banner on current screen” for a silent banner on pause and resume. It is off by default. Remote screens require ScreenLink 0.7.15 or later.

Minimize sends ScreenLink to the system tray. Click its icon to open the window. Right-click for Pause, Resume or Exit. Close exits by default.

Windows startup
On all three supported Windows versions, the MSI offers "Run as administrator" for an administrator account. Select it in the installer for elevated tray startup at sign-in. Change it later in Settings → General. The elevated profile keeps its own paired devices.
In Settings → General, choose In tray (the default for new registrations) or In window. Click Add this copy to start ScreenLink when you sign in. If Windows has disabled startup, click Windows settings and enable ScreenLink there. After moving the portable folder, register the new copy. Remove from startup turns it off.

Screen shortcuts
- Press Ctrl+Alt+F10 on the controller to pause edge and shortcut switching. Press it again to resume. Change the binding in Settings → Shortcuts → Pause switching. Emergency return stays available while paused.
- In Settings → Shortcuts, select Disabled, General or Per screen. Shift + edge works independently.
- General uses Ctrl+Alt+Left / Ctrl+Alt+Right for the previous and next available screen.
  To change a binding, record the combination and click Save.
- In Per screen, select a screen and assign its combination. The shortcut appears on its card
  and follows it when you change the screen's name, number or position. Clear and Save removes it.
- Under Shortcuts, set Open a screen card on double-click to Always (default), Per screen only,
  or Never. You can also select a card and click Edit screen. Enable shortcut editing on double-click
  in Settings → Shortcuts if you also want the shortcut field in the card editor.
- A successful keyboard transition places the cursor in the destination's center.
  Holding the shortcut does not repeat transitions. Release it before pressing again.
  Duplicate shortcuts and conflicts with emergency return are rejected.
- Shortcuts act on the PC sharing its mouse and keyboard, including while controlling
  a receiving PC. They are paused while recording a new combination in ScreenLink.

Export and import
- Settings → General → Export / import opens the file actions. Export settings writes a JSON
  file to the location you select; Import settings loads a previously exported file.
- The file includes screen layout, names/numbers, shortcuts, addresses, port, theme,
  language, input role, clipboard and notification preferences. Keys and trusted
  certificates are not exported. Keep separate backups for PCs with different roles.
- Import validates the entire file before replacing settings. It refreshes this PC's
  local monitor geometry, applies preferences immediately and reconnects running sessions.
  Computers that are not already trusted still require normal pairing.
- Before importing, previous settings are backed up to
  %LOCALAPPDATA%\NativeKVM\settings.before-import.json. This backup can also be imported.
  Each successful import replaces the previous backup. Copy it elsewhere to retain it.
- Canceling the file picker does not change settings. Invalid files leave them intact.

Language, appearance and notifications
- Settings → Appearance offers English (default), Russian, 35 theme previews and System.
  Select a tile or use the theme list. Changes are saved immediately on this PC.
- In Settings → Notifications on each destination PC, select ScreenLink banner, Windows notification
  or Disabled. Sound is disabled by default. Notifications follow a successful transition.

Getting started
1. Exit ScreenLink from the tray on the PC you are updating. Extract this archive and run ScreenLink.exe.
   For the edge-crossing fix, update the main PC. Receivers running 0.7.6 are compatible. Existing trust, screen names, order and
   preferences are retained. Connections are accepted automatically on port 48800.
   The wire protocol is compatible with 0.6.4 and newer, not 0.6.3 or earlier.
2. On the main PC, open Settings → Input & clipboard and enable Use this PC's mouse and keyboard.
3. Open Status → Add PC. Choose a discovered computer and click Connect.
   Compare the ENTIRE pairing code and click Allow on both PCs.
   Repeat for each receiving computer. If discovery cannot reach a PC, enter its
   local IP manually. A PC's current addresses are shown in ScreenLink.
4. The receiving PCs allow input when pairing is approved. Trusted connections
   are restored automatically on subsequent launches.
5. Arrange the screens on the main PC and cross their edges to switch control.

Screens and input
- Drag screens left or right to reorder them. The horizontal order determines
  cursor transitions. Cards cannot overlap; there is no fixed PC/screen count limit.
- Double-click a screen to edit its name and number. Numbers are labels and do
  not change the order. An empty custom name restores the default name.
- The dragged screen and its destination are highlighted. Release to save;
  press Escape to cancel. Hold near an edge of the layout to scroll a long row.
  Scrolling does not shrink the text or cards.
- Hold Shift and move past the left or right edge to cross to the next screen.
  Screens that are offline or not ready for input are skipped. Release Shift to stay there. Cursor height is mapped across different resolutions.
  If the foreground program runs as administrator, Windows can block input from a standard ScreenLink process. To keep that program elevated, exit ScreenLink via its tray menu and use Windows' Run as administrator command for ScreenLink on the affected PC.
- Ctrl+Alt+F12 returns control. Both shortcuts can be changed in Settings.
- The receiving PC's own mouse and keyboard remain usable alongside remote input.
  Local motion, clicks and ordinary keys do not disconnect remote control.
- Settings → Input & clipboard → Local input → Block local input optionally blocks those devices
  while receiving control. It is off by default and applies immediately on that PC.
  The configured emergency shortcut still stops remote input in either mode.
  After a local emergency return, allow receiving input again for the next transition.

Shared clipboard
- Enable Shared clipboard on every participating PC, then copy something new
  after connecting. Existing clipboard contents are not read when enabling it.
- Unicode text, DIB/DIBV5/PNG images, and files/folders copied in File Explorer
  are supported. Paste normally with Ctrl+V on the destination PC.
- The main PC relays incoming clipboard data to its other connected PCs when its
  clipboard sharing is enabled, allowing transfers between receiving computers.
- Wait for completion before pasting files. Transfers copy whole files and never
  delete originals. The destination uses its own local cache, not a shared drive.
- Per-operation limits: 2 GiB of files, 10,000 items; 32 MiB of text and images.
  Links and reparse points are not transferred. The file cache has an 8 GiB quota.
- Received files remain in %LOCALAPPDATA%\NativeKVM\clipboard for later pasting.
  Remove cached copies there when no longer needed. Preferences are separate:
  %LOCALAPPDATA%\NativeKVM\settings.json. Each Windows user has their own profile.

Connections and trust
- Disconnect pauses a connection; Connect resumes it. Forget disconnects the PC,
  removes it from the list and revokes trust. Pairing it again requires comparing
  a fresh code and approving on both PCs before input is allowed.
- Trust is tied to a certificate, not to an IP. Keys and trusted devices are
  protected with the current Windows user's DPAPI in
  %LOCALAPPDATA%\NativeKVM\identity.dpapi. Do not copy this file to other PCs.
- The original initiator retries after a dropped connection. Stop shuts down
  networking and input; Start enables them again. A peer's explicit Stop pauses
  reconnection until that peer advertises its availability again.
- Discovery uses UDP 48801 in the local IPv4 subnet. Connections use TCP 48800
  or the port selected in Settings. A VPN must allow local traffic, including
  discovery broadcasts. ScreenLink does not change VPN, routes or firewall rules.
- A pairing dialog stays open until confirmation completes. If the connection
  drops, the code expires. Close the dialog and connect again for a new code.

Troubleshooting
- Settings → General → Save report exports a diagnostic file on request. Review the
  network addresses and screen layout before sharing that file with anyone.

Scope
- Runs on the ordinary desktop, controlling applications with equal or lower
  privileges. It does not bypass UAC or the secure desktop. Losing the connection
  stops input and releases keys held by ScreenLink.
- Application messages follow the selected language. Error details supplied by
  Windows can remain in the Windows display language.
