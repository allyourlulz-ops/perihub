# Logitech keyboards: backlight (0x1982), Easy-Switch (0x1814) and host details (0x1815)

What PeriHub reads and changes on a Logitech HID++ 2.0 keyboard that lists these features, on its own connection or
behind a receiver. The code is `crates/perihub-core/src/hidpp/keyboard_state.rs`; the device page shows the state and
the controls (`app/src/components/LogitechHosts.svelte`, `LogitechBacklight.svelte`).

**Sources.** Solaar (GPL-2.0, master of 2026-12: `lib/logitech_receiver/hidpp20.py`, class `Backlight`, and
`settings_templates.py`, the `Backlight2*` and `ChangeHost` settings) gave the original backlight and Easy-Switch
reads. The host details, host switching, host renaming and backlight writes use protocol facts re-created clean-room
from OpenLogi's MIT devices and its 0BSD `openlogi-hidpp` / Apache-2.0 `openlogi-device-registry` subcrates
(`crates/openlogi-device/src/write/easy_switch.rs`, `fn_lock.rs`, `backlight.rs`): 0x1815 HostsInfo functions 0, 1,
3, 4 and 7, the bus and OS type numbers, the 14-byte name chunks and the 0x1982 write bytes. No code from the 0BSD or
Apache subcrates was copied. Logitech's own public HID++ 2.0 repository (`Logitech/cpg-docs`) lists the features by
name and documents only the root feature (0x0000) in full. Feature ids as in the keyboards' own feature tables.

## What PeriHub reads

Reads are in `READ_ONLY_CALLS` in `hidpp/mod.rs`, enforced by `Access::ReadOnly`:

| Feature | Function | Answer |
|---|---|---|
| 0x1814 Easy-Switch | 0 | byte 0: number of hosts; byte 1: the current host, counted from 0 |
| 0x1815 HostsInfo | 0 | byte 0 capabilities (bit 1 `SET_NAME`), byte 2 host count, byte 3 current host slot (`ff` none) |
| 0x1815 HostsInfo | 1 | for a slot: index, status (1 paired), bus type (1 Unifying, 2 USB, 3–4 Bluetooth, 5 Bolt), descriptor pages, name length, maximum name length |
| 0x1815 HostsInfo | 3 | 14 bytes of the slot's name from a byte offset |
| 0x1815 HostsInfo | 7 | the slot's OS type and version (major, big-endian minor and patch) |
| 0x1982 backlight | 0 | byte 0 enabled; byte 1 options, mode in bits 3–4; byte 2 capabilities (bit 3 automatic, bit 4 temporary, bit 5 fixed level); bytes 3–4 effects; byte 5 level; bytes 6–11 durations little endian in 5-second units |
| 0x1982 backlight | 2 | version 3 and newer: byte 0 number of levels, byte 1 current level, byte 2 status, byte 3 effect |

Host names are read after the connection's transcript is stopped, so they stay out of public test reports.

## What PeriHub changes (experimental)

- **Switch computer**: 0x1814 function 1 with `[host]`, sent without waiting for a reply: the keyboard resets and
  leaves this computer. Functions 2 and up (host cookies) are never sent.
- **Rename a paired host**: 0x1815 function 4, `[slot, offset, 14 bytes of the zero-padded name buffer]` for the
  whole maximum name length, then read back and compared. Only when the device advertises capability bit 1.
- **Backlight**: 0x1982 function 1, `[enabled, options byte (mode in bits 3–4, other bits preserved), 0xff effect
  unchanged, level, four little-endian durations]`, then read back. Every byte the change does not touch is written
  back as read. Level changes need version 3 and a fixed-level mode; automatic/fixed switching keeps the level shown
  now; the timer sets the two inactivity durations in 5-second steps up to 7200 seconds. The keyboard keeps it.
- **Fn lock**: see `docs/protocols/logitech-receiver-pairing.md`; on multi-host keyboards 0x40A3 writes address the
  current host slot from 0x1815 instead of `ff`.
