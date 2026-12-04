# LAN protocol 1 (application 0.2.0)

This iteration permits one manually started peer session. No input or clipboard
messages exist. Pairing trust lasts for that connection only; neither private
keys nor trusted devices are persisted. The listener closes after one peer is
accepted. New sessions require another explicit action and a new comparison.

## Bootstrap and channel comparison

1. TCP to an explicitly selected private IPv4; unspecified, public, multicast,
   IPv6 and normal-mode loopback destinations are rejected. The listener binds
   one selected interface address, not `0.0.0.0`. Incoming IPs are checked too.
   Private-address filtering is not an authentication mechanism and may include
   private VPN routes; users still compare the code.
2. Each side sends `KVM-LAN1` (8 bytes), a big-endian u16 certificate size and
   a DER certificate. Certificates are public; this is the only plaintext
   prelude. Size is 1–4096 bytes, with a bounded handshake deadline.
3. Each side installs the received certificate as an ephemeral root, then uses
   standard rustls server-name, chain and TLS signature verification. Server
   name is `kvm-peer.local`. Both sides supply certificates; no custom permissive
   verifier is used. The TLS peer certificate must exactly match the prelude.
   Protocol is TLS 1.3 only; ALPN is `kvm-lan/1`; 0-RTT and resumption are disabled.
4. This proves key possession but **does not authenticate a human-approved
   device yet**. Compute the 32-byte [RFC 9266 TLS exporter channel binding](https://www.rfc-editor.org/rfc/rfc9266.html)
   (`EXPORTER-Channel-Binding`, empty context). Display its first 12 bytes as
   six groups of four hexadecimal digits (96-bit comparison code).
   The full exporter is not exposed or reused as an application key.
5. Users compare all six groups on both computers and explicitly approve on
   both. Separate TLS channels, including TLS-terminating interception, produce
   independently derived comparison codes. Security depends on performing this
   comparison; automatic acceptance or skipping it defeats bootstrap identity
   authentication. This custom pairing protocol has not had an external audit.
6. Only after local and peer approval can application test frames be sent or
   accepted. Before that, only approval, rejection and stop are valid. There is
   a 90-second approval deadline. No code or key is written to reports.

## Encrypted records

Application framing inside TLS uses fixed 9-byte messages: one type byte and
one big-endian u64. The parser preserves partial frames across TCP/TLS reads.
Receive buffering is bounded at 4096 application bytes and processing is bounded
per poll. More than 32 complete messages in a one-second window closes the peer.

| Type | Meaning | Value |
| --- | --- | --- |
| 1 | Approval | 0; only once |
| 2 | Rejection | 0 |
| 3 | Test ping | Monotonic sequence beginning at 1 |
| 4 | Test pong | Exactly the outstanding sequence |
| 5 | Heartbeat | 0 |
| 6 | Stop | 0 |

There can be one outstanding local ping. Pongs without a request or with a
different sequence are rejected. No application frame before both approvals
is accepted, even if a modified peer sends it in valid encrypted TLS records.
The worker checks cancellation during nonblocking IO, bounds connect/handshake
at five seconds, sends heartbeats every two seconds and closes an established
connection after eight seconds without a peer message or outstanding-ping reply.
No automatic reconnect is implemented. Close/reject attempt a bounded TLS
close-notify flush; socket teardown still happens if the peer is unavailable.

## Native integration and evidence

The GUI is a Win32 window with real EDIT, COMBOBOX and BUTTON controls.
Network workers communicate with it through bounded channels. No other GUI
runtime or background service is used. Adapter enumeration uses
[GetAdaptersAddresses](https://learn.microsoft.com/en-us/windows/win32/api/iphlpapi/nf-iphlpapi-getadaptersaddresses),
available before Windows 7. Existing compatibility diagnostics remain accessible.

Schema 2 reports include the executable hash, platform, local IPv4 list, peer
address/fingerprint, approvals, counters and the last 200 state/test events.
Reports are saved beside the executable. A new session uses a new report file.
Closed sessions keep historical `connected_once`; current status is `outcome`.
Reports do not record physical input. Local automated tests explicitly set
`automated_loopback_test: true`; they do not claim a real multi-computer LAN run.

`--lan-self-test` creates its peer internally on 127.0.0.1 and accepts no
external target argument. Only this self-contained test can auto-approve,
after asserting that both actual exporter codes match. Normal LAN sessions
have no auto-approval option.
