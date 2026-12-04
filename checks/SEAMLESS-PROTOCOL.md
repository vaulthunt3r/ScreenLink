# KVM 0.5.1: pairing, transitions and clipboard

The user requested Shift + edge transitions, arbitrary monitor arrangement, no fixed
two-peer limit, clipboard text/images/files, configurable hotkeys, and no revocation
from receiver mouse movement. The new production UI is `src/desktop_gui.rs`.
`lan_gui.rs` remains an internal regression fixture for the earlier input protocol.

## Input ownership

The controller maintains a dynamic peer list and a saved horizontal row of physical
monitors. Identifiers come from MONITORINFOEXW; peer IP namespaces the identifier.
Remote descriptions cannot rename the local owner. The vector is left-to-right order.
Updates replace existing geometry in place, then pack x positions with y=0 and no
intersections/gaps. Dragging reorders this vector; there is no free vertical placement.
Left/right crossings select the immediate neighbour and map normalized vertical
position across different resolutions. Disconnected nearest neighbours are not skipped.
Custom display labels live separately in config.screen_names, keyed by owner/monitor ID.

One dedicated hook/message-pump thread observes the source. Local events pass through;
remote events are suppressed and sent to the active receiver. World coordinates map to
physical pixels, then SendInput uses ABSOLUTE|VIRTUALDESK. A tiny nonactivating cursor
parking window keeps source mouse input parked during remote control without changing
the system cursor scheme. Synthetic events carry the existing KVM marker and are ignored.

Crossing requires configured modifiers (Shift by default). Releasing them preserves
the current screen. Returning is separately configurable through the native HOTKEY
control (Ctrl/Alt/Shift plus a virtual key; default Ctrl+Alt+F12). Settings are per local
user profile, so running the same portable folder on K: does not mix three PC layouts.

At an owner transition, END/ENDED releases the previous receiver before START/STARTED
activates the next. Entry position, held-key snapshot and bounded in-flight events
then reach the new receiver. The hook thread retains the local-return buffer to close
the GUI/network race around late key-up events. Same-peer monitor crossings keep the
existing receiver. There is one active receiver at a time; TLS connections remain open.

The source hook lease and external controller heartbeat each expire after 1.5 s.
The receiver's independent lease and held-input accounting remain in place. GUI queue
overflow, session failure, desktop change or emergency return stop input. Physical
receiver mouse movement is suppressed without revoking consent or shifting the
source's next click to a different target. Physical clicks or
keyboard activity still revoke receiver consent. SendInput obeys UIPI.

## TLS framing

- Bootstrap `KVM-LAN4`, ALPN `kvm-lan/4`, pinned mutual TLS 1.3; both 96-bit
  exporter comparison-code approvals are required on first pairing. Previously trusted
  certificate fingerprints may satisfy the local approval after proof of key possession.
- Existing 9-byte control/input frames remain (type u8 + value u64 BE).
- Absolute pointer type 24 packs signed physical x/y as two u32 bit patterns.
- Bulk header type 128 has `(subtype << 32) | length` in the value, followed by bytes.
  Reserved upper bits must be zero; each block is at most 16 KiB. Fragmentation is
  buffered; no bulk or input is accepted before both approvals.
- Geometry subtypes: 2 begin snapshot, 1 JSON Screen per monitor, 3 complete.
- Authenticated subtype 4: JSON tuple (Windows version label, listener port). This
  metadata cannot establish trust and is only processed after Connected.
- Clipboard: 90 mutual opt-in boolean, 91 offer, 92 data with offset u64 BE,
  93 finish, 94 applied acknowledgement containing the transfer ID.
- Input/control has scheduling priority over bulk. Queues, TLS buffers and message
  rate are bounded; file processing runs separately from hooks and network pumps.

## Persistent pairing and reconnect

`trust.rs` stores the local certificate/private key and exact SHA-256 pins in a
user-bound DPAPI blob. TLS still verifies signatures, both peer certificates, ALPN
and proof of possession; IP and the display label never grant trust. A changed
certificate during automatic dialing is rejected. Manual connection may request a
fresh comparison. Successful mutual confirmation commits the new trust record.
Damaged/unreadable persisted identity fails closed; it is not silently regenerated.

A nonblocking IPv4 listener accepts private/link-local sources; each handshake runs
on its own Session worker. The initial dialer retries trusted endpoints every 5 s.
The receiver listens on its saved port. Unknown peers require the modal comparison
and one Allow on each PC. Receivers grant input after that consent; the source role
explicitly disables receiving. Clipboard remains independently opt-in on both ends.

Forget stops the active route/session, cancels clipboard participation, removes the
row/layout/trust and persists a revoked fingerprint. It cannot auto-prompt/reapprove
until a new connection is manually initiated. Stable peer indices are retained as
empty reusable slots, so removing one device never redirects another peer's queued
clipboard data. Disconnect only pauses reconnection for this app run.

The window paints through a reusable GDI memory surface. Timer processing compares
visible state; InputStats and report flushes do not invalidate the window. Child text,
checkboxes, enabled states and peer-list contents are updated only on actual changes.
The native HOTKEY control retains keyboard handling with a dark custom paint routine.

## Clipboard

