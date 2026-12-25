# OpenMouse Bridge brands (clean-room drivers)

How PeriHub talks to the mice and keyboards OpenMouse Bridge supports, written from the published
protocol facts of [OpenMouse mouse-protocol](https://github.com/OpenMouse-Project/mouse-protocol)
and [OpenMouse keyboard-protocol](https://github.com/OpenMouse-Project/keyboard-protocol)
(AGPL-3.0; facts only, no code copied). The drivers live in
`crates/perihub-core/src/peripheral/openmouse.rs` and its `keychron.rs`, `ninjutso.rs`,
`orbital.rs` and `microsoft.rs` submodules; **none has been tried with PeriHub yet**.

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
- **Orbital** (`1915`, usage page `ff0a`, usage `1`, 64-byte report 0): Ghost / Pathfinder V2
  (`080c`) and its receiver (`080b`) use the DMS v2 protocol; Pathfinder V1 (`0747`) and its
  receiver (`0746`) use the DMS protocol. A request has its command family in byte 0 (bit 6,
  `0x40`, routes it through the receiver to the mouse), an opcode in byte 2, a subcommand in
  byte 3, payload from byte 4 and a checksum in byte 63: `0xa1 − Σ bytes 0–62`, computed after
  the route bit is set. Replies keep the family and subcommand, with `0x40` added on the
  receiver. The handshake and power query is `[0x01, 0, 0x81, 0x01]` (sent unrouted first for
  the handshake, where a DMS v2 receiver reports its paired mouse's vendor and product ids in
  bytes 6–9; the power read is routed): byte 3 is `1`, battery state and percent are at bytes
  5/6 on DMS and 10/11 on DMS v2 (state 1 charging, 2 full, and state 3 charging on DMS and
  normal on DMS v2),
  and the active profile is at byte 7 or 12. The protocol facts have no firmware version
  command, so PeriHub shows the protocol revision (`DMS protocol` or `DMS v2 protocol`) as
  firmware, as OpenMouse does. DPI is 50–30000 in steps of 50 across five X/Y stages, polling
  is 125/500/1000/2000/4000/8000 Hz (DMS: 125/500/1000), and lift-off is 0/1/2 (Low/Medium/High).
  - **DMS (Pathfinder V1)** reads `[0x04, 0, 0x81, 0x01]`: byte 4 flags (bit 0 angle snapping,
    bit 1 high performance, bit 4 ripple control, bit 5 motion sync, bit 6 full speed, bit 7
    wheel reverse), byte 5 the polling code (0 or 1 for 125 Hz, 2 for 500, 3 for 1000), byte 6
    the enabled-stage mask, byte 7 the active stage (0-based), bytes 8–27 five X/Y little-endian
    16-bit stages (X then Y), byte 43 lift-off code, byte 44 signed angle tuning, bytes 52–53
    sleep seconds and byte 54 debounce. Changes write `[0x04, 0, 0xb5, 0x02]` with the same
    layout, `[0x04, 0, 0x84, 0x04]` polling code at byte 4, `[0x04, 0, 0x84, 0x0a]` flags,
    lift-off and angle at bytes 4–6, and `[0x04, 0, 0x86, 0x0e]` sleep at bytes 4–7 and
    debounce at byte 8, each followed by the save command `[0x0a, 0, 0x81, 0x01]`.
  - **DMS v2 (Ghost / Pathfinder V2)** splits the settings. `[0x04, 0, 0x81, 0x01]` carries
    bytes 4–10 angle snapping, ripple control, motion sync, full speed, max speed (high
    performance), lift-down and glass; byte 11 lift-off; byte 12 signed angle; byte 13 active
    stage; byte 14 enabled-stage mask; bytes 15–35 five X/Y 16-bit stages; bytes 43–57 five
    RGB stage colours. `[0x04, 0, 0x83, 0x03]` carries sleep seconds in bytes 4–5 and 6–7,
    polling code in byte 8 (0 or 1 for 125 Hz, then `index + 1`), debounce in byte 9, quick
    response in byte 10, wake flags in bytes 11–13, wheel reverse in byte 14 and pass-through
    bytes 15–19. Changes write `[0x04, 0, 0xbc, 0x02]` for the sensor block and
    `[0x04, 0, 0x90, 0x04]` for the system block, each followed by `[0x0a, 0, 0x81, 0x01]`.
  PeriHub changes DPI stages, polling rate and lift-off distance only, preserving the other
  fields on write, and reads back the settings after every change. No pairing commands.
- **Microsoft Classic and Pro IntelliMouse** (`045e:0823` Classic on the Consumer Control
  collection, usage page `000c`, usage `1`; `045e:082a` Pro on the vendor collection, usage page
  `ff07`, usage `212`): requests are feature reports with report id `24`, holding a property id,
  a length or read-marker byte and the data. Read requests use the read property id with byte
  `01`; the answers come in input report `27`, fetched by a control transfer of that input
  report. The Classic is on a Consumer Control collection whose interrupt report Windows hides,
  and the Pro's descriptor declares report `27` as an input report whose event payload is only
  an acknowledgement; both answer the control transfer, so PeriHub reads it through the native
  HID call. Property `97`/`96` reads/writes DPI as a little-endian 16-bit value (the Classic
  writes a leading zero byte and two value bytes, 400–3200 in steps of 200; the Pro writes the
  two value bytes, 200–16000 in steps of 50). `84`/`83` reads/writes polling on the Pro (code
  `02`/`01`/`00` for 125/500/1000 Hz; the Classic is fixed at 1000 Hz); `b6`/`b8` reads/writes
  lift-off on the Pro (`00` reads Low, any higher value reads High; writes `00` or `01`; the
  Classic has no lift-off setting). `b3`/`b2` are the documented colour read/write, not used by
  PeriHub. Write reports are 32 bytes on the Classic and 73 on the Pro, report id included. The
  facts give no firmware or battery property (both mice are wired), so PeriHub leaves those
  unread. No pairing commands.
- **Keychron Launcher mice** (`3434`): Launcher picks one of four HID collections, and PeriHub's
  clean-room driver handles each of them. Reads are firmware, battery, active DPI, polling rate and
  lift-off distance; changes are DPI stage values, polling rate and lift-off distance only (no pairing
  commands, buttons, lighting or profiles).
  - **8k collection** (`ffc1`, 63-byte numbered output report `b3` and 20-byte `b5`; answers on `b4`
    and `b6`): `04` reads the ASCII firmware and `06` the status. Status byte 1 is the active profile,
    bytes 2–4 give each connection (USB, 2.4 GHz, Bluetooth) a low nibble DPI stage and high nibble
    polling gear, bytes 5–14 hold five little-endian 16-bit DPI stages, byte 15 holds the 2-bit
    lift-off code (bits 0–1), ripple (2), angle snapping (3), motion sync (4) and reversed scroll (6),
    byte 16 the stage count, byte 17 debounce, byte 18 sleep minutes and byte 19 battery (low 7 bits
    percent, bit 7 charging). Bytes 26/53/60 (or, from protocol version 6, bytes 11–13 and 15 of the
    `02` answer) are feature flags: byte 0 bit 3 reports DPI limits at status bytes 40–42, bit 4
    rewritable polling gears; byte 2 bit 1 keeps separate polling tables; byte 3 bit 4 selects the
    lift-off level byte. Bytes 43–48 index the six rates 125/500/1000/2000/4000/8000 Hz, byte 49
    their count and byte 61 holds the lift-off level (low nibble) and count (high nibble). `40`
    writes the DPI block (active stage in bytes 1–3, five stages from byte 4, count in byte 14), `41`
    writes the polling gear/table (or `4b` reads both connection tables and `4a` writes them), and
    `42` writes sensor options: lift-off code or level, ripple/angle/motion sync as 1 on or 2 off,
    scroll direction as 2 reversed or 1 forward, 20K FPS as 2 on or 1 off, and the lift-off level byte.
    Writes are acknowledged by `e4 <code> <command>`, code 0 success; the 8k protocol stores them
    without a save command.
  - **1k collection** (`8c`, 20-byte feature report `51`): the same command set and status layout as
    the 8k collection, with fixed polling gears 0–2 for 125/500/1000 Hz. `06` returns identity and
    battery (byte 9 connection, byte 10 percent, low nibble parameter and byte 11 bits 0–1 charge
    state), `04` the ASCII firmware, and `07` the status block; `40`, `41` and `42` write the same
    DPI, polling and sensor blocks.
  - **4K collection** (`ff0a`, 64-byte report 0, byte 63 checksum `a1 − Σ bytes 0–62`; byte 0 OR
    `40` routes through a receiver, whose replies echo that bit): `00 81 00` reads version (model ID
    in bytes 4–5; firmware from bytes 9 and 8 nibbles), `01 81 01` power (charge state byte 5,
    percent byte 6, profile byte 7) and `04 81 01` settings (flags byte 4, polling byte 5 where 0 or
    1 is 125 Hz and n+1 is the n-th higher rate of 125/500/1000/2000/4000 Hz, stage mask byte 6,
    active stage byte 7, five X/Y little-endian 16-bit stages from byte 8, lift-off code byte 43
    (1 = 1 mm, 2 = 2 mm), sleep seconds byte 52 and debounce byte 54). `04 b5 02` writes the same
    block (flags masked `b1`, stage mask `(1 << count) − 1`) and `0a 81 01` saves it.
  - **8K Nordic collection** (`0xff0a`, same 64-byte framing and routing): models are the G3 Air
    (`d077`) and LM7 Air (`2801`), with receivers `d05b` and `d078` reporting the paired mouse's
    vendor and product ids in bytes 6–9 of the unrouted `01 81 01` status reply. `00 81 00` gives
    firmware (byte 9 major, byte 8 nibbles), `04 81 01` the sensor block (flags bytes 4–10:
    angle snapping, ripple, motion sync, full speed, 20K FPS, lift-down, glass; lift-off code byte 11
    where 0/1/2 = 0.7/1/2 mm; signed angle byte 12; active stage 13; stage mask 14; five X/Y pairs
    from 15; stage colours from 43), `04 83 03` the system block (sleep seconds bytes 4–5, Bluetooth
    sleep 6–7, active gear 8, debounce 9, reserved 10–19, gear mask 20 and table 21–26; a second 2.4
    GHz set at 28–35 from firmware 1.6.0), and `01 81 01` power (charge state byte 10 with 3 as
    none, percent 11). `04 bc 02` writes the sensor block, `04 98 04` or `04 a0 04` the system block
    (two gear sets), and `0a 81 01` saves either.
  - **Nape Pro** (`ff60`, raw HID usage `61`, 32-byte report 0): command `a1` reads the ASCII
    firmware; misc group `a7` exposes `0d` polling (all-zero reply means 1000 Hz and 125/500/1000 Hz;
    otherwise bit mask byte 5 over 8000/4000/2000/1000/500/250/125 Hz with the active index in byte
    6), `0e` sets the polling gear, `31` reads battery (percent byte 2, charge state byte 3),
    `20` orientation, `21`/`22` read/select the DPI stage, `24`/`23` read/write a stage's DPI in
    50–4000 steps of 50, and `36`/`37` read/write the custom DPI used when an active stage refuses
    the 16-bit value. Nape Pro exposes no lift-off distance. Its Link receivers `d026` and `d029` are
    checked (orientation under 8, DPI in range) before anything is written.
- **Ninjutso Sora V2** (`1915`, legacy protocol): feature report `5` carries a 31-byte payload
  (`command, 0, 0, 1, 0, profile, 22, 0, value`). Command `13` reads the profile, `9` the firmware
  (the four bytes at reply positions 12, 11, 10 and 9, as hex digits; selector `0` for a wireless
  mouse and `4` for the receiver or a wired mouse), and `40` the paired mouse's USB product id
  (little-endian at bytes 9–10) on a receiver. Feature report `4` carries command `38`: a settings
  block of 703 bytes (73 on the 8K receivers `ae8c` and `ae8a`), with a 16-bit little-endian sum
  of bytes 0–700 at bytes 702–703 (or bytes 0–70 at 72–73). Its data begins at byte 9: battery
  percent at 7, charging at 8, stage count at 11 (1–4), four little-endian 16-bit DPI stages at 12
  (encoded as `(value + 1) × 50`), active stage at 20 (0-based), lift-off code at 22 (`0`/`1`/`2` =
  Low/Medium/High; Low only on the 3950 ids `ae14`, `ae15` and `ae16`), and polling code at 24
  (`0`–`3` = 1000/2000/4000/8000 Hz on the 8K receivers, otherwise fixed at 1000 Hz). Command `5`
  writes the whole DPI table (stage count at payload byte 8, four little-endian 16-bit stages
  from payload byte 9), command `10` writes the polling code, and command `11` writes the lift-off
  code. Each write is read back from the settings block.
- **Ninjutso Sora V3 and TEN / TEN AIR** (`093a`, current protocol): feature report `6` carries a
  15-byte payload (`command, 0, 0, 1, 0, argument count, profile, arguments`); the mouse answers
  in feature report `6` after about 30 ms, with another attempt after 60 ms while it is busy. The
  answer echoes the command at byte 1 and carries the value from byte 8 (or from byte 7 when the
  host strips the report id). Reads use command `16` for the profile, `18`/`17` for battery
  percent and charging, `21` for firmware (argument `0` for the mouse, `1` for the receiver; three
  bytes shown in reverse order), `28` for the active DPI stage (0-based), `30` for the stage count
  (1–4), `4` with the stage as argument for a stage's DPI (16-bit little-endian value and a
  tenths byte), `6` for polling (`1`–`4` = 1000/2000/4000/8000 Hz), `8` for lift-off
  (`0`/`1`/`2` = Low/Medium/High), and `167` for the paired mouse's USB product id on a receiver
  (little-endian in the first two value bytes). Sora V3 (`e010`, or its receiver `eb02` when paired
  with one) takes 1-DPI steps from 1 to 45000; TEN / TEN AIR (`e020`, `ea01`, `eb01`) encode DPI as
  `(value + 1) × 50` from 50 to 30000 in steps of 50. Changes use command `3` with `[stage, low,
  high, tenths]` for one DPI stage, command `5` for polling and `7` for lift-off; before a DPI
  stage write feature report `3` pauses the sensor with `[27, 26, 0, 0, 1]` and resumes it with
  `[28, 27, 0, 0, 1]`. Each write is confirmed by reading it back (up to 16 attempts) before it
  counts as done.
- **Placeholder drivers** (read-only identification): the Attack Shark GearHub ids (`25a7`) and
  WALLHACK K-001 (`3879:0806`, `1caa:0806`, `ffa0`). They are listed so the device is recognised
  while its settings reads wait for hardware captures.

