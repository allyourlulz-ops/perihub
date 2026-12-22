//! The Redragon K708 Pro (Flekact Pro, `320f:511b` on its cable, `320f:511c` through its 2.4 GHz dongle): an EVision
//! keyboard that takes dynamic colours per key.
//!
//! Sources, facts only (see `docs/protocols/evision.md`, "Dynamic colours: the Redragon K708 Pro"):
//! - The MIT SignalRGB plugin Hamza-ELAKLY/Redragon-K708-signalrgb-plugin (commit bc0ce62), checked by its author on a
//!   K708AK over the cable and the dongle: the colours go with command `12`, 3 bytes an LED at offset `LED * 3`, the
//!   LEDs 16 to a row, and which LED is under each of the 81 keys. Its protocol code, which it says derives from
//!   SignalRGB's EVision plugin, was not used.
//! - OpenRGB's newer EVision controller (GPL-2.0, no code copied): `12` sends dynamic colours, `13` ends them (the
//!   keyboard's own effect is back), the dynamic colours are kept alive by a 1-byte write to an LED with no key at
//!   least every 200 ms, the newer configuration layout (capabilities `03` starting `aa 55`, the profile in use at 0,
//!   a lighting header of 8 bytes at `1 + 64 * profile`), and its writes between begin `01` and end `02`.
//!
//! What PeriHub does with it, as an experimental feature:
//! - "Per key (PeriHub)": the colours per key, sent as dynamic colours and kept alive while PeriHub runs. Nothing of
//!   it is written to the keyboard's flash: unplugging it, or quitting PeriHub, brings the keyboard's own effect back.
//!   PeriHub keeps the colours and whether they are on in its settings folder, and sends them again when the keyboard
//!   is connected again. On the cable and through the dongle, as in the plugin.
//! - The built-in effects (mode, brightness, speed, direction, random colour and colour of the lighting header), on
//!   the cable only, and only when the reads of the newer layout answered as documented: those stay in the keyboard.
//!
//! Only the requests of [`K708::commands`] ever leave: no firmware or other configuration command is on the list.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::super::task::Driver;
use super::super::{Choice, Command, Effect, Io, KeyAction, KeyColorLimits, Led, LedLimits, Limits, Reading, Settings};
use super::{
    Answer, BEGIN, CAPABILITIES, CUSTOM, DIRECTION, END, FULL_BRIGHTNESS, HEADER, KEYBOARD_OWN, MAX_DIRECTION,
    MAX_SPEED, MODES, PROFILE_FIRST, PROFILE_SIZE, PROFILES, Params, RANDOM, READ_CONFIG, REPORT, REPORT_ID, SENT_MAX,
    SPEED, STEP, TIMEOUT, WRITE_CONFIG, command, decode, exchange, known, mode_name, read_config, request,
};
use crate::color::Rgb;
use crate::error::{Error, Result};

/// Sends dynamic colours: 3 bytes an LED, at offset `LED * 3`.
const DYNAMIC: u8 = 0x12;
/// Ends the dynamic colours: the keyboard shows its own effect again.
const END_DYNAMIC: u8 = 0x13;
/// LEDs in a row of the plugin's map, and rows.
pub const COLUMNS: usize = 16;
const ROWS: usize = 6;
pub const SLOTS: usize = COLUMNS * ROWS;
/// Bytes of colours a request carries: the plugin's default size, 8 LEDs, so that no LED is split over two requests.
const PACKET: usize = 24;
const PACKETS: usize = SLOTS * 3 / PACKET;
const _: () = assert!((SLOTS * 3).is_multiple_of(PACKET) && PACKET.is_multiple_of(3));
/// An LED with no key (right of F12, where the screen and the knob sit), written to keep the colours alive.
const BLANK: usize = 13;
/// How often the colours are kept alive (OpenRGB's newer controller).
const KEEP_ALIVE: Duration = Duration::from_millis(200);
/// A keyboard that does not answer the keep-alive is asked again after this long.
const RETRY: Duration = Duration::from_secs(2);

/// The lighting mode PeriHub shows while its dynamic colours are on (OpenRGB's newer controller numbers its software
/// mode 255 too). Never written to the keyboard: the header keeps the keyboard's own mode.
pub const DIRECT: u8 = 0xFF;
/// The lighting mode shown when the lighting header could not be read: whatever the keyboard shows by itself.
pub const OWN: u8 = 0xFE;
const DIRECT_NAME: &str = "Per key (PeriHub, while it runs)";
const OWN_NAME: &str = "The keyboard's own effect";
const KEPT_MODE_NAME: &str = "As the keyboard set it";

/// The HID usage of the key under each LED, from the plugin's map (row by row, 16 LEDs a row); 0: no key, [`FN`]: the
/// Fn key. Slots 76 and 86 have no LED (the plugin's single-LED test), nor 13 to 15 (right of F12).
const FN: u8 = 0x01;
#[rustfmt::skip]
const KEYS: [[u8; COLUMNS]; ROWS] = [
    // Esc, F1 … F12.
    [0x29, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0, 0, 0],
    // ` 1 … 0 - = Backspace Insert.
    [0x35, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2D, 0x2E, 0x2A, 0x49, 0],
    // Tab Q … P [ ] \ Delete.
    [0x2B, 0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13, 0x2F, 0x30, 0x31, 0x4C, 0],
    // Caps Lock A … ' , then Enter and Page Up at 61 and 62.
    [0x39, 0x04, 0x16, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F, 0x33, 0x34, 0, 0x28, 0x4B, 0],
    // Left Shift, Z … /, right Shift, Up; Page Down is at 94.
    [0xE1, 0, 0x1D, 0x1B, 0x06, 0x19, 0x05, 0x11, 0x10, 0x36, 0x37, 0x38, 0, 0xE5, 0x52, 0],
    // Left Ctrl, Win, Alt, Space, right Alt, Fn, right Ctrl, Left, Down, Right, Page Down.
    [0xE0, 0xE3, 0xE2, 0, 0, 0x2C, 0, 0xE6, 0, FN, 0xE4, 0x50, 0x51, 0x4F, 0x4E, 0],
];

