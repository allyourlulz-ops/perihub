# OpenRGB mouse and keyboard protocol families

Clean-room notes for the OpenRGB mice and keyboards that PeriHub recognizes but did not drive before. The
facts (controller family names, USB ids, names, kinds and the shape of each protocol) come from OpenRGB's
detector list and controller sources (GPL-2.0-or-later); no OpenRGB code was copied and no decompiled vendor
software was used. OpenLogi and OpenMouse Bridge were not used for these families.

The device table is `crates/perihub-core/data/openrgb-mice-keyboards.tsv`, imported from OpenRGB's detector
list as facts only. `peripheral/openrgb_families.rs` turns the rows not already listed by a PeriHub driver
into read-only catalogue entries. Each family's page states why it is read-only: an OpenRGB controller that
sends lighting without a command that reads the current colours, effect or brightness back cannot be verified
after a change, so PeriHub does not write it blind. Safe changes in PeriHub go through the standard backup,
read-back and 15-second undo. Every keyboard is kept off its typing interface: on Linux the peripheral
thread reads the node's report descriptor and refuses a node that carries typed keys, and the generated udev
rule names the vendor collection interface OpenRGB uses, and leaves keyboards whose configuration shares interface
0 closed on Linux. Mice are opened on interface 0, which carries only movements and clicks. No pairing command is
sent.

## QMK Keychron

`QMK Keychron` (91 models, `3434:*` and other ids OpenRGB lists) speaks QMK's VIA protocol over the raw HID
collection. PeriHub already has a QMK/VIA and Vial driver and its QMK keyboards page; the catalogue entries
from OpenRGB only add the model ids. They are not opened as generic peripherals a second time. The QMK
page reads the firmware/protocol version, the lighting channels or VialRGB mode, effects, speed, colour and
brightness, and changes them through VIA/Vial commands with read-back and save-to-memory.

## A4Tech Bloody

`BloodyMouse` (W60 Pro, W70 Max, W90 Max, W90 Pro, MP 50RS) and `A4Tech Bloody B820R` use the 64-byte numbered
feature report number `07` introduced in `docs/protocols/openrgb-bloody.md` (header `03 06`, take-control
command `01`, direct colour `02` on mice, six per-channel key reports `07` to `0c` on the B820R). The mice
and the keyboard have no read command; the existing PeriHub driver sends one LED at a time as blind settings.
`MP 50RS` is a 10-LED mouse mat layout of the same protocol.

## Keyboards and mice whose OpenRGB controller is write-only

These families send a fixed feature or output packet describing the effect, colours and brightness, and
OpenRGB never asks the device for its current state. PeriHub lists them read-only with that reason.

- **ASUS Aura** (`Asus Aura Keyboard`, `Asus Aura TUF Keyboard`, `Asus Aura Mouse`, `Asus Aura Spatha`,
  `Asus Aura Strix Evolve`, `Asus Aura Core`, `Asus Cerberus Mech Keyboard`, `Asus Sagaris Keyboard`,
  `Asus Strix Claw`, `Asus AURA Core`): 65-byte output reports on the vendor collection (`FF00` for Aura
  keyboards/mice, `0008` for first-generation Spatha/Evolve, `FF01`/`FF02` for legacy Claw/Cerberus/Sagaris).
  Keyboards send per-key colour frames and mode packets; mice send zone colours. OpenRGB reads the firmware
  version/layout on some keyboards but has no command for the lighting itself.
- **Cherry** (`Cherry Keyboard`, 25 models): interface 1 usage page `FF1C`; 64-byte output reports with
  `04` as first byte, command `01` begin, `02` end, `08` set parameter (mode, brightness, speed, direction,
  colour), `0b` custom per-key colour data in 8-byte chunks; checksum in bytes 1-2. No state read.
- **Cooler Master** (`Coolermaster Masterkeys Keyboards`, 18 models, interface 1 usage `FF00`): 64-byte
  reports with mode/effect registers and per-key colour data; V3 models read the active onboard profile
  register only, not the lighting colours. `Coolermaster Master Mouse` includes MM712 on interface 3
  (`FF0A`, usage 2) and the MP750 mouse mats; PeriHub's own Cooler Master driver covers MM530/MM711/MM720/MM730.
