//! A4Tech Bloody mice and the B820R keyboard, from the clean-room facts in
//! `docs/protocols/openrgb-bloody.md` (OpenRGB's GPL drivers: no code copied).
//! None has been tried with PeriHub.
//!
//! Both families are direct-only: they take a numbered feature report with the
//! colours and answer no read command. PeriHub therefore shows the read-only reason
//! instead of write-only controls: it cannot read the current colours back or undo them.

use super::task::Driver;
use super::{BlindSetting, BlindValue, Command, Effect, Io, Kind, Model, Protocol, Reading, Settings};
use crate::color::Rgb;
use crate::error::{Error, Result};

const BLOODY: u16 = 0x09DA;
const REPORT: usize = 64;
const REPORT_ID: u8 = 0x07;
const HEADER: [u8; 2] = [0x03, 0x06];

/// The mouse and keyboard models OpenRGB recognizes for these two families.
pub static MODELS: &[Model] = &[
    Model {
        vendor_id: BLOODY,
        product_ids: &[0xFA10],
        brand: "Bloody",
        name: "B820R",
        kind: Kind::Keyboard,
        interface: Some(2),
        usage_page: Some(0xFF52),
        protocol: Protocol::OpenRgb(Params::Keyboard),
    },
    Model {
        vendor_id: BLOODY,
        product_ids: &[0x37EA],
        brand: "Bloody",
        name: "W60 Pro",
        kind: Kind::Mouse,
        interface: Some(2),
        usage_page: Some(0xFF33),
        protocol: Protocol::OpenRgb(Params::Mouse),
    },
    Model {
        vendor_id: BLOODY,
        product_ids: &[0x79EF],
        brand: "Bloody",
        name: "W70 Max",
        kind: Kind::Mouse,
        interface: Some(2),
        usage_page: Some(0xFF33),
        protocol: Protocol::OpenRgb(Params::Mouse),
    },
    Model {
        vendor_id: BLOODY,
        product_ids: &[0x3666],
        brand: "Bloody",
        name: "W90 Max",
        kind: Kind::Mouse,
        interface: Some(2),
        usage_page: Some(0xFF33),
        protocol: Protocol::OpenRgb(Params::Mouse),
    },
    Model {
        vendor_id: BLOODY,
        product_ids: &[0x39B6],
        brand: "Bloody",
        name: "W90 Pro",
        kind: Kind::Mouse,
        interface: Some(2),
        usage_page: Some(0xFF33),
        protocol: Protocol::OpenRgb(Params::Mouse),
    },
    Model {
        vendor_id: BLOODY,
        product_ids: &[0xFA60],
        brand: "Bloody",
        name: "MP 50RS",
        kind: Kind::Mouse,
        interface: Some(2),
        usage_page: Some(0xFFF2),
        protocol: Protocol::OpenRgb(Params::MouseMat),
    },
];

pub fn find(vendor_id: u16, product_id: u16) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.vendor_id == vendor_id && m.product_ids.contains(&product_id))
}