/// The key under each LED, in the LED order: what the page names the LEDs by.
pub fn led_keys() -> Vec<Option<KeyAction>> {
    KEYS.iter()
        .flatten()
        .map(|&usage| match usage {
            0 => None,
            FN => Some(KeyAction::Fn),
            u if u >= 0xE0 => Some(KeyAction::Modifier { bit: 1 << (u - 0xE0) }),
            usage => Some(KeyAction::Key { usage }),
        })
        .collect()
}

/// The write of each packet of dynamic colours: command, 24 bytes, its offset.
static FRAME_WRITES: [[u8; 4]; PACKETS] = {
    let mut all = [[0u8; 4]; PACKETS];
    let mut i = 0;
    while i < PACKETS {
        let at = (i * PACKET) as u16;
        all[i] = [DYNAMIC, PACKET as u8, at as u8, (at >> 8) as u8];
        i += 1;
    }
    all
};

/// The keep-alive: one byte of the LED with no key.
const KEEP_ALIVE_WRITE: [u8; 4] = [DYNAMIC, 1, (BLANK * 3) as u8, 0];

/// The write of the lighting header of each profile: command, 8 bytes, its offset.
static HEADER_WRITES: [[u8; 4]; PROFILES as usize] = {
    let mut all = [[0u8; 4]; PROFILES as usize];
    let mut i = 0;
    while i < PROFILES as usize {
        let at = PROFILE_FIRST + i as u16 * PROFILE_SIZE;
        all[i] = [WRITE_CONFIG, HEADER as u8, at as u8, (at >> 8) as u8];
        i += 1;
    }
    all
};

/// The colours as bytes, 3 an LED, with the LEDs no key sits on left black, as the plugin sends them.
pub fn frame_bytes(colors: &[Rgb]) -> Vec<u8> {
    let keys = led_keys();
    let mut bytes = vec![0u8; SLOTS * 3];
    for (i, (color, key)) in colors.iter().zip(&keys).enumerate() {
        if key.is_some() {
            bytes[i * 3..i * 3 + 3].copy_from_slice(&color.to_bytes());
        }
    }
    bytes
}

/// The requests that send `colors` as dynamic colours: 12 packets of 24 bytes, at offsets 0, 24 … 264.
pub fn frame(colors: &[Rgb]) -> Vec<[u8; REPORT]> {
    frame_bytes(colors).chunks(PACKET).enumerate().map(|(i, d)| request(DYNAMIC, (i * PACKET) as u16, 0, d)).collect()
}

pub fn keep_alive_request() -> [u8; REPORT] {
    request(DYNAMIC, (BLANK * 3) as u16, 0, &[0])
}

pub fn end_request() -> [u8; REPORT] {
    request(END_DYNAMIC, 0, 0, &[])
}

/// What PeriHub keeps of a keyboard's dynamic colours, by its key ("vvvv:pppp"), to send them again when it is
/// connected again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    on: bool,
    /// 3 bytes an LED.
    colors: Vec<u8>,
}

const FILE: &str = "evision-dynamic-colours.json";
/// The cable and the dongle may write the file at once.
static LOCK: Mutex<()> = Mutex::new(());

fn kept_path() -> std::path::PathBuf {
    crate::config::config_dir().join(FILE)
}

fn load_all() -> std::collections::BTreeMap<String, Kept> {
    std::fs::read(kept_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn load(device: &str) -> Option<Kept> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load_all().remove(device)
}

fn store(device: &str, kept: &Kept) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load_all();
    all.insert(device.to_string(), kept.clone());
    let written = serde_json::to_vec_pretty(&all).map_err(|e| e.to_string()).and_then(|json| {
        std::fs::create_dir_all(crate::config::config_dir()).map_err(|e| e.to_string())?;
        std::fs::write(kept_path(), json).map_err(|e| e.to_string())
    });
    if let Err(e) = written {
        log::warn!("{device}: the per-key colours could not be kept for the next connection: {e}");
    }
}

/// The lighting header of the profile in use, read as the newer layout documents it.
#[derive(Debug, Clone, Copy)]
struct Header {
    at: u16,
    profile: u8,
    bytes: [u8; HEADER],
}

pub struct K708 {
    p: Params,
    /// "vvvv:pppp".
    device: String,
    header: Option<Header>,
    last: Option<Settings>,
    colors: Vec<Rgb>,
    /// The dynamic colours are wanted on.
    on: bool,
    /// The whole frame is to be sent at the next keep-alive (the keyboard was connected again).
    due: bool,
    /// When the colours were last sent or kept alive.
    alive_at: Option<Instant>,
    /// The keep-alive got no answer: logged once until it answers again.
    failing: bool,
    sent: Vec<String>,
}

impl K708 {
    pub fn new(p: Params) -> Self {
        Self {
            p,
            device: String::new(),
            header: None,
            last: None,
            colors: vec![Rgb::WHITE; SLOTS],
            on: false,
            due: false,
            alive_at: None,
            failing: false,
            sent: Vec::new(),
        }
    }

    fn keep(&self) {
        if !self.device.is_empty() {
            let colors = self.colors.iter().flat_map(|c| c.to_bytes()).collect();
            store(&self.device, &Kept { on: self.on, colors });
        }
    }