- **Corsair older peripherals** (`Corsair Peripheral`, 30 models, interface 1 usage `FFC2`): the older
  Corsair command protocol (`07` set, `0e` get). Zone colours are sent by `07 25` and the identification is
  read by `0e 01`; OpenRGB does not read the zone colours back. PeriHub's verified legacy drivers cover the
  K55 RGB, SCIMITAR RGB and HARPOON RGB. `Corsair Peripherals V2 Hardware` adds two V2 mice on interface 1;
  the V2 protocol speaks 65-byte SET/GET transactions with 1025-byte block writes and has no colour read-back.
- **HyperX** (`HyperX Alloy Elite`, `Alloy Elite 2`, `Alloy FPS`, `Alloy Origins`, `Alloy Origins Core`,
  `Alloy Origins 60 and 65`, `Origins 2 65`, `Eve 1800`; mice `Pulsefire FPS`, `Pulsefire Surge`,
  `Pulsefire Raid`, `Pulsefire Haste`, `Pulsefire Dart`): LED/effect colour writes on the vendor collection
  (`FF90`/`FF01`/`FF00`), with mice using direct per-LED packets and keyboards mode/colour frames. No
  lighting state is read.
- **Roccat** (`Roccat Vulcan Keyboard`, `Roccat Horde Aimo`, `Roccat Kone Aimo`): feature reports for mode
  and colour channels; the Vulcan/Horde keyboards and the Kone Aimo mouse have no read-back of the current
  lighting in OpenRGB. `Roccat Burst Mouse`, `Roccat Kone Pro Mouse`, `Roccat Kone Pro Air Mouse` and
  `Roccat Kone XP Mouse` use checksummed flash blocks (the XP reads a 0xAE-byte mode block and the others
  read their flash packet before writing); PeriHub lists them read-only until that write sequence is verified.
- **Lenovo** (`Lenovo 4 Zone USB`, `Lenovo USB`, `Lenovo Legion K510`, `Lenovo Legion M300`): full-state
  packets; the 4-zone controller sends a 20-byte state packet (effect, speed, brightness, four zone colours,
  wave directions), the USB controller sends instruction packets (`B2` software mode, zone LED colours,
  `B1` hardware mode), and the Legion K510/M300 use their own vendor pages. No current lighting read.
- **MSI** (`MSI 3 Zone Keyboard`, `MSI GL66 Mystic Light Keyboard (64 Byte)`, `MSI MS-1565 Mystic Light
  Keyboard (64 Byte)`, `MSI Laptop SteelSeries RGB`, `MSI Vigor GK30`): Mystic Light state/colour reports
  on `00FF`/`FF01` vendor collections; write-only in OpenRGB.
