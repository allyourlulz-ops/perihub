# OpenMouse Bridge brands (clean-room drivers)

How PeriHub talks to the mice and keyboards OpenMouse Bridge supports, written from the published
protocol facts of [OpenMouse mouse-protocol](https://github.com/OpenMouse-Project/mouse-protocol)
and [OpenMouse keyboard-protocol](https://github.com/OpenMouse-Project/keyboard-protocol)
(AGPL-3.0; facts only, no code copied) and OpenMouse Bridge's own MIT Rust code (the offline-control
journal shape and the device picture lookup). The drivers live in
`crates/perihub-core/src/peripheral/openmouse.rs`; **none has been tried with PeriHub yet**.

## Which brands

Zaunkoenig, Finalmouse, Endgame Gear, Teevolution, VGN, Scyrox, WLMouse, Lamzu (with CRDRAKO,
LunaFury, Vancer, RAWM), moddoMOUSE, Ninjutso, Orbital, Razer (already covered by PeriHub's Razer
drivers), ATK/VXE, Attack Shark, Keychron, Fantech, Wooting, Microsoft, WALLHACK, Delux, Pulsar
(with PeriHub's Sonix and Nordic drivers) and Logitech (PeriHub's HID++ drivers).

## Transport and what PeriHub does

Every device is read first and changed only as an experimental feature through the same backup,
read-back and timed undo as PeriHub's other peripheral drivers. Read-only entries in
`docs/devices.md` have no documented write path yet.

- **Zaunkoenig M2K/M3K** (`0483:a3cf`, `0483:a462`, usage page `ff00`): numbered feature reports 2
  (version) and 3 (one 16-bit little-endian configuration word). Bits 0–8 hold DPI index
  (`(bits + 1) × step`), bits 9–10 the lift-off code, bits 11–12 the polling code (8000, 4000,
  2000, 1000 Hz), bit 13 High-speed USB, bit 14 angle snapping, bit 15 right primary button.
- **Finalmouse** (`361d`): 63-byte output reports and input reports (ULX dongle 2/3, ULX mouse 4/5,
  Starlight X 1/2) with `[length, 0x80 | command, payload length, payload…]`; DPI command 16 (read
  3 on ULX), polling 17 (read 4 on ULX), battery 38 on Starlight X and voltage 5 on ULX (percent from
  the documented voltage curve).
- **Endgame Gear** (`3367`): OP1we and XM2we receiver ids; feature report 8, 16-byte payload
  (checksum sum to `0x55`), battery command `0x04`, percentage in byte 5 and charging in byte 6.
  OP1 8K product ids are recognised read-only.
- **CompX report-8 family** (`3554`, `36a7`, `373b`, `37b0`, `373e`): Teevolution, VGN, Scyrox,
  Pulsar's 4K receiver, WLMouse, Lamzu and the brands on CompX's shared vendor id, ATK/VXE and
  related hardware. 16-byte output report under report id 8 with checksum
  `0x55 − (8 + sum(bytes 0–14))`; commands `0x04` battery, `0x12` firmware, `0x08` read flash and
  `0x07` write flash. PeriHub reads profile bytes `0..0x2c` and `0xa8..0xb7` (polling scalar at 0,
  stage count 2, active stage 4, lift-off 10, 4-byte DPI stages from 12, debounce `0xa9`, motion sync
  `0xab`, angle snapping `0xaf`, ripple control `0xb1`). Polling codes are 8/4/2/1 for 125/250/500/1000
  Hz and `0x10`/`0x20`/`0x40` for 2000/4000/8000 Hz; a stage encodes DPI in 50-step units, with the
  Teevolution doubled high range (`dpiEx` flags) accepted by the shared decoder.
- **moddoMOUSE** (`2fe3`, usage page `ff`): numbered feature reports 2 (11-byte packed config:
  polling u16le, lift, DPI X u16le, DPI Y u16le, invert/swap, angle, deep sleep), 3 (firmware) and
  4 (battery percent/state with charger-present bit). Polling 125/250/500/1000 Hz, DPI 50–26000 in
  steps of 50, lift-off 1/2 mm.
- **Delux / Attack Shark X11** (`1d57:fa55/fa60/fa61/fa71`, interface 2): numbered feature report
  `0x06` (9 bytes) sets polling 125/250/500/1000 Hz as `[06, 09, 01, code, ff−code, 0…]`; PeriHub
  reads the same report and writes it only on a change. A budget feature report `0x04` carries the
  six-stage DPI table on the same family, left read-only in PeriHub for now.
- **Fantech** (`3151:503d`, usage page `ffff`, 64-byte feature report 0): command `0x90` reads DPI
  (slot byte 2, slot count byte 3, X table from byte 8 and Y table from byte 24, u16le), `0x83` reads
  the polling code (0..5 for 8000/4000/2000/1000/500/125 Hz), `0x10` writes the whole DPI table and
  `0x08` sets the polling code.
- **WALLHACK M-001** (`3879:1110`, usage page `ff1c`): report id 4, 63-byte body. Simple commands are
  `[0, 0, command, …]`; function-area reads/writes are `0xa4`/`0xa5` with a 16-bit little-endian
  address. Battery command `0xba`, polling rank at address 104 (rank table 125–8000 Hz), active DPI
  stage at 12, and the 9-byte DPI record at `77 + stage × 9` (u16le DPI at bytes 2–3).
- **Wooting** (`31e3`, usage page `ff55`): 8-byte feature command framing with magic `d1 da` and
  `get_version` command `0x01`; PeriHub reads the version string read-only.
- **Placeholder drivers** (read-only identification): Ninjutso current/legacy families (`093a`,
  `1915`), Orbital (`1915`, usage page `ff0a`), Microsoft Classic/Pro (`045e:0823`, `082a`), the
  Attack Shark GearHub ids (`25a7`), Keychron Launcher mice (`3434`: `ffc1` 8k collection, `8c` 1k,
  `ff0a` 4K/Nordic, `ff60` Nape Pro) and WALLHACK K-001 (`3879:0806`, `1caa:0806`, `ffa0`). They are
  listed so the device is recognised while its settings reads wait for hardware captures.

## Companion behaviour

The desktop companion pieces come from OpenMouse Bridge (MIT): a device picture lookup against
OpenLogi's asset mirror (`assets.openlogi.org` index with SHA-256 checked cache; generic icons
otherwise), per-app/game profiles with a safe offline-control journal that reads a baseline before
changing a mouse and restores it when the profile ends or on quit, process-based game detection,
low-battery alerts with a configurable cooldown, an on-screen alert banner, startup at login,
verified in-app updates and a local loopback HTTP API on `127.0.0.1:17846` with an Origin allowlist.