    /// The reads of the newer layout: the capabilities, the profile in use, its lighting header. `Ok(Err(why))`: they
    /// did not answer as documented, and the header is not changed.
    fn read_header(io: &mut Io) -> Result<std::result::Result<Header, String>> {
        let soft = |e: Error| -> Result<String> {
            match e {
                Error::Timeout => Ok("no answer to the reads of the newer layout".into()),
                Error::Protocol(why) => Ok(why),
                other => Err(other),
            }
        };
        let caps = match exchange(io, &request(CAPABILITIES, 0, 7, &[])) {
            Ok(a) => a,
            Err(e) => return soft(e).map(Err),
        };
        if caps.status != 0 || caps.data.len() < 7 || caps.data[..2] != [0xAA, 0x55] {
            return Ok(Err(format!(
                "the capabilities answered status {:02x}: {}",
                caps.status,
                super::super::hex(&caps.data)
            )));
        }
        let profile = match read_config(io, 0, 1) {
            Ok(p) => p[0],
            Err(e) => return soft(e).map(Err),
        };
        if profile >= PROFILES {
            return Ok(Err(format!("profile {profile} in use")));
        }
        let at = PROFILE_FIRST + u16::from(profile) * PROFILE_SIZE;
        let bytes: [u8; HEADER] = match read_config(io, at, HEADER) {
            Ok(b) => b.try_into().map_err(|_| Error::Protocol("a header of another size".into()))?,
            Err(e) => return soft(e).map(Err),
        };
        Ok(Ok(Header { at, profile, bytes }))
    }

    /// The built-in effects may be changed: on the cable, with a header read as documented.
    fn header_editable(&self) -> bool {
        self.p.edit && self.header.is_some()
    }