- **Razer** additional keyboards (BlackWidow V4 Pro 75% wired/wireless, V4 TKL, V4 Low Profile TKL, V4
  series ids not yet in PeriHub's OpenRazer table): Razer's class/command feature reports (report `00` with
  command classes for brightness, lighting effect and per-key frames) are read and written by PeriHub's
  existing Razer keyboard driver for listed models; these six ids are listed read-only until their OpenRazer
  facts (interface, wait, transaction ids) are added.
- **SteelSeries Apex** additional models (`Steel Series APEX`: Apex 9 Mini, Apex M750, Apex Pro 3, Apex
  Pro TKL, Apex Pro TKL 2023 wired/wireless, Apex Pro TKL Gen 3 wired/wireless; `Steel Series APEX; Steel
  Series Apex (Old)`: Apex OG/Fnatic, Apex 350): vendor-collection reports (`FFC0` or output reports) with
  brightness and direct per-key frames; these models are not in PeriHub's Apex table and have no lighting
  read-back in OpenRGB.
- **EVGA keyboards** (`EVGA USB Keyboard`: Z15/Z20): interface 1 usage `0008`; feature reports beginning
  `06 EA 02` or `07 EA 02 0C` with a checksum over the colour bytes, direct per-key `04 EA 02 01` frames.
  OpenRGB reads per-mode brightness/speed/colours with a mode status read (report `07 EA 02 0C 01`); PeriHub
  currently lists them read-only until its EVGA driver is extended from the X12/X20 mice.
- **Corsair V2 hardware** is listed above with the older Corsair family.

## Single-protocol and regional families

Each of these families has its own small HID protocol, described here from OpenRGB's detector and controller
facts. They send colour/effect packets and have no lighting read-back.

- **Alienware/Dell** (`Alienware AW410 Keyboard`, `Alienware AW510 Keyboard`, `Alienware`): AW410K/AW510K
  use 0x42-byte vendor reports on interface 2, usage page `FF00` (mode/colour packets); the Dell G Series
  LED Controller (187c:0550/0551) uses 0x42-byte reports with a 3-byte header, platform id, firmware read,
  per-zone colour/mode writes and a dim command. The controller reads platform/firmware only; lighting is not
  read back.
- **AOC** (`AOC GK500`, `AOC GM500`): 64-byte feature reports on usage page `FF19`; keyboard has per-key
  colour frames; the mouse sends colour/brightness packets. No read-back.
- **Anne Pro 2** (`Anne Pro 2`, five ids): interface 1, 64-byte reports with a 0x0b header and per-key colour
  and mode commands; write-only.
- **Areson** (`Areson`: ZET Edge Air Pro/Elit, Redragon M914 NIX, M901P-KS): interface 1 usage page
  `FF02` usage 2; 64-byte feature reports for colour and mode; write-only.
- **Cougar** (`Cougar 700K Evo Keyboard`, `Cougar Revenger ST`): 700K Evo uses interface 3 usage `FF00`;
  the mouse uses interface 0 usage `0001`; colour and mode packets, write-only.
- **Dark Project** (`Dark Project KD3B V2`): interface 2 usage page `FFC2` usage 4, feature reports for
  per-key/effect colour; write-only.
- **Das Keyboard** (`Das Keyboard Q4/Q5/Q5S RGB`): interface 1; 65-byte feature reports starting `EA`,
  per-key colour (`EA 03`) and apply/terminate packets; reads the firmware version string only, not lighting.
- **Ducky** (`Ducky Shine 7/One 2 RGB`, `Ducky One 2 RGB TKL`): interface 1, 64-byte feature reports for
  per-key colour and effects; write-only.
- **Epomaker/Attack Shark** (`Epomaker TH80 Pro`, `Attack Shark K86`): interface 2; 64-byte feature
  reports with a `55 AA`-style header, effect pages and per-key colours; write-only.
- **Fnatic** (`Fnatic Streak/miniStreak/Streak65`): interface 1, 64-byte feature reports for colour and
  mode; write-only.
- **Genesis** (`Genesis Thor 300`): 64-byte feature reports for mode and zone colours; write-only.
- **Gigabyte Aorus mouse** (`Gigabyte Aorus M2`): vendor HID feature reports for colour and mode; write-only.
- **Holtek** (`Holtek USB Gaming Mouse 04d9:a070`): interface 1 usage `FF00` usage 2; 64-byte feature
  reports for colour; write-only.
- **Instant Microelectronics** (`Instant mouse`: Advanced GTA 250, Anko KM43243952/KM43277483, AntEsports
  GM600): interface 1 usage page `FF01` usage 1; 64-byte feature reports `07 13` (mode) and `07 14`
  (colour in 4-bit channels per LED loop). Write-only.
- **Ionico** (`Ionico-II 17`): 32-byte vendor packets (`FF12`/`FF03`); write-only.
- **Keychron Gaming Keyboard 1** (`Keychron Keyboard`, 05ac:024f): interface 0 usage page `0001` usage 6;
  65-byte feature reports with a `0x??` header, effect pages and per-key blocks; write-only.
- **Laview/Tecknet/Trust** (`Laview Technology Mice`: Glorious Model I 22d4:1503; `Tecknet Mouse` 04d9:fc05;
  `Trust GXT 114` usage `FF00`, 160-byte feature report; `Trust GXT 180` usage `FFA0`): vendor feature
  reports for colour/mode; no lighting read-back. The Trust GXT 114 only checks that its report answers.
- **Lexip** (`Lexip Mouse`: Np93 ALPHA, 04d8:fd0a): interface 0 usage `0001` usage 2; feature reports for
  colour; write-only.
- **MNT** (`MNT Reform Keyboard`, `MNT Pocket Reform Keyboard`): keyboard HID collection, feature reports
  for per-key colours/modes; write-only.
- **Mountain** (`Mountain Everest`): interface 3 usage `FF00` usage 1; 64-byte output/feature reports for
  direct colours, edge colours, effects and brightness; the wheel configuration is read, the key lighting is
  not.
- **Mintaka** (`VSG Mintaka`, 05ac:0256): interface 0 usage `0001` usage 6; same family of 32-byte reports
  as Keychron/Epomaker (effect page, per-key blocks, apply); write-only.
- **N5312A** (`N5312A USB Optical Mouse`, 4e53:5406): vendor feature reports for colour; write-only.
- **NZXT** (`NZXT Lift`): interface 0 usage `FFCA` usage 1; feature reports for colour; write-only.
- **Patriot Viper V550** (`Patriot Viper V550`): vendor feature reports for colour; OpenRGB's `GetMode` returns
  the software-cached mode, not a device read; write-only.
- **Redragon** (`Redragon Mice`: M602/M711/M715/M716/M801/M808/M810/M908/M921/M987): 64-byte feature
  reports with report id `07` and a command byte for colour/mode; write-only.
- **Red Square Keyrox** (`Keyrox TKL Classic`): interface 3 usage page `FF00` usage 2; feature reports for
  per-key colour and effects; write-only.
- **SayoDevice** (`SayoDevice E1`): vendor HID feature reports for colour/effect; write-only.
- **Sinowealth** (`Sinowealth 1007 Mouse/Mice`: Everest GT-100; `Sinowealth Keyboard; Sinowealth Keyboard
  16` 258a:010c): the mouse uses the generic SinoWealth 1007 configuration block; the 0x0016 keyboard uses two
  collections (command `05` and data) with 64-byte registers and a 132-LED per-key map. OpenRGB reads the
  keyboard's mode/colour configuration; PeriHub lists it read-only until the two-collection layout is added.
- **Thermaltake** (`Thermaltake Poseidon Z RGB`): 64-byte feature reports for per-key and effect colours;
  write-only.
- **Valkyrie** (`Valkyrie VK99`, `VK99 Pro`): interface 2/3 usage page `FF13` usage 1; 64-byte feature
  reports (`04 20` init, `04 02` terminate) and colour reports; writes only.
- **Winbond** (`Winbond Gaming Keyboard`): usage page `FF1B` usage `0x91`; 64-byte feature reports for
  per-key colour; write-only.
- **XPG** (`XPG Summoner Gaming Keyboard`): interface 2 usage `FF01` usage 1; 64-byte feature reports for
  per-key/effect colours; write-only.
- **Alienware AW410/AW510**, **CLEVO** (`CLEVO Keyboard` 048d:600b, ITE 8291/829x usage pages `FF03`/
  `FF89`): 64-byte reports for keyboard RGB; write-only.
- **Lenovo Legion K510/M300**, **MSI GL66/Mystic Light/MS-1565**, **Cooler Master MP750**, **Roccat
  Horde Aimo** are covered in their brand sections above.

## What PeriHub reads, changes and why some families stay read-only

PeriHub's peripheral framework reads only through commands listed by the driver. For the families above the
OpenRGB facts give no command that returns the current lighting; writing without read-back would break the
backup/read-back/timed-undo contract. Their pages therefore show the controller family and the reason, and
leave the device unchanged. Devices with a PeriHub driver (QMK Keychron, A4Tech Bloody, the listed Corsair,
ASUS, SteelSeries, Razer, EVGA, Cooler Master and other families) keep their existing pages and controls.
No pairing commands are part of any of these drivers.