AddClipboardFormatListener observes changes only. Enabling starts at the current
sequence and does not read existing contents. A separate permission revision avoids
losing opt-out to a full data queue and invalidates jobs when participating peers change.
The GUI also enforces the current per-session opt-in. Self-owned clipboard updates and
128 recent transfer IDs prevent rebroadcast loops, including duplicate incoming offers.

Native formats are CF_UNICODETEXT, CF_DIB, CF_DIBV5, registered PNG, and CF_HDROP.
Files/folders are expanded and copied on a worker, not in the clipboard lock or input
callback. The archive is manifest length u32 BE, JSON entries, then entry payloads.
Offers contain a random 128-bit ID, total size and SHA-256. Text and image archives
are packed in memory. Small incoming archives use bounded memory staging, and larger
archives stream to the user's cache. Only a complete checksum-verified archive is published.
The recipient publishes CF_HDROP referencing its own extracted local copies.

Absolute paths, parent traversal, alternate streams, Windows reserved aliases,
duplicate case-insensitive names, symlinks/reparse points and file overwrites are
rejected. No file is executed, and no source is deleted. Limits: 2 GiB payload,
10,000 entries, 1 MiB manifest, 32 MiB combined in-memory formats, 8 GiB cache quota.
Received file copies remain for subsequent paste. If a regular file occupies the cache
name, file transfers use the sibling clipboard-transfers directory. Temporary archives are removed.
Virtual shell attachment formats are not implemented; Explorer file paths are supported.

Diagnostics contain state, counters, platform/layout, version/hash and generic clipboard
status. They contain no key sequence, text, clipboard payload or transferred file names.

## Validation boundary

Rust tests cover TLS gating, fragments, absolute input, leases/held keys, 40 screens,
horizontal ordering, full-height coordinate conversion, Shift release, custom settings, clipboard
archive round-trip (Unicode, image, file, empty folder), malformed data and path rejection.
The desktop self-test drives the production coordinator through two real loopback TLS
connections and simulated receivers. It tests Shift held during 1→2, buffered release,
2→local, local→1, emergency return, custom native hotkey fields and GDI rendering.

`--desktop-self-test` never installs input hooks, calls real SendInput or reads/writes
the user's clipboard. Historical native compatibility and two-peer GUI tests remain.
Real hooks, clipboard integration with applications, mixed DPI and Windows 7/10 loading
of the new binary require physical-machine testing. They are not inferred from these tests.

`--ui-self-test` is a render fixture without connections/hooks/clipboard payloads.
It renders all three views, checks 1000 statistics updates and report flushes without
extra invalidations, modal background blocking, 40-peer pagination and Forget revocation.
Rust tests also check encrypted key/pin persistence, changed/revoked-pin decisions and
fresh TLS bindings across connections using the same long-lived certificates.

0.5.1 separates the persisted source preference from temporary worker availability.
Native effects are drained outside RefCell borrows and callbacks; pending cursor
parking suppresses invalid deltas until the native anchor has moved. Source installation
and disposal do not block the window thread. Geometry updates are coalesced. Report
serialization/writes run on a bounded latest-value worker, with at most one waiting
snapshot. See FIX-051.md for evidence, regression cases and physical-test limitations.

## 0.6.4 transition indicators

All peers must update together (protocol 4). Trust and profile storage remain compatible.
After STARTED and the destination Absolute/held/buffered input packets, the controller
may send ARRIVE (15) with a nonzero transition token. The receiving input worker processes
this barrier in the same bounded FIFO as input. It records the token only after a preceding
Absolute succeeded; cancellation or injection failure prevents acknowledgement. The link
sends ARRIVED (16) and the receiver UI gets a ring event. The controller accepts only the
current peer/token, once, within two seconds. Same-peer monitor crossings also use a fresh
barrier. No notice is generated just from STARTED. Local return uses LocalReady after
successful native cursor/input effects. Stopping and failed transitions cancel pending UI
notices. The optional notification events never block the network or hook workers.

The persistent transition_indicators flag defaults true for old profiles. Turning it off
on the controller cancels its pending notice and stops new ARRIVE requests; each receiver
can additionally hide its own ring. UI tests use temporary settings and simulated input.
Rendering uses a dedicated worker with one coalesced latest request, no growing queue.
A top-level layered tool window is transparent to hit testing and never activates; surfaces
use premultiplied BGRA and UpdateLayeredWindow, available on Windows 7. Ring: 460 ms,
toast: 1040 ms, one smooth opacity envelope. No sound, periodic UI invalidation or disk
logging is added. The offscreen renderer fixture checks styles, hit testing, activation
behaviour and successful presentations; it saves only its own surfaces for visual review.

## 0.6.5 presentation and explicit stop

Protocol 4 remains compatible. STOP now yields a local PeerStopped event before
Finished; automatic dialing waits for a discovery observation newer than that stop.
This gate is session-local, does not transfer trust, and manual Connect bypasses it.
The receiving InputArrival presents the toast on its current cursor monitor; the
controller acknowledgement is diagnostic only. Rings are removed. Local return still
shows its toast after LocalReady. Config adds stable screen_numbers, theme and
icon_buttons (all serde-defaulted). Number assignment never changes Layout order.
