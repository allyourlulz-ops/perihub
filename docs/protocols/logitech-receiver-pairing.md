# Logitech receivers: pairing, unpairing and the office-device options (fork addition)

This page belongs to the `logitech-unifying` fork of PeriHub. It describes what the fork's **Receivers** page
(`crates/perihub-core/src/hidpp/pairing.rs`, `app/src/pages/Receivers.svelte`) and the office-device options
(`crates/perihub-core/src/hidpp/controls.rs`) send. Nothing here has been tried on a receiver by the fork yet:
everything is experimental.

## Sources

- [OpenLogi](https://github.com/AprilNEA/OpenLogi) (MIT or Apache-2.0, taken under MIT), commit 51f444d:
  `crates/openlogi-device/src/pairing.rs`, `pairing/notification.rs`, `pairing/registers.rs` (the pairing state
  machine and the notification parser, ported to Rust that runs without async, with their copyright header kept) and
  `crates/openlogi-hidpp/src/receiver/unifying.rs` (registers 0x00, 0x02 and 0xB5).
- [Solaar](https://github.com/pwr-Solaar/Solaar) (GPL-2.0), facts only: which Nano receivers speak HID++ (`c534`
  with two slots, `c52f`), that they pair again but never unpair, the HID++ interface of the Nano receivers
  (interface 1), the Unifying pairing-information sub-registers (`0x20 + slot - 1`, wireless id at bytes 3–4 and kind
  at byte 7; name at `0x40 + slot - 1`), and how the Fn key swap features 0x40A0, 0x40A2 and 0x40A3 and the
  high-resolution scrolling feature 0x2120 are read and set. No code was copied.
- The Linux kernel's `drivers/hid/hid-logitech-dj.c` (GPL-2.0), facts only: the receiver ids and which ones are
  HID++ receivers.

## Messages

HID++ 1.0 messages to the receiver itself use device index `ff`:

| Request | Bytes |
|---|---|
| read a short register | `10 ff 81 RR 00 00 00` → `10 ff 81 RR p0 p1 p2` |
| write a short register | `10 ff 80 RR p0 p1 p2` → `10 ff 80 RR …` |
| read a long register | `10 ff 83 RR SS 00 00` → `11 ff 83 RR SS …(15 bytes)` |
| write a long register | `11 ff 82 RR …(16 bytes)` → `10 ff 82 RR …` |
| refusal | `10 ff 8f SUB RR EE 00` (`EE` = error; `07` = every slot taken) |

## Registers

| Register | Use |
|---|---|
| `00` notification flags | three bytes, big-endian: `000100` wireless (device connection), `000800` software present. A session reads them, adds both bits, and writes back what it read at the end. |
| `02` connections | read: byte 1 is the number of paired devices. |
| `b5` receiver information (long) | `03`: serial number (bytes 1–4). Unifying `20 + slot - 1`: pairing information; `40 + slot - 1`: name (`[sub, length, text]`). Bolt `50 + slot`: pairing information (kind at byte 1, wireless id little-endian at bytes 2–3). |

### Devices that do not tell their wireless id (0.16.0-logi.3)

Older HID++ 2.0 devices, such as the M325 (wireless id `400a`) behind a Nano receiver, answer 0x0003 without the
receiver transport bit, so their wireless id cannot be read from the device, and the fork's office-device table
(`crates/perihub-core/src/hidpp/models.rs`) never matched them: the app called the M325 "not supported yet". The
detection (`identify` in `crates/perihub-core/src/manager.rs`) now reads the slot's pairing information
(`b5`, `20 + slot - 1`; a read only, on Unifying `c52b`/`c532` and Nano `c52f`/`c534` receivers, never on Bolt or
LIGHTSPEED ones) when a device lists no wireless id or kind, and names the device from it. The receiver's kind nibble
(1 keyboard, 2 mouse, 3 numpad, 4 presenter, 8 trackball, 9 touchpad) becomes the HID++ 2.0 kind when the device has no
0x0005 type. On Windows the request goes to the receiver's short HID++ collection and the long answer is read on the
long one. Such a device is opened by its features as before: battery (0x1004, else 0x1000, else 0x1001), and the
wheel, pointer and button features it lists.
| `b2` (Unifying, Nano) | `01 00 SS`: open the pairing lock for `SS` seconds (30); `02 00 00`: close it; `03 NN 00`: unpair slot `NN` (Unifying only). |
| `c0` (Bolt) | `SS 01 00`: start discovery; `SS 02 00`: stop it. |
| `c1` (Bolt, long) | `01 00 ADDR(6) AUTH ENTROPY`: pair the device found (entropy 20 for a keyboard, 10 otherwise); `02`: cancel; `03 NN`: unpair slot `NN`. |

## Notifications during a session

| Sub-id | Meaning |
|---|---|
| `41` | a device linked (or its link went down: bit 6 of byte 1 set) in the slot named by the device index; kind in the low nibble of byte 1, wireless id little-endian at bytes 2–3 |
| `4a` | Unifying lock state: bit 0 of the address byte open, byte 1 an error |
| `4f` | Bolt discovery: two frames per device (address, kind and authentication; then the name), tied by a counter |
| `4d` | Bolt passkey: six ASCII digits; a keyboard types them and Enter, a mouse clicks them as 10 bits, left for 0 and right for 1, most significant first |
| `53`, `54` | Bolt discovery and pairing status: an error in byte 1; pairing done with the slot at byte 8 |

A Unifying or Nano session is open only once the receiver confirms it with `4a`; it gives up after 2 seconds
without it, and after 90 seconds in all. Any failure closes the lock (or stops the discovery) before the flags are
put back.

## Office-device options (HID++ 2.0)

| Feature | Read | Set |
|---|---|---|
| `2120` high-resolution scrolling | function 0: bit 0 of byte 0 | function 1 `[on]`, read back |
| `2200` mouse pointer | function 0: DPI (big-endian), flags (bits 0–1 acceleration, bit 2 "override the system's acceleration") | never |
| `40a0`, `40a2` Fn swap | function 0: bit 0 of byte 0 | function 1 `[on]`, read back |
| `40a3` Fn swap (K375s and newer) | function 0 `[ff]`: bit 0 of byte 1 | function 1 `[ff on]`, read back |

For the Fn swap, bit 0 set means F1–F12 do their media (special) actions and Fn gives the standard F keys; clear, the
other way round (as Solaar's `FnSwap` settings have it). Builds up to 0.17.0-logi.1 read it the other way round.

Like the other wheel and button settings, they stay in the device's RAM: PeriHub sets them again every time the
device connects, and **Back to the device's own wheels and buttons** puts back what it read when it connected.