    fn read_all(&mut self, io: &mut Io) -> Result<Reading> {
        self.last = None;
        self.header = None;
        let mut reading = Reading::default();
        let mut details: Vec<(String, String)> = Vec::new();
        let mut settings;
        let mut direction = None;
        let mut random = None;
        match Self::read_header(io)? {
            Ok(h) => {
                let (s, problems) = decode(&h.bytes);
                details.push(("Lighting mode".into(), mode_name(h.bytes[0])));
                if problems.is_empty() {
                    settings = s;
                    self.header = Some(h);
                    reading.active_profile = Some(h.profile + 1);
                    if self.p.edit {
                        direction = known(h.bytes[3], MAX_DIRECTION).then_some(h.bytes[3]);
                        random = known(h.bytes[4], 1).then_some(h.bytes[4]);
                    }
                    if let Some(d) = direction {
                        settings.options.insert(DIRECTION.into(), u16::from(d));
                    }
                    if let Some(r) = random {
                        settings.options.insert(RANDOM.into(), u16::from(r));
                    }
                    if !self.p.edit {
                        details.push((
                            "Built-in effects".into(),
                            "shown, not changed: through the 2.4 GHz dongle only the colours per key are sent".into(),
                        ));
                    }
                } else {
                    settings = Settings::default();
                    details.push((
                        "Built-in effects".into(),
                        format!("not offered: the lighting header reads {}", problems.join(", ")),
                    ));
                }
            }
            Err(why) => {
                settings = Settings::default();
                details.push(("Built-in effects".into(), format!("not offered: {why}")));
            }
        }
        if self.header.is_none() {
            settings.options.clear();
            settings.leds = vec![Led { mode: OWN, brightness: None, color: Rgb::BLACK }];
        }
        let live = self.on && io.changes_allowed() && !crate::writes::read_only();
        if live {
            settings.leds[0].mode = DIRECT;
        }
        settings.key_colors = self.colors.clone();
        details.push((
            "Colours per key".into(),
            if live {
                "on: sent by PeriHub while it runs, not stored in the keyboard".into()
            } else {
                "off (\"Per key\" mode sends them while PeriHub runs)".into()
            },
        ));

        let mut modes: Vec<(u8, &'static str)> = Vec::new();
        match (&self.header, self.p.edit) {
            (Some(h), true) => {
                modes.extend(MODES.iter().copied().filter(|(m, _)| !matches!(*m, 15 | 17 | CUSTOM)));
                if !modes.iter().any(|(m, _)| *m == h.bytes[0]) {
                    modes.push((
                        h.bytes[0],
                        MODES.iter().find(|(m, _)| *m == h.bytes[0]).map_or(KEPT_MODE_NAME, |m| m.1),
                    ));
                }
            }
            (Some(h), false) => {
                modes.push((h.bytes[0], MODES.iter().find(|(m, _)| *m == h.bytes[0]).map_or(KEPT_MODE_NAME, |m| m.1)))
            }
            (None, _) => modes.push((OWN, OWN_NAME)),
        }
        modes.push((DIRECT, DIRECT_NAME));
        let mut options = Vec::new();
        if self.header_editable() {
            options.push(Choice {
                id: SPEED,
                label: "Speed",
                values: [(5, "5 (slowest)"), (4, "4"), (3, "3 (normal)"), (2, "2"), (1, "1"), (0, "0 (fastest)")]
                    .map(|(v, l)| (v, l.to_string()))
                    .to_vec(),
            });
            if let Some(d) = direction {
                let mut values: Vec<(u16, String)> =
                    [(0, "0"), (1, "1"), (2, "2"), (3, "3")].map(|(v, l)| (v, l.to_string())).to_vec();
                if d == KEYBOARD_OWN {
                    values.push((KEYBOARD_OWN.into(), "255 (as the keyboard set it)".into()));
                }
                options.push(Choice { id: DIRECTION, label: "Direction", values });
            }
            if let Some(r) = random {
                let mut values = vec![(0, "Off".into()), (1, "On".into())];
                if r == KEYBOARD_OWN {
                    values.push((KEYBOARD_OWN.into(), "On (255, as the keyboard set it)".into()));
                }
                options.push(Choice { id: RANDOM, label: "Random colour", values });
            }
        }
        reading.limits = Limits {
            options,
            leds: vec![LedLimits {
                name: "Lighting".into(),
                modes,
                brightness_step: self.header_editable().then_some(STEP),
                color: self.header_editable(),
            }],
            key_colors: Some(KeyColorLimits {
                columns: COLUMNS as u8,
                keys: led_keys(),
                note: "LEDs as the Redragon-K708-signalrgb-plugin maps them (16 a row; the screen and the knob have none). The colours show in the \"Per key\" mode, which PeriHub keeps on while it runs and sends again when the keyboard is connected again; nothing of it is stored in the keyboard.".into(),
                map: None,
                show_mode: Some(DIRECT),
            }),
            ..Default::default()
        };
        reading.details = details;
        reading.settings = settings.clone();
        self.last = Some(settings);
        Ok(reading)
    }

    /// The lighting header that turns `from` into `to`, when it differs from the one read.
    fn header_write(&self, from: &Settings, to: &Settings, new: &Led) -> Result<Option<[u8; REPORT]>> {
        let Some(h) = self.header else {
            return if matches!(new.mode, OWN | DIRECT) {
                Ok(None)
            } else {
                Err(Error::Invalid(format!("lighting mode {}: the built-in effects are not offered", new.mode)))
            };
        };
        let mut bytes = h.bytes;
        if new.mode != DIRECT {
            if new.mode != h.bytes[0] && !MODES.iter().any(|(m, _)| *m == new.mode) {
                return Err(Error::Invalid(format!("lighting mode {}", new.mode)));
            }
            bytes[0] = new.mode;
        }
        if self.p.edit {
            let brightness = new
                .brightness
                .filter(|b| *b <= 100 && b.is_multiple_of(STEP))
                .ok_or_else(|| Error::Invalid("brightness".into()))?;
            // A keyboard read at a step above 100 % (5) keeps it when the brightness shown is not changed.
            if !(brightness == FULL_BRIGHTNESS * STEP && h.bytes[1] > FULL_BRIGHTNESS) {
                bytes[1] = brightness / STEP;
            }
            let option = |id: &str, max: u8| -> Result<Option<u8>> {
                match (from.options.get(id), to.options.get(id)) {
                    (None, None) => Ok(None),
                    (Some(_), Some(&v)) if u8::try_from(v).is_ok_and(|v| known(v, max)) => Ok(Some(v as u8)),
                    _ => Err(Error::Invalid(id.to_string())),
                }
            };
            match option(SPEED, MAX_SPEED)? {
                Some(s) if s <= MAX_SPEED => bytes[2] = s,
                _ => return Err(Error::Invalid("speed".into())),
            }
            if let Some(d) = option(DIRECTION, MAX_DIRECTION)? {
                bytes[3] = d;
            }
            if let Some(r) = option(RANDOM, 1)? {
                bytes[4] = r;
            }
            bytes[5..8].copy_from_slice(&new.color.to_bytes());
        }
        if bytes == h.bytes {
            return Ok(None);
        }
        if !self.p.edit {
            return Err(Error::Invalid("through the 2.4 GHz dongle only the colours per key are changed".into()));
        }
        Ok(Some(request(WRITE_CONFIG, h.at, 0, &bytes)))
    }

    fn note_sent(&mut self, req: &[u8; REPORT], answer: &Result<Answer>) {
        let what = match req[3] {
            DYNAMIC => "dynamic colours",
            END_DYNAMIC => "end of the dynamic colours",
            WRITE_CONFIG => "lighting header",
            BEGIN => "begin",
            END => "end",
            _ => "other",
        };
        let offset = u16::from_le_bytes([req[5], req[6]]);
        let result = match answer {
            Ok(a) => format!("status {:02x}", a.status),
            Err(e) => e.to_string(),
        };
        let size = req[4] as usize;
        let data = if size > 0 { format!(" {}", super::super::hex(&req[8..8 + size.min(9)])) } else { String::new() };
        let more = if size > 9 { " …" } else { "" };
        self.sent.push(format!("{what} at {offset:#06x}, {size} bytes{data}{more} → {result}"));
        if self.sent.len() > SENT_MAX {
            self.sent.remove(0);
        }
    }

    fn send(&mut self, io: &mut Io, req: &[u8; REPORT]) -> Result<()> {
        let answer = exchange(io, req);
        self.note_sent(req, &answer);
        match answer?.status {
            0 => Ok(()),
            s => Err(Error::Protocol(format!(
                "the keyboard refused a change at {:#06x} (status {s:02x})",
                u16::from_le_bytes([req[5], req[6]])
            ))),
        }
    }

    fn send_frame(&mut self, io: &mut Io) -> Result<()> {
        for req in frame(&self.colors) {
            self.send(io, &req)?;
        }
        self.alive_at = Some(Instant::now());
        self.due = false;
        Ok(())
    }

    /// The keep-alive, which is not kept in the write log (5 a second).
    fn send_quiet(io: &mut Io, req: &[u8; REPORT]) -> Result<u8> {
        io.drain();
        let mut reply = [0u8; REPORT];
        io.numbered_output_exchange_quiet(req, &mut reply, TIMEOUT, |r| {
            r[0] == REPORT_ID && r[3] == req[3] && r[5..7] == req[5..7]
        })?;
        Ok(reply[7])
    }
}

impl Driver for K708 {
    fn commands(&self) -> Vec<Command> {
        let mut commands = vec![
            command(&[READ_CONFIG], Effect::Read, "read the configuration"),
            command(&[CAPABILITIES], Effect::Read, "read the capabilities"),
            // The colours per key, 24 bytes at each of their 12 offsets, and the keep-alive: in the keyboard's RAM.
            command(&KEEP_ALIVE_WRITE, Effect::Change, "keep the colours per key"),
            command(&[END_DYNAMIC, 0, 0, 0], Effect::Change, "end the colours per key"),
        ];
        commands.extend(FRAME_WRITES.iter().map(|p| command(p, Effect::Change, "send the colours per key")));
        if self.p.edit {
            // Only the 8 bytes of the lighting header of a profile, at its own offset: nothing else is written.
            commands.push(command(&[BEGIN, 0, 0, 0], Effect::Change, "begin a configuration change"));
            commands.push(command(&[END, 0, 0, 0], Effect::Change, "end a configuration change"));
            commands.extend(HEADER_WRITES.iter().map(|p| command(p, Effect::Save, "write the lighting")));
        }
        commands
    }

