# Bloody mice and B820R keyboard (OpenRGB protocol)

Clean-room facts for the A4Tech Bloody mice and B820R keyboard that OpenRGB
recognizes. Only commands, byte layouts and identifiers were taken from OpenRGB's
GPL-2.0-or-later drivers; no OpenRGB code was copied. None has been tried with
PeriHub.

## Mice: W60 Pro, W70 Max, W90 Max and W90 Pro

Transport: USB, HID interface 2, usage page `ff33`, usage `0529` (W60 Pro), `0518`
(W70 Max), `053d` (W90 Max) or `054d` (W90 Pro).

Every setting is a 64-byte numbered feature report, report number `07`. Its first
six bytes are always `07 03 06`; the third byte is the command:

- `01`: take control. It is sent as `07 03 06 01 00 00 00 00`, then again with
  byte 3 set to `00` and byte 8 set to `01`.
- `02`: direct colour. Byte 3 is `00`, bytes 4 to 7 are zero, and each LED uses
  three bytes starting at `8 + 3 * index`: red, green, blue.

There is no command to read the lighting back and nothing is stored in the mouse:
the colours last until it is turned off or another program changes them.

The LEDs, by index, are:

- W60 Pro: 14 scroll wheel; 0, 1, 2, 9, 3, 4, 5 and 6 the mid line; 10 the logo;
  8, 7, 13, 12 and 11 the rear.
- W70 Max, W90 Max and W90 Pro: 14 scroll wheel; 7 the logo; 13 down to 0 the
  rear.

## Keyboard: B820R

Transport: USB, HID interface 2, usage page `ff52`, usage `0210`.

Every setting is a 64-byte numbered feature report, report number `07`.

- Control: `07 03 06 01 00 00 00 00`, then the same with byte 3 `00` and byte 8
  set to `01` to take control, or `00` to release it.
- Direct colours: six reports with command bytes `07` to `0c` (red for keys 0–57,
  red for keys 58–103, green for keys 0–57, green for keys 58–103, blue for keys
  0–57, blue for keys 58–103). Bytes 4 and 5 are zero, and colours start at
  byte 6: key `i` is at `6 + i % 58`, one byte for that channel.

There is no command to read the lighting back and nothing is stored in the
keyboard: changes last until the keyboard is turned off or another program
changes them. PeriHub never opens interface 0, which carries typing.
