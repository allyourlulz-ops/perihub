# Logitech Litra lights: Glow and Beam

PeriHub supports the **Logitech Litra Glow** (`046d:c900`) and **Logitech Litra Beam** (`046d:c901`) on the vendor
HID collection usage page `ff43`, usage `0202`. The code is `crates/perihub-core/src/litra.rs`; the page is
`app/src/pages/Litra.svelte`.

## Sources and licenses

- [OpenLogi](https://github.com/AprilNEA/OpenLogi), MIT (the project is dual-licensed MIT or Apache-2.0; used under
  MIT here): the fixed Litra report, its 20-byte layout, command bytes and the native brightness bounds of the two
  models (from `crates/openlogi-device/src/write/litra.rs`), and the ranges used by `litra-rs` (`timrogers/litra-rs`,
  MIT, `src/lib.rs`; facts only, no code copied). See `THIRD-PARTY-NOTICES.md`.
- The HID++ `0x1990 Illumination` feature layout was re-created clean-room from protocol facts in OpenLogi's
  `openlogi-hidpp` (0BSD, Copyright (c) 2025 Lukas Schulte Pelkum) and `openlogi-device-registry` (MIT OR
  Apache-2.0): 0x1990's functions 0–4 and 7–9, the `ControlInfo` layout (capabilities, minimum, maximum, resolution,
  maximum levels), the big-endian 16-bit values, the effective maximum at function 12 from version 1 and the
  Hid++ error answers. No code from those two subcrates was copied.

## Fixed report (no readback)

A fixed 20-byte output report, whose header is also a HID++ long report to device index `0xff`, feature index `4`,
software id `0x0c`:

| Byte(s) | Value |
|---|---|
| 0 | report number `0x11` |
| 1–2 | `ff 04` |
| 3 | command: `1c` power, `4c` brightness, `9c` colour temperature |
| 4 | for power: `00` off or `01` on |
| 4–5 | for brightness: lumens, big-endian 16-bit |
| 4–5 | for colour temperature: kelvin, big-endian 16-bit |
| rest | zero |

Native brightness ranges: Glow 20–250 lumens, Beam 30–400 lumens. Colour temperature 2700–6500 K in steps of
100 K. Percent brightness on the page maps onto the native range.

## HID++ `0x1990 Illumination` (readback)

The light is asked on device index `0xff`, long reports (`0x11`), software id `0x0b`:

| Function | Use |
|---|---|
| 0 | on/off state: byte 0 bit 0 |
| 1 | set on/off: byte 0 `00` or `01` |
| 2 | brightness info (long reply): byte 0 capabilities, bytes 1–2 minimum, 3–4 maximum, 5–6 resolution, byte 7 low nibble maximum levels |
| 3 | current brightness in lumens, big-endian |
| 4 | set brightness: `[hi, lo, 00]` |
| 7 | colour temperature info (same layout as function 2, in kelvin) |
| 8 | current colour temperature, big-endian |
| 9 | set colour temperature: `[hi, lo, 00]` |
| 12 | effective brightness maximum (from feature version 1, with capability bit 3): big-endian, `0` none |

PeriHub first sends the root ping (feature `0x0000`, function 1 with `5a`) and looks `0x1990` up through the root
feature (function 0). A light that does not answer, or lists `0x1990` but cannot be read, uses the fixed report and
shows the last value sent. Every HID++ write is read back. Changes are refused in read-only mode.