    fn source(&self) -> &'static str {
        "Redragon-K708-signalrgb-plugin (MIT), OpenRGB (GPL-2.0, facts only)"
    }

    fn identify(&mut self, vendor_id: u16, product_id: u16) {
        self.device = format!("{vendor_id:04x}:{product_id:04x}");
        if let Some(kept) = load(&self.device) {
            if kept.colors.len() == SLOTS * 3 {
                self.colors = kept.colors.as_chunks::<3>().0.iter().map(|c| Rgb::from_bytes(c)).collect();
            }
            self.on = kept.on;
            self.due = kept.on;
        }
    }

    fn profiles(&self) -> u8 {
        if self.header.is_some() { PROFILES } else { 1 }
    }

    fn can_save(&self) -> bool {
        false
    }

    fn changes_stay(&self) -> bool {
        true
    }

    fn sent(&self) -> Vec<String> {
        self.sent.clone()
    }

    fn read(&mut self, io: &mut Io) -> Result<Reading> {
        let _ = io.report_descriptor();
        match self.read_all(io) {
            Ok(reading) => Ok(reading),
            Err(Error::Timeout) => Ok(Reading {
                details: vec![(
                    "Status".into(),
                    "no answer yet: if the keyboard is plugged in, please send a test report".into(),
                )],
                ..Default::default()
            }),
            Err(Error::Protocol(why)) => Ok(Reading {
                problem: Some(format!("the keyboard did not answer as documented: {why}")),
                ..Default::default()
            }),
            Err(e) => Err(e),
        }
    }

    fn apply(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        let last = self.last.as_ref().ok_or_else(|| Error::Invalid("the keyboard was not read".into()))?;
        if last != from {
            return Err(Error::Invalid("the keyboard's settings changed since they were read".into()));
        }
        let ([_], [new]) = (from.leds.as_slice(), to.leds.as_slice()) else {
            return Err(Error::Invalid("lighting".into()));
        };
        if to.key_colors.len() != SLOTS {
            return Err(Error::Invalid(format!("this keyboard has {SLOTS} colours per key")));
        }
        let header = self.header_write(from, to, new)?;
        let want_on = new.mode == DIRECT;
        let colors_changed = to.key_colors != self.colors;
        self.colors = to.key_colors.clone();

        // The keyboard's own effect first, so that a new header shows at once.
        if self.on && !want_on {
            let end = end_request();
            self.send(io, &end)?;
            self.on = false;
            self.alive_at = None;
        }
        if let Some(write) = header {
            self.send(io, &request(BEGIN, 0, 0, &[]))?;
            let written = self.send(io, &write);
            // The end is sent also after a refused write.
            let ended = self.send(io, &request(END, 0, 0, &[]));
            written.and(ended)?;
        }
        if want_on && (!self.on || colors_changed || self.due) {
            self.send_frame(io)?;
            self.on = true;
        }
        self.keep();
        Ok(())
    }

    fn save(&mut self, _io: &mut Io) -> Result<()> {
        Err(Error::Invalid("every change is stored as it is made".into()))
    }