pub fn vendors() -> impl Iterator<Item = u16> {
    std::iter::once(BLOODY)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Params {
    Mouse,
    MouseMat,
    Keyboard,
}

const MOUSE_LEDS: usize = 15;
const MOUSEMAT_LEDS: usize = 10;
const KEYBOARD_KEYS: usize = 104;
/// Keys in one B820R colour report: 58.
const KEYS_PER_REPORT: usize = 58;

const fn command(prefix: &'static [u8], effect: Effect, name: &'static str) -> Command {
    Command { prefix, at: 0, effect, name }
}

/// Everything PeriHub may send to an OpenRGB device of these families.
const COMMANDS: &[Command] = &[
    command(&[REPORT_ID, HEADER[0], HEADER[1], 0x01], Effect::Change, "take control"),
    command(&[REPORT_ID, HEADER[0], HEADER[1], 0x00], Effect::Change, "set mouse lighting"),
    command(&[REPORT_ID, HEADER[0], HEADER[1], 0x02], Effect::Change, "set mouse colour"),
    command(&[REPORT_ID, HEADER[0], HEADER[1], 0x07], Effect::Change, "set red, keys 0-57"),
    command(&[REPORT_ID, HEADER[0], HEADER[1], 0x08], Effect::Change, "set red, keys 58-103"),
    command(&[REPORT_ID, HEADER[0], HEADER[1], 0x09], Effect::Change, "set green, keys 0-57"),
    command(&[REPORT_ID, HEADER[0], HEADER[1], 0x0A], Effect::Change, "set green, keys 58-103"),
    command(&[REPORT_ID, HEADER[0], HEADER[1], 0x0B], Effect::Change, "set blue, keys 0-57"),
    command(&[REPORT_ID, HEADER[0], HEADER[1], 0x0C], Effect::Change, "set blue, keys 58-103"),
];

pub struct OpenRgb {
    p: Params,
    mouse: [Rgb; MOUSE_LEDS],
    keyboard: [Rgb; KEYBOARD_KEYS],
    initialised: bool,
}

impl OpenRgb {
    pub fn new(p: Params) -> Self {
        Self { p, mouse: [Rgb::BLACK; MOUSE_LEDS], keyboard: [Rgb::BLACK; KEYBOARD_KEYS], initialised: false }
    }

    fn mouse_control(io: &mut Io, data: u8) -> Result<()> {
        let mut buffer = [0u8; REPORT];
        buffer[..8].copy_from_slice(&[REPORT_ID, HEADER[0], HEADER[1], 0x01, 0, 0, 0, 0]);
        io.send_numbered(&buffer)?;
        buffer[3] = 0;
        buffer[8] = data;
        io.send_numbered(&buffer)
    }

    fn keyboard_control(io: &mut Io, data: u8) -> Result<()> {
        let mut buffer = [0u8; REPORT];
        buffer[..8].copy_from_slice(&[REPORT_ID, HEADER[0], HEADER[1], 0x01, 0, 0, 0, 0]);
        io.send_numbered(&buffer)?;
        buffer[3] = 0;
        buffer[8] = data;
        io.send_numbered(&buffer)
    }

    fn mouse_report(&self, command: u8) -> [u8; REPORT] {
        let mut buffer = [0u8; REPORT];
        buffer[..8].copy_from_slice(&[REPORT_ID, HEADER[0], HEADER[1], command, 0, 0, 0, 0]);
        for (index, color) in self.mouse.iter().enumerate() {
            let at = 8 + index * 3;
            if at + 3 <= REPORT {
                buffer[at..at + 3].copy_from_slice(&color.to_bytes());
            }
        }
        buffer
    }

    fn keyboard_reports(&self) -> [[u8; REPORT]; 6] {
        let mut reports = [[0u8; REPORT]; 6];
        for (packet, report) in reports.iter_mut().enumerate() {
            report[..6].copy_from_slice(&[REPORT_ID, HEADER[0], HEADER[1], 0x07 + packet as u8, 0, 0]);
        }
        for (key, color) in self.keyboard.iter().enumerate() {
            let half = usize::from(key >= KEYS_PER_REPORT);
            let at = 6 + key % KEYS_PER_REPORT;
            reports[half][at] = color.r;
            reports[2 + half][at] = color.g;
            reports[4 + half][at] = color.b;
        }
        reports
    }

    fn initialise(&mut self, io: &mut Io) -> Result<()> {
        if self.initialised {
            return Ok(());
        }
        match self.p {
            Params::Mouse | Params::MouseMat => Self::mouse_control(io, 1)?,
            Params::Keyboard => Self::keyboard_control(io, 1)?,
        }
        self.initialised = true;
        Ok(())
    }
}

impl Driver for OpenRgb {
    fn commands(&self) -> Vec<Command> {
        COMMANDS.to_vec()
    }

    /// Neither family answers a read command: the page shows the reason instead of offering write-only controls.
    fn readable(&self) -> bool {
        false
    }

    fn blind_settings(&self) -> Vec<BlindSetting> {
        Vec::new()
    }

    fn send_blind(&mut self, io: &mut Io, id: &str, value: &BlindValue) -> Result<()> {
        let index: usize = id
            .strip_prefix("led-")
            .and_then(|number| number.parse().ok())
            .ok_or_else(|| Error::Invalid(format!("{id}: unknown lighting")))?;
        let BlindValue::Color(color) = value else {
            return Err(Error::Invalid(format!("{id}: not a colour")));
        };
        let colors = match self.p {
            Params::Mouse => MOUSE_LEDS,
            Params::MouseMat => MOUSEMAT_LEDS,
            Params::Keyboard => KEYBOARD_KEYS,
        };
        if index >= colors {
            return Err(Error::Invalid(format!("{id}: unknown lighting")));
        }
        self.initialise(io)?;
        match self.p {
            Params::Mouse | Params::MouseMat => {
                let previous = self.mouse[index];
                self.mouse[index] = *color;
                let report = self.mouse_report(0x02);
                if let Err(error) = io.send_numbered(&report) {
                    self.mouse[index] = previous;
                    return Err(error);
                }
            }
            Params::Keyboard => {
                let previous = self.keyboard[index];
                self.keyboard[index] = *color;
                for report in self.keyboard_reports() {
                    if let Err(error) = io.send_numbered(&report) {
                        self.keyboard[index] = previous;
                        return Err(error);
                    }
                }
            }
        }
        Ok(())
    }

    fn read(&mut self, _io: &mut Io) -> Result<Reading> {
        Ok(Reading {
            details: vec![(
                "Protocol".into(),
                "Bloody lighting reports are write-only: PeriHub cannot read the colours back yet".into(),
            )],
            problem: Some("read-only: its lighting cannot be read back, so PeriHub sends nothing".into()),
            ..Default::default()
        })
    }

    fn apply(&mut self, _io: &mut Io, _from: &Settings, _to: &Settings) -> Result<()> {
        Err(Error::Invalid("lighting is sent one LED at a time".into()))
    }

    fn save(&mut self, _io: &mut Io) -> Result<()> {
        Err(Error::Invalid("this device stores no lighting".into()))
    }

    fn can_save(&self) -> bool {
        false
    }

    /// Whether the lighting stays when the device is unplugged is not known: it is
    /// treated as one that does, behind the No warranty box, with backup and undo.
    fn changes_stay(&self) -> bool {
        true
    }

    fn source(&self) -> &'static str {
        "clean-room OpenRGB Bloody facts (docs/protocols/openrgb-bloody.md; no OpenRGB code copied)"
    }

    fn profiles(&self) -> u8 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::FakeHid;
    use super::*;

    fn accepts_every_numbered_feature() -> FakeHid {
        let hid = FakeHid::new(|_| Vec::<Vec<u8>>::new());
        let mut state = hid.0.lock().unwrap();
        state.numbered = Some((
            Box::new(|_: &[u8]| true) as Box<dyn FnMut(&[u8]) -> bool + Send>,
            Box::new(|_: u8| None) as Box<dyn FnMut(u8) -> Option<Vec<u8>> + Send>,
        ));
        drop(state);
        hid
    }

    #[test]
    fn a_bloody_mouse_takes_control_and_sends_each_led_in_its_slot() {
        let hid = accepts_every_numbered_feature();
        let state = hid.0.clone();
        let mut driver = OpenRgb::new(Params::Mouse);
        let mut io = Io::new(Box::new(hid.clone()), driver.commands(), true);
        driver.send_blind(&mut io, "led-0", &BlindValue::Color(Rgb::new(0x12, 0x34, 0x56))).unwrap();
        driver.send_blind(&mut io, "led-14", &BlindValue::Color(Rgb::new(0xAB, 0xCD, 0xEF))).unwrap();
        let sent = state.lock().unwrap().sent.clone();
        assert_eq!(sent.len(), 4, "two setup reports and two direct reports");
        assert_eq!(&sent[0][..8], &[0x07, 0x03, 0x06, 0x01, 0, 0, 0, 0][..]);
        assert_eq!(&sent[1][..9], &[0x07, 0x03, 0x06, 0x00, 0, 0, 0, 0, 0x01][..]);
        assert_eq!(&sent[2][8..11], &[0x12, 0x34, 0x56][..]);
        assert_eq!(&sent[3][8..11], &[0x12, 0x34, 0x56][..]);
        assert_eq!(&sent[3][8 + 14 * 3..8 + 14 * 3 + 3], &[0xAB, 0xCD, 0xEF][..]);
    }

    #[test]
    fn the_bloody_keyboard_sends_six_reports_and_never_its_typing_interface() {
        let hid = accepts_every_numbered_feature();
        let state = hid.0.clone();
        let mut driver = OpenRgb::new(Params::Keyboard);
        let mut io = Io::new(Box::new(hid.clone()), driver.commands(), true);
        driver.send_blind(&mut io, "led-0", &BlindValue::Color(Rgb::new(1, 2, 3))).unwrap();
        driver.send_blind(&mut io, "led-103", &BlindValue::Color(Rgb::new(4, 5, 6))).unwrap();
        let sent = state.lock().unwrap().sent.clone();
        assert_eq!(sent.len(), 14, "two control reports and six reports for each change");
        assert_eq!(&sent[2][..6], &[0x07, 0x03, 0x06, 0x07, 0, 0]);
        assert_eq!(sent[2][6], 1, "key 0 red");
        assert_eq!(sent[9][6 + 45], 4, "key 103 red (103 - 58)");
        assert_eq!(sent[4][6], 2, "key 0 green");
        assert_eq!(sent[6][6], 3, "key 0 blue");
    }

    #[test]
    fn no_commands_are_sent_in_read_only_mode() {
        let hid = accepts_every_numbered_feature();
        let state = hid.0.clone();
        let mut driver = OpenRgb::new(Params::Mouse);
        let mut io = Io::new(Box::new(hid.clone()), driver.commands(), true);
        let read_only = crate::writes::test::read_only_mode();
        let result = driver.send_blind(&mut io, "led-0", &BlindValue::Color(Rgb::WHITE));
        assert!(matches!(result, Err(Error::ReadOnly)), "{result:?}");
        drop(read_only);
        assert!(state.lock().unwrap().sent.is_empty());
    }

    #[test]
    fn a_failed_send_does_not_keep_the_rejected_colour() {
        let hid = FakeHid::new(|_| Vec::new());
        let state = hid.0.clone();
        let mut sends = 0;
        state.lock().unwrap().numbered = Some((
            Box::new(move |_: &[u8]| {
                sends += 1;
                sends != 4
            }),
            Box::new(|_| None),
        ));
        let mut driver = OpenRgb::new(Params::Mouse);
        let mut io = Io::new(Box::new(hid.clone()), driver.commands(), true);
        driver.send_blind(&mut io, "led-0", &BlindValue::Color(Rgb::new(0x11, 0, 0))).unwrap();
        assert!(driver.send_blind(&mut io, "led-1", &BlindValue::Color(Rgb::WHITE)).is_err());
        driver.send_blind(&mut io, "led-2", &BlindValue::Color(Rgb::new(0, 0, 0x22))).unwrap();
        let sent = state.lock().unwrap().sent.clone();
        let last = sent.last().expect("the later edit is sent");
        assert_eq!(&last[8..11], &[0x11, 0, 0], "the first LED keeps its colour");
        assert_eq!(&last[8 + 3..8 + 6], &[0, 0, 0], "the rejected edit is not sent again");
        assert_eq!(&last[8 + 6..8 + 9], &[0, 0, 0x22], "the later edit is sent");
    }

    #[test]
    fn every_model_is_a_mouse_or_keyboard_on_the_documented_interface() {
        for model in MODELS {
            assert!(matches!(model.kind, Kind::Mouse | Kind::Keyboard));
            assert_eq!(model.interface, Some(2));
            assert!(!model.product_ids.is_empty());
        }
        assert!(find(BLOODY, 0xFA10).is_some());
        assert!(find(BLOODY, 0xFA60).is_some());
        assert!(find(0x1234, 0x5678).is_none());
    }
}