    fn keep_alive(&mut self, io: &mut Io) -> Result<Option<Duration>> {
        if !self.on || !io.changes_allowed() || crate::writes::read_only() {
            return Ok(None);
        }
        if self.due {
            // Connected again: the colours PeriHub kept are sent once, in full.
            match self.send_frame(io) {
                Ok(()) => log::info!("{}: the colours per key were sent again", self.device),
                Err(e @ (Error::Timeout | Error::Protocol(_) | Error::Invalid(_) | Error::ReadOnly)) => {
                    log::warn!("{}: the colours per key could not be sent again: {e}", self.device);
                    self.due = false;
                    self.alive_at = Some(Instant::now());
                    return Ok(Some(RETRY));
                }
                Err(e) => return Err(e),
            }
            return Ok(Some(KEEP_ALIVE));
        }
        if let Some(at) = self.alive_at {
            let left = KEEP_ALIVE.saturating_sub(at.elapsed());
            if !left.is_zero() {
                return Ok(Some(left));
            }
        }
        self.alive_at = Some(Instant::now());
        match Self::send_quiet(io, &keep_alive_request()) {
            Ok(0) => {
                if self.failing {
                    log::info!("{}: the keep-alive of the colours per key is answered again", self.device);
                }
                self.failing = false;
                Ok(Some(KEEP_ALIVE))
            }
            Ok(status) => {
                if !self.failing {
                    log::warn!("{}: the keep-alive of the colours per key answered status {status:02x}", self.device);
                }
                self.failing = true;
                Ok(Some(RETRY))
            }
            Err(e @ (Error::Timeout | Error::Protocol(_) | Error::Invalid(_) | Error::ReadOnly)) => {
                if !self.failing {
                    log::warn!("{}: the keep-alive of the colours per key failed: {e}", self.device);
                }
                self.failing = true;
                Ok(Some(RETRY))
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::super::super::fake::FakeHid;
    use super::super::super::find;
    use super::super::super::task::start_for_test;
    use super::*;
    use crate::worker::DeviceTask;

    /// A simulated K708 Pro: its configuration memory, its dynamic colours, every report it got.
    struct Keyboard {
        memory: Vec<u8>,
        capabilities: Vec<u8>,
        dynamic: Vec<u8>,
        dynamic_on: bool,
        writing: bool,
        sent: Vec<Vec<u8>>,
    }

    type Shared = Arc<Mutex<Keyboard>>;

    /// The second profile in use, its header: Breathing, brightness 3, speed 2, direction 1, random off, blue.
    fn keyboard() -> Shared {
        let mut memory = vec![0u8; 0x200];
        memory[0] = 1;
        memory[0x41..0x49].copy_from_slice(&[5, 3, 2, 1, 0, 0, 0, 0xff]);
        Arc::new(Mutex::new(Keyboard {
            memory,
            capabilities: vec![0xaa, 0x55, 0, 0, 0, 126, 8],
            dynamic: vec![0; 0x200],
            dynamic_on: false,
            writing: false,
            sent: Vec::new(),
        }))
    }

    fn answer(k: &mut Keyboard, r: &[u8]) -> Vec<Vec<u8>> {
        assert_eq!(r.len(), REPORT);
        assert_eq!(r[0], REPORT_ID);
        let sum: u16 = r[3..].iter().map(|&b| u16::from(b)).sum();
        assert_eq!(u16::from_le_bytes([r[1], r[2]]), sum, "checksum of {r:02x?}");
        k.sent.push(r.to_vec());
        let (offset, size) = (u16::from_le_bytes([r[5], r[6]]) as usize, r[4] as usize);
        let mut a = r.to_vec();
        match r[3] {
            BEGIN => k.writing = true,
            END => k.writing = false,
            CAPABILITIES => a[8..15].copy_from_slice(&k.capabilities),
            READ_CONFIG => a[8..8 + size].copy_from_slice(&k.memory[offset..offset + size]),
            WRITE_CONFIG => {
                assert!(k.writing, "a write outside begin and end");
                k.memory[offset..offset + size].copy_from_slice(&r[8..8 + size]);
            }
            DYNAMIC => {
                k.dynamic[offset..offset + size].copy_from_slice(&r[8..8 + size]);
                k.dynamic_on = true;
            }
            END_DYNAMIC => k.dynamic_on = false,
            other => panic!("unexpected command {other:02x}"),
        }
        vec![a]
    }

    fn fake(state: Shared) -> FakeHid {
        let hid = FakeHid::new(move |r| answer(&mut state.lock().unwrap(), r));
        hid.0.lock().unwrap().numbered_output = true;
        hid
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("perihub-test-k708-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn forget_kept() {
        let _ = std::fs::remove_file(kept_path());
    }

    fn commands_sent(state: &Shared, from: usize) -> Vec<(u8, u16, u8)> {
        state.lock().unwrap().sent[from..]
            .iter()
            .filter(|r| ![READ_CONFIG, CAPABILITIES].contains(&r[3]))
            .map(|r| (r[3], u16::from_le_bytes([r[5], r[6]]), r[4]))
            .collect()
    }

    #[test]
    fn requests_have_the_documented_bytes() {
        let colors: Vec<Rgb> = (0..SLOTS).map(|i| Rgb::new(i as u8, 0x10, 0x20)).collect();
        let packets = frame(&colors);
        assert_eq!(packets.len(), 12);
        for (i, p) in packets.iter().enumerate() {
            let at = (i * 24) as u16;
            assert_eq!(p[0], 0x04);
            assert_eq!(p[3..8], [0x12, 24, at as u8, (at >> 8) as u8, 0x00]);
            let sum: u16 = p[3..].iter().map(|&b| u16::from(b)).sum();
            assert_eq!(u16::from_le_bytes([p[1], p[2]]), sum);
            assert!(p[32..].iter().all(|&b| b == 0), "nothing after the 24 bytes");
        }
        // Esc (LED 0) and F1 (LED 1) first; LED 13 has no key and stays black; LED 16 (`) starts the second packet
        // of the second row.
        assert_eq!(packets[0][8..14], [0, 0x10, 0x20, 1, 0x10, 0x20]);
        assert_eq!(packets[1][8 + 39 - 24..8 + 42 - 24], [0, 0, 0]);
        assert_eq!(packets[2][8..11], [16, 0x10, 0x20]);
        // Page Down at LED 94, in the last packet (offset 264): bytes 282..285.
        assert_eq!(packets[11][8 + 282 - 264..8 + 285 - 264], [94, 0x10, 0x20]);
        // The offset of a packet past 255 goes in two bytes: 264 = 0x0108.
        assert_eq!(packets[11][5..7], [0x08, 0x01]);
        let alive = keep_alive_request();
        assert_eq!(alive[3..9], [0x12, 1, 39, 0, 0, 0]);
        assert_eq!(u16::from_le_bytes([alive[1], alive[2]]), 0x12 + 1 + 39);
        let end = end_request();
        assert_eq!(end[..5], [0x04, 0x13, 0x00, 0x13, 0x00]);
        assert!(end[5..].iter().all(|&b| b == 0));
    }

    #[test]
    fn the_map_names_the_81_keys_once() {
        let keys = led_keys();
        assert_eq!(keys.len(), SLOTS);
        let named: Vec<String> = keys.iter().flatten().map(|k| format!("{k:?}")).collect();
        let mut sorted = named.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(named.len(), 81);
        assert_eq!(sorted.len(), 81, "no key at two LEDs");
        assert_eq!(keys[0], Some(KeyAction::Key { usage: 0x29 }));
        assert_eq!(keys[61], Some(KeyAction::Key { usage: 0x28 }));
        assert_eq!(keys[64], Some(KeyAction::Modifier { bit: 0x02 }));
        assert_eq!(keys[85], Some(KeyAction::Key { usage: 0x2C }));
        assert_eq!(keys[89], Some(KeyAction::Fn));
        assert_eq!(keys[94], Some(KeyAction::Key { usage: 0x4E }));
        for empty in [13, 14, 15, 31, 47, 60, 63, 65, 76, 79, 83, 84, 86, 88, 95] {
            assert_eq!(keys[empty], None, "LED {empty}");
        }
    }

    #[test]
    fn only_the_listed_requests_leave() {
        let state = keyboard();
        let cable = K708::new(super::super::K708_CABLE).commands();
        let mut io = Io::new(Box::new(fake(state.clone())), cable.clone(), true);
        let refused = |io: &mut Io, r: [u8; REPORT]| assert!(exchange(io, &r).is_err(), "{:02x?}", &r[..8]);
        // Firmware, the V1 colours, the V2 custom colours, anything unknown.
        for c in [0x04, 0x07, 0x0A, 0x0B, 0x10, 0x11, 0xF0, 0xFF] {
            refused(&mut io, request(c, 0, 8, &[]));
        }
        // Dynamic colours of another size or at an offset that splits a packet, the keep-alive elsewhere.
        refused(&mut io, request(DYNAMIC, 0, 0, &[0; 56]));
        refused(&mut io, request(DYNAMIC, 3, 0, &[0; 24]));
        refused(&mut io, request(DYNAMIC, 288, 0, &[0; 24]));
        refused(&mut io, request(DYNAMIC, 0, 0, &[0]));
        // Configuration other than a header of 8 bytes at a profile's offset: the profile in use, the layout-1
        // header, the key table, the logo.
        for (at, data) in
            [(0u16, vec![1u8]), (0, vec![0; 8]), (0xC0, vec![2, 2, 4]), (0x1B, vec![0; 8]), (0x42, vec![0; 8])]
        {
            refused(&mut io, request(WRITE_CONFIG, at, 0, &data));
        }
        assert!(state.lock().unwrap().sent.is_empty());
        let listed = |commands: &[Command], r: &[u8; REPORT]| commands.iter().any(|c| r[c.at..].starts_with(c.prefix));
        assert!(frame(&[Rgb::WHITE; SLOTS]).iter().all(|r| listed(&cable, r)));
        assert!(listed(&cable, &keep_alive_request()) && listed(&cable, &end_request()));
        for at in [0x01, 0x41, 0x81] {
            assert!(listed(&cable, &request(WRITE_CONFIG, at, 0, &[0; 8])));
        }
        // Through the dongle: the dynamic colours only.
        let dongle = K708::new(super::super::K708_DONGLE).commands();
        assert!(frame(&[Rgb::WHITE; SLOTS]).iter().all(|r| listed(&dongle, r)));
        assert!(!listed(&dongle, &request(WRITE_CONFIG, 0x41, 0, &[0; 8])));
        assert!(!listed(&dongle, &request(BEGIN, 0, 0, &[])));
        assert!(dongle.iter().all(|c| c.effect != Effect::Save));
    }

    #[test]
    fn the_cable_reads_the_header_and_changes_the_built_in_effect_between_begin_and_end() {
        forget_kept();
        let state = keyboard();
        let model = find(0x320F, 0x511B).unwrap();
        let mut task = start_for_test(Box::new(fake(state.clone())), model, 0x511B, true, temp("header")).unwrap();
        let info = task.info.clone();
        assert_eq!(info.problem, None);
        assert!(info.editable);
        assert_eq!(info.active_profile, Some(2));
        assert_eq!(info.settings.leds, [Led { mode: 5, brightness: Some(75), color: Rgb::new(0, 0, 255) }]);
        assert_eq!(info.settings.options.get(SPEED), Some(&2));
        assert_eq!(info.settings.key_colors.len(), SLOTS);
        let modes = &info.limits.leds[0].modes;
        assert!(modes.contains(&(6, "Static")) && modes.contains(&(DIRECT, DIRECT_NAME)));
        assert!(!modes.iter().any(|(m, _)| *m == CUSTOM));
        let from = state.lock().unwrap().sent.len();
        let mut wanted = info.settings.clone();
        wanted.leds[0] = Led { mode: 6, brightness: Some(100), color: Rgb::new(255, 0, 0) };
        wanted.options.insert(SPEED.into(), 4);
        task.change(&wanted, false, Some(2)).unwrap();
        assert_eq!(commands_sent(&state, from), [(BEGIN, 0, 0), (WRITE_CONFIG, 0x41, 8), (END, 0, 0)]);
        assert_eq!(state.lock().unwrap().memory[0x41..0x49], [6, 4, 4, 1, 0, 255, 0, 0]);
        // Undone unless kept: the header as it was read.
        task.undo_last_change().unwrap();
        assert_eq!(state.lock().unwrap().memory[0x41..0x49], [5, 3, 2, 1, 0, 0, 0, 0xff]);
    }

    #[test]
    fn per_key_colours_are_sent_kept_alive_ended_and_sent_again_on_the_next_connection() {
        forget_kept();
        let state = keyboard();
        let model = find(0x320F, 0x511B).unwrap();
        let mut task = start_for_test(Box::new(fake(state.clone())), model, 0x511B, true, temp("direct")).unwrap();
        let mut wanted = task.info.settings.clone();
        wanted.key_colors = vec![Rgb::new(0, 255, 0); SLOTS];
        // Colours changed outside the per-key mode are only kept: nothing is sent.
        let from = state.lock().unwrap().sent.len();
        task.change(&wanted, false, Some(2)).unwrap();
        task.keep_changes();
        assert_eq!(commands_sent(&state, from), []);
        // The per-key mode sends the 12 packets, and nothing goes to the header.
        wanted.leds[0].mode = DIRECT;
        let from = state.lock().unwrap().sent.len();
        let info = task.change(&wanted, false, Some(2)).unwrap();
        task.keep_changes();
        assert_eq!(info.settings.leds[0].mode, DIRECT);
        let sent = commands_sent(&state, from);
        assert_eq!(sent, (0..12).map(|i| (DYNAMIC, i * 24, 24)).collect::<Vec<_>>());
        {
            let k = state.lock().unwrap();
            assert!(k.dynamic_on);
            assert_eq!(k.dynamic[0..3], [0, 255, 0]);
            assert_eq!(k.dynamic[39..42], [0, 0, 0], "no key at LED 13");
            assert_eq!(k.memory[0x41], 5, "the header keeps the keyboard's mode");
        }
        // Kept alive with one byte at LED 13.
        let from = state.lock().unwrap().sent.len();
        std::thread::sleep(KEEP_ALIVE);
        task.tick().unwrap();
        assert_eq!(commands_sent(&state, from), [(DYNAMIC, 39, 1)]);
        // A connection again: the colours are sent again in full, once.
        drop(task);
        let again = keyboard();
        let mut task = start_for_test(Box::new(fake(again.clone())), model, 0x511B, true, temp("direct2")).unwrap();
        assert_eq!(task.info.settings.leds[0].mode, DIRECT);
        assert_eq!(task.info.settings.key_colors, vec![Rgb::new(0, 255, 0); SLOTS]);
        task.tick().unwrap();
        assert_eq!(commands_sent(&again, 0).iter().filter(|c| c.2 == 24).count(), 12);
        assert_eq!(again.lock().unwrap().dynamic[0..3], [0, 255, 0]);
        // Back to a built-in effect: the dynamic colours end, the header is not written.
        let mut wanted = task.info.settings.clone();
        wanted.leds[0].mode = 5;
        let from = again.lock().unwrap().sent.len();
        task.change(&wanted, false, Some(2)).unwrap();
        assert_eq!(commands_sent(&again, from), [(END_DYNAMIC, 0, 0)]);
        assert!(!again.lock().unwrap().dynamic_on);
        // Undone: the per-key mode is back.
        task.undo_last_change().unwrap();
        assert!(again.lock().unwrap().dynamic_on);
        forget_kept();
    }

    #[test]
    fn without_the_newer_layout_only_the_per_key_colours_are_offered() {
        forget_kept();
        let state = keyboard();
        state.lock().unwrap().capabilities = vec![0, 0, 0, 0, 0, 0, 0];
        let model = find(0x320F, 0x511B).unwrap();
        let mut task = start_for_test(Box::new(fake(state.clone())), model, 0x511B, true, temp("own")).unwrap();
        let info = task.info.clone();
        assert_eq!(info.problem, None);
        assert_eq!(info.settings.leds[0].mode, OWN);
        assert_eq!(info.limits.leds[0].modes, [(OWN, OWN_NAME), (DIRECT, DIRECT_NAME)]);
        assert_eq!(info.limits.leds[0].brightness_step, None);
        assert!(info.limits.options.is_empty());
        let mut wanted = info.settings.clone();
        wanted.leds[0].mode = 6;
        assert!(task.change(&wanted, false, None).is_err());
        wanted.leds[0].mode = DIRECT;
        task.change(&wanted, false, None).unwrap();
        assert!(state.lock().unwrap().dynamic_on);
        assert!(!state.lock().unwrap().sent.iter().any(|r| r[3] == WRITE_CONFIG));
        forget_kept();
    }

    #[test]
    fn the_dongle_sends_the_per_key_colours_and_never_the_header() {
        forget_kept();
        let state = keyboard();
        let model = find(0x320F, 0x511C).unwrap();
        let mut task = start_for_test(Box::new(fake(state.clone())), model, 0x511C, true, temp("dongle")).unwrap();
        let info = task.info.clone();
        assert!(info.editable);
        assert_eq!(info.limits.leds[0].modes, [(5, "Breathing"), (DIRECT, DIRECT_NAME)]);
        assert_eq!(info.limits.leds[0].brightness_step, None);
        let mut wanted = info.settings.clone();
        wanted.leds[0].color = Rgb::WHITE;
        assert!(task.change(&wanted, false, Some(2)).is_err());
        let mut wanted = info.settings.clone();
        wanted.leds[0].mode = DIRECT;
        task.change(&wanted, false, Some(2)).unwrap();
        assert!(state.lock().unwrap().dynamic_on);
        assert!(!state.lock().unwrap().sent.iter().any(|r| [BEGIN, WRITE_CONFIG].contains(&r[3])));
        forget_kept();
    }

    #[test]
    fn nothing_is_sent_in_read_only_mode() {
        forget_kept();
        let state = keyboard();
        let model = find(0x320F, 0x511B).unwrap();
        let mut task = start_for_test(Box::new(fake(state.clone())), model, 0x511B, true, temp("ro")).unwrap();
        let mut wanted = task.info.settings.clone();
        wanted.leds[0].mode = DIRECT;
        task.change(&wanted, false, Some(2)).unwrap();
        task.keep_changes();
        let _on = crate::writes::test::read_only_mode();
        let from = state.lock().unwrap().sent.len();
        std::thread::sleep(KEEP_ALIVE);
        task.tick().unwrap();
        assert_eq!(commands_sent(&state, from), []);
        drop(_on);
        forget_kept();
    }
}
