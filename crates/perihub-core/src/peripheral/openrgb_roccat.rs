//! Roccat Kone XP, Burst and Kone Pro lighting, from the clean-room facts in
//! `docs/protocols/openrgb-families.md` (OpenRGB's GPL drivers: facts only, no code copied).
//! None has been tried with PeriHub.
//!
//! Each mouse can report the lighting it holds: the Kone XP its 174-byte mode block (report 06),
//! the Burst and Kone Pro their flash block (report 06). Every change is written back in that
//! block with its checksum and read again by the standard backup, read-back and timed undo.
//! Direct lighting on the Kone XP is part of the same block and is switched on with report 0e.
//! A mouse whose block holds an unknown mode, or direct mode on the Burst and Kone Pro, is shown
//! read-only with the reason rather than changed.

use std::time::Duration;

use super::task::Driver;
use super::{Choice, Command, Effect, Io, Led, LedLimits, Limits, Reading, Settings};
use crate::color::Rgb;
use crate::error::{Error, Result};

const SOURCE: &str = "clean-room OpenRGB Roccat facts (docs/protocols/openrgb-families.md; no OpenRGB code copied)";
const SPEED: &str = "speed";
const READY_TRIES: usize = 100;
const READY_WAIT: Duration = Duration::from_millis(200);

fn percent(raw: u8) -> u8 {
    ((u32::from(raw) * 100 + 127) / 255) as u8
}

fn raw(percent: u8) -> u8 {
    ((u32::from(percent) * 255 + 50) / 100) as u8
}

fn speed_choices() -> Vec<(u16, String)> {
    (0..=11)
        .map(|value| {
            let label = match value {
                0 => "None".to_string(),
                1 => "Fastest".to_string(),
                11 => "Slowest".to_string(),
                n => format!("Speed {n}"),
            };
            (value, label)
        })
        .collect()
}

/// The mode and brightness every LED shares on these mice; a change to one is taken as the change
/// to all, so the page reads back what the mouse stores.
fn shared_lighting(wanted: &Settings, last: Option<&Settings>) -> (u8, Option<u8>) {
    let mut mode = wanted.leds.first().map_or(0, |led| led.mode);
    let mut brightness = wanted.leds.first().and_then(|led| led.brightness);
    if let Some(last) = last {
        if let Some(changed) = wanted
            .leds
            .iter()
            .enumerate()
            .find_map(|(i, led)| last.leds.get(i).filter(|old| old.mode != led.mode).map(|_| led.mode))
        {
            mode = changed;
        }
        if let Some(changed) =
            wanted.leds.iter().enumerate().find_map(|(i, led)| {
                last.leds.get(i).filter(|old| old.brightness != led.brightness).and(led.brightness)
            })
        {
            brightness = Some(changed);
        }
    }
    (mode, brightness)
}

const KONE_XP_COMMANDS: [Command; 4] = [
    Command { prefix: &[0x04], at: 0, effect: Effect::Read, name: "choose profile to read" },
    Command { prefix: &[0x06, 0xAE], at: 0, effect: Effect::Change, name: "set lighting mode and colours" },
    Command { prefix: &[0x0E, 0x06], at: 0, effect: Effect::Change, name: "switch direct lighting" },
    Command { prefix: &[0x0D, 0x7A], at: 0, effect: Effect::Change, name: "set direct per-LED colours" },
];

const FLASH_COMMANDS: [Command; 2] = [
    Command { prefix: &[0x0E, 0x06], at: 0, effect: Effect::Change, name: "switch direct control" },
    Command { prefix: &[0x06], at: 0, effect: Effect::Change, name: "store lighting mode and colours" },
];

mod kone_xp {
    pub const BLOCK: usize = 0xAE;
    pub const LEDS: usize = 20;
    pub const DIRECT_PACKET: usize = 0x7A;
    pub const DIRECT: u8 = 0x0B;
    pub const OFF: u8 = 0x00;
    pub const STATIC: u8 = 0x01;
    pub const BLINKING: u8 = 0x02;
    pub const BREATHING: u8 = 0x03;
    pub const HEARTBEAT: u8 = 0x04;
    pub const PHOTON_FX: u8 = 0x05;
    pub const DEFAULT: u8 = 0x09;
    pub const WAVE: u8 = 0x0A;
    pub const MODES: [(u8, &str); 9] = [
        (OFF, "Off"),
        (STATIC, "Static"),
        (BREATHING, "Breathing"),
        (BLINKING, "Blinking"),
        (HEARTBEAT, "Heartbeat"),
        (WAVE, "Rainbow"),
        (PHOTON_FX, "Photon FX"),
        (DEFAULT, "Default"),
        (DIRECT, "Direct"),
    ];
}

mod flash {
    pub const DIRECT: u8 = 0x00;
    pub const STATIC: u8 = 0x01;
    pub const BLINKING: u8 = 0x02;
    pub const BREATHING: u8 = 0x03;
    pub const HEARTBEAT: u8 = 0x04;
    pub const WAVE: u8 = 0x0A;
    pub const MODES: [(u8, &str); 5] = [
        (STATIC, "Static"),
        (BLINKING, "Blinking"),
        (BREATHING, "Breathing"),
        (HEARTBEAT, "Heartbeat"),
        (WAVE, "Rainbow"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Params {
    KoneXp,
    Burst { leds: u8 },
    KonePro { leds: u8 },
}

pub struct RoccatLighting {
    p: Params,
    /// The block as last read: the Kone XP's mode block or the flash block of the others.
    block: Option<Vec<u8>>,
    /// The settings as last read, for [`Driver::normalize`].
    last: Option<Settings>,
    read_once: bool,
}

impl RoccatLighting {
    pub fn new(p: Params) -> Self {
        Self { p, block: None, last: None, read_once: false }
    }

    fn flash_len(&self) -> usize {
        match self.p {
            Params::Burst { .. } => 63,
            Params::KonePro { .. } => 69,
            Params::KoneXp => 0,
        }
    }

    fn flash_leds(&self) -> usize {
        match self.p {
            Params::Burst { leds } | Params::KonePro { leds } => usize::from(leds),
            Params::KoneXp => 0,
        }
    }

    fn read_report(io: &mut Io, id: u8, len: usize) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; len];
        let n = io.read_numbered(id, &mut buf)?;
        if n < len || buf[0] != id {
            return Err(Error::Protocol(format!("report {id:02x}: {n} bytes instead of {len}")));
        }
        buf.truncate(len);
        Ok(buf)
    }

    fn wait_ready(io: &mut Io) -> Result<()> {
        for attempt in 0..READY_TRIES {
            if attempt != 0 {
                std::thread::sleep(READY_WAIT);
            }
            let mut status = [0u8; 4];
            let n = io.read_numbered(0x04, &mut status)?;
            if n >= 4 && status[0] == 0x04 && status[1] == 0x01 {
                return Ok(());
            }
        }
        Err(Error::Timeout)
    }

    fn led_name(&self, index: usize) -> String {
        match self.p {
            Params::KoneXp => match index {
                0..=8 => format!("Left LED {}", index + 1),
                9..=17 => format!("Right LED {}", index - 8),
                18 => "Scrollwheel".into(),
                _ => "DPI button".into(),
            },
            Params::Burst { leds } => match (index, leds) {
                (0, _) => "Scroll Wheel".into(),
                _ => "Logo".into(),
            },
            Params::KonePro { .. } => match index {
                0 => "Left Button".into(),
                _ => "Right Button".into(),
            },
        }
    }

    fn read_kone_xp(&mut self, io: &mut Io) -> Result<Reading> {
        let profile_answer = Self::read_report(io, 0x05, 4)?;
        let profile = profile_answer[2];
        if profile >= 5 {
            return Err(Error::Protocol(format!("profile {} in use", profile + 1)));
        }
        io.send_numbered(&[0x04, profile, 0x80, 0xFF])?;
        Self::wait_ready(io)?;
        let block = Self::read_report(io, 0x06, kone_xp::BLOCK)?;
        let mode = block[30];
        if !kone_xp::MODES.iter().any(|(m, _)| *m == mode) {
            return Err(Error::Protocol(format!("lighting mode {mode:02x}")));
        }
        let speed = block[31];
        let brightness = Some(percent(block[32]));
        let mut leds = Vec::with_capacity(kone_xp::LEDS);
        let mut limits = Vec::with_capacity(kone_xp::LEDS);
        for index in 0..kone_xp::LEDS {
            let at = 38 + index * 6;
            leds.push(Led { mode, brightness, color: Rgb::from_bytes(&block[at..at + 3]) });
            limits.push(LedLimits {
                name: self.led_name(index),
                modes: kone_xp::MODES.to_vec(),
                brightness_step: Some(1),
                color: true,
            });
        }
        let mut settings = Settings { leds, ..Default::default() };
        let mut options = Vec::new();
        let mut details = vec![("Active profile".into(), (profile + 1).to_string())];
        if speed <= 11 {
            settings.options.insert(SPEED.into(), u16::from(speed));
            options.push(Choice { id: SPEED, label: "Effect speed", values: speed_choices() });
        } else {
            details.push(("Effect speed".into(), format!("raw value {speed} (not changed)")));
        }
        self.block = Some(block);
        self.last = Some(settings.clone());
        Ok(Reading {
            settings,
            active_profile: Some(profile + 1),
            limits: Limits { options, leds: limits, ..Default::default() },
            details,
            ..Default::default()
        })
    }

    fn read_flash(&mut self, io: &mut Io) -> Result<Reading> {
        let len = self.flash_len();
        let block = Self::read_report(io, 0x06, len)?;
        let mode = block[30];
        let speed = block[31];
        let brightness = Some(percent(block[32]));
        let leds = self.flash_leds();
        let mut settings_leds = Vec::with_capacity(leds);
        let mut led_limits = Vec::with_capacity(leds);
        let mut modes = flash::MODES.to_vec();
        if mode == flash::DIRECT {
            modes.push((flash::DIRECT, "Direct"));
        }
        let known = mode == flash::DIRECT || flash::MODES.iter().any(|(m, _)| *m == mode);
        let direct = mode == flash::DIRECT;
        for index in 0..leds {
            let color = match self.p {
                Params::Burst { .. } => {
                    let at = 38 + index * 10;
                    Rgb::from_bytes(&block[at..at + 3])
                }
                Params::KonePro { .. } => {
                    let at = 0x26 + index * 5;
                    Rgb::from_bytes(&block[at..at + 3])
                }
                Params::KoneXp => Rgb::BLACK,
            };
            settings_leds.push(Led { mode, brightness, color });
            led_limits.push(LedLimits {
                name: self.led_name(index),
                modes: modes.clone(),
                brightness_step: (!direct).then_some(1),
                color: !direct,
            });
        }
        let mut details = vec![(
            "Effect speed".into(),
            if speed == 0xFF { "not used by this mode".into() } else { format!("raw value {speed} (not changed)") },
        )];
        let mut problem = None;
        if !known {
            problem = Some(format!("the mouse reports lighting mode {mode:02x}, which OpenRGB does not document"));
        } else if direct {
            problem = Some(
                "the mouse is in its direct lighting mode, which keeps no colours in the block PeriHub reads; it is shown read-only"
                    .into(),
            );
        }
        if let Some(reason) = &problem {
            details.push(("Read-only reason".into(), reason.clone()));
        }
        self.block = Some(block);
        self.last = Some(Settings { leds: settings_leds.clone(), ..Default::default() });
        Ok(Reading {
            settings: Settings { leds: settings_leds, ..Default::default() },
            limits: Limits { leds: led_limits, ..Default::default() },
            details,
            problem,
            ..Default::default()
        })
    }

    fn normalize_kone_xp(&self, wanted: &Settings) -> Settings {
        let mut out = wanted.clone();
        let (mode, mut brightness) = shared_lighting(&out, self.last.as_ref());
        if mode == kone_xp::DIRECT {
            brightness = Some(100);
        }
        for led in &mut out.leds {
            led.mode = mode;
            led.brightness = brightness;
        }
        out
    }

    fn normalize_flash(&self, wanted: &Settings) -> Settings {
        let mut out = wanted.clone();
        let (mode, brightness) = shared_lighting(&out, self.last.as_ref());
        for led in &mut out.leds {
            led.mode = mode;
            led.brightness = brightness;
        }
        // The flash block of a Rainbow mode keeps the colours it held before: show and keep them.
        if mode == flash::WAVE
            && let Some(last) = &self.last
        {
            for (led, old) in out.leds.iter_mut().zip(&last.leds) {
                led.color = old.color;
            }
        }
        out
    }

    fn apply_kone_xp(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        if from.leds.len() != kone_xp::LEDS || to.leds.len() != kone_xp::LEDS {
            return Err(Error::Invalid("lighting".into()));
        }
        let mode = to.leds[0].mode;
        if !kone_xp::MODES.iter().any(|(m, _)| *m == mode) {
            return Err(Error::Invalid(format!("lighting mode {mode}")));
        }
        if to.leds.iter().any(|led| led.mode != mode) {
            return Err(Error::Invalid("the lighting mode is shared by all LEDs".into()));
        }
        let brightness =
            to.leds[0].brightness.filter(|b| *b <= 100).ok_or_else(|| Error::Invalid("brightness".into()))?;
        if to.leds.iter().any(|led| led.brightness != Some(brightness)) {
            return Err(Error::Invalid("the brightness is shared by all LEDs".into()));
        }
        let mut new = self.block.clone().ok_or_else(|| Error::Invalid("the lighting was not read yet".into()))?;
        if new.len() != kone_xp::BLOCK {
            return Err(Error::Invalid("lighting".into()));
        }
        new[0] = 0x06;
        new[1] = 0xAE;
        new[30] = mode;
        if let Some(&speed) = to.options.get(SPEED) {
            if speed > 11 {
                return Err(Error::Invalid("effect speed".into()));
            }
            new[31] = speed as u8;
        }
        new[32] = raw(brightness);
        for (index, led) in to.leds.iter().enumerate() {
            let at = 36 + index * 6;
            new[at] = 0x14;
            new[at + 1] = 0xFF;
            new[at + 2..at + 5].copy_from_slice(&led.color.to_bytes());
            new[at + 5] = 0x64;
        }
        let total = new[..kone_xp::BLOCK - 2].iter().fold(0u16, |sum, &byte| sum.wrapping_add(u16::from(byte)));
        let [lo, hi] = total.to_le_bytes();
        new[kone_xp::BLOCK - 2] = lo;
        new[kone_xp::BLOCK - 1] = hi;
        io.send_numbered(&new)?;
        Self::wait_ready(io)?;
        let direct = mode == kone_xp::DIRECT;
        io.send_numbered(&[0x0E, 0x06, 0x01, u8::from(direct), 0x00, 0xFF])?;
        Self::wait_ready(io)?;
        if direct {
            let mut packet = vec![0u8; kone_xp::DIRECT_PACKET];
            packet[0] = 0x0D;
            packet[1] = 0x7A;
            for (index, led) in to.leds.iter().enumerate() {
                let at = 2 + index * 6;
                if at + 6 <= packet.len() {
                    packet[at..at + 3].copy_from_slice(&led.color.to_bytes());
                    packet[at + 3..at + 6].fill(0xFF);
                }
            }
            io.send_numbered(&packet)?;
        }
        self.block = Some(new);
        Ok(())
    }

    fn apply_flash(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        let leds = self.flash_leds();
        if from.leds.len() != leds || to.leds.len() != leds {
            return Err(Error::Invalid("lighting".into()));
        }
        let mode = to.leds[0].mode;
        if !flash::MODES.iter().any(|(m, _)| *m == mode) {
            return Err(Error::Invalid(format!("lighting mode {mode}")));
        }
        if to.leds.iter().any(|led| led.mode != mode) {
            return Err(Error::Invalid("the lighting mode is shared by all LEDs".into()));
        }
        let brightness =
            to.leds[0].brightness.filter(|b| *b <= 100).ok_or_else(|| Error::Invalid("brightness".into()))?;
        if to.leds.iter().any(|led| led.brightness != Some(brightness)) {
            return Err(Error::Invalid("the brightness is shared by all LEDs".into()));
        }
        let len = self.flash_len();
        let mut new = self.block.clone().ok_or_else(|| Error::Invalid("the lighting was not read yet".into()))?;
        if new.len() != len {
            return Err(Error::Invalid("lighting".into()));
        }
        let has_speed = matches!(mode, flash::BLINKING | flash::BREATHING | flash::HEARTBEAT | flash::WAVE);
        let has_color = mode != flash::WAVE;
        match self.p {
            Params::Burst { .. } => {
                new[0] = 0x06;
                new[1] = 0x3F;
                new[3] = 0x06;
                new[4] = 0x06;
                new[5] = 0x1F;
                new[30] = mode;
                new[31] = match (has_speed, (1..=11).contains(&new[31])) {
                    (false, _) => 0xFF,
                    (true, true) => new[31],
                    (true, false) => 0x06,
                };
                new[32] = raw(brightness);
                new[34] = 0xFF;
                if has_color {
                    new[36] = 0x14;
                    new[37] = 0xFF;
                    for (index, led) in to.leds.iter().enumerate() {
                        let at = 38 + index * 10;
                        new[at..at + 3].copy_from_slice(&led.color.to_bytes());
                    }
                }
                let total = new[..61].iter().fold(0u16, |sum, &byte| sum.wrapping_add(u16::from(byte)));
                let [lo, hi] = total.to_le_bytes();
                new[61] = lo;
                new[62] = hi;
            }
            Params::KonePro { .. } => {
                new[0] = 0x06;
                new[1] = 0x45;
                new[3] = 0x06;
                new[4] = 0x06;
                new[5] = 0x1F;
                new[0x1E] = mode;
                new[0x1F] = match (has_speed, (1..=11).contains(&new[0x1F])) {
                    (false, _) => 0xFF,
                    (true, true) => new[0x1F],
                    (true, false) => 0x06,
                };
                new[0x20] = raw(brightness);
                if has_color {
                    for (index, led) in to.leds.iter().enumerate() {
                        let at = 0x24 + index * 5;
                        new[at] = 0x14;
                        new[at + 1] = 0xFF;
                        new[at + 2..at + 5].copy_from_slice(&led.color.to_bytes());
                    }
                }
                new[0x2E] = 0x14;
                new[0x2F] = 0xFF;
                let total = new[..67].iter().fold(0u16, |sum, &byte| sum.wrapping_add(u16::from(byte)));
                let [lo, hi] = total.to_le_bytes();
                new[67] = lo;
                new[68] = hi;
            }
            Params::KoneXp => return Err(Error::Invalid("lighting".into())),
        }
        io.send_numbered(&new)?;
        std::thread::sleep(Duration::from_millis(10));
        io.send_numbered(&[0x0E, 0x06, 0x01, 0x00, 0x00, 0xFF])?;
        self.block = Some(new);
        Ok(())
    }
}

impl Driver for RoccatLighting {
    fn commands(&self) -> Vec<Command> {
        match self.p {
            Params::KoneXp => KONE_XP_COMMANDS.to_vec(),
            Params::Burst { .. } | Params::KonePro { .. } => FLASH_COMMANDS.to_vec(),
        }
    }

    fn source(&self) -> &'static str {
        SOURCE
    }

    fn profiles(&self) -> u8 {
        0
    }

    fn can_save(&self) -> bool {
        false
    }

    fn changes_stay(&self) -> bool {
        true
    }

    fn normalize(&self, wanted: &Settings) -> Settings {
        match self.p {
            Params::KoneXp => self.normalize_kone_xp(wanted),
            Params::Burst { .. } | Params::KonePro { .. } => self.normalize_flash(wanted),
        }
    }

    fn read(&mut self, io: &mut Io) -> Result<Reading> {
        let result = match self.p {
            Params::KoneXp => self.read_kone_xp(io),
            Params::Burst { .. } | Params::KonePro { .. } => self.read_flash(io),
        };
        match result {
            Ok(reading) => {
                self.read_once = true;
                Ok(reading)
            }
            Err(e @ (Error::Hid(_) | Error::Timeout | Error::Protocol(_))) if !self.read_once => Ok(Reading {
                problem: Some(format!("the mouse did not answer as documented: {e}")),
                ..Default::default()
            }),
            Err(e) => Err(e),
        }
    }

    fn apply(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        match self.p {
            Params::KoneXp => self.apply_kone_xp(io, from, to),
            Params::Burst { .. } | Params::KonePro { .. } => self.apply_flash(io, from, to),
        }
    }

    fn save(&mut self, _io: &mut Io) -> Result<()> {
        Err(Error::Invalid("every change is stored as it is made".into()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::super::fake::FakeHid;
    use super::super::find;
    use super::super::task::start_for_test;
    use super::*;

    const RED: Rgb = Rgb::new(0xFF, 0, 0);
    const GREEN: Rgb = Rgb::new(0, 0xFF, 0);
    const BLUE: Rgb = Rgb::new(0, 0, 0xFF);

    fn temp(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("perihub-test-roccat-lighting-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    /// A simulated Roccat mouse: its active profile and block, the profile chosen for reading, whether it is ready, and
    /// whether it stores what it is written.
    struct Mouse {
        profile: u8,
        chosen: Option<u8>,
        ready: bool,
        block: Vec<u8>,
        direct_packet: Vec<u8>,
        stores: bool,
        sent: Vec<Vec<u8>>,
    }

    type Shared = Arc<Mutex<Mouse>>;

    fn kone_xp_block(mode: u8) -> Vec<u8> {
        let mut block = vec![0u8; kone_xp::BLOCK];
        block[0] = 0x06;
        block[1] = 0xAE;
        block[2] = 0;
        block[30] = mode;
        block[31] = 6;
        block[32] = 0xFF;
        for index in 0..kone_xp::LEDS {
            let at = 36 + index * 6;
            block[at] = 0x14;
            block[at + 1] = 0xFF;
            let color = if index == 0 {
                RED
            } else if index == 18 {
                GREEN
            } else {
                BLUE
            };
            block[at + 2..at + 5].copy_from_slice(&color.to_bytes());
            block[at + 5] = 0x64;
        }
        block
    }

    fn flash_block(p: Params, mode: u8) -> Vec<u8> {
        let len = match p {
            Params::Burst { .. } => 63,
            Params::KonePro { .. } => 69,
            Params::KoneXp => unreachable!(),
        };
        let mut block = vec![0u8; len];
        block[0] = 0x06;
        block[30] = mode;
        block[31] = if matches!(mode, flash::STATIC) { 0xFF } else { 6 };
        block[32] = 0xFF;
        match p {
            Params::Burst { leds } => {
                block[36] = 0x14;
                block[37] = 0xFF;
                for index in 0..usize::from(leds) {
                    let at = 38 + index * 10;
                    let color = if index == 0 { RED } else { GREEN };
                    block[at..at + 3].copy_from_slice(&color.to_bytes());
                }
            }
            Params::KonePro { leds } => {
                for index in 0..usize::from(leds) {
                    let at = 0x24 + index * 5;
                    block[at] = 0x14;
                    block[at + 1] = 0xFF;
                    let color = if index == 0 { RED } else { GREEN };
                    block[at + 2..at + 5].copy_from_slice(&color.to_bytes());
                }
                block[0x2E] = 0x14;
                block[0x2F] = 0xFF;
            }
            Params::KoneXp => unreachable!(),
        }
        block
    }

    fn fake(state: Shared, kone_xp: bool) -> FakeHid {
        let hid = FakeHid::new(|_| Vec::new());
        let (set, get) = (state.clone(), state);
        hid.0.lock().unwrap().numbered = Some((
            Box::new(move |data: &[u8]| {
                let mut m = set.lock().unwrap();
                if data[0] == 0x04 {
                    if kone_xp && data.len() == 4 && data[2] == 0x80 {
                        m.chosen = Some(data[1]);
                        m.sent.push(data.to_vec());
                        return true;
                    }
                    return false;
                }
                if kone_xp && data[0] == 0x0E {
                    assert_eq!(data.len(), 6);
                    m.sent.push(data.to_vec());
                    return true;
                }
                if kone_xp && data[0] == 0x0D && data.len() == kone_xp::DIRECT_PACKET {
                    m.direct_packet = data.to_vec();
                    m.sent.push(data.to_vec());
                    return true;
                }
                if data[0] == 0x06 {
                    if kone_xp {
                        assert_eq!(data.len(), kone_xp::BLOCK);
                        assert_eq!((data[1], m.ready), (0xAE, true));
                    } else if data.len() != m.block.len() {
                        return false;
                    }
                    m.sent.push(data.to_vec());
                    if m.stores {
                        m.block = data.to_vec();
                    }
                    return true;
                }
                if data[0] == 0x0E && data.len() == 6 {
                    m.sent.push(data.to_vec());
                    return true;
                }
                false
            }),
            Box::new(move |id: u8| {
                let m = get.lock().unwrap();
                match id {
                    0x04 if kone_xp => Some(vec![0x04, u8::from(m.ready), 0, 0]),
                    0x05 if kone_xp => Some(vec![0x05, 0, m.profile, 0]),
                    0x06 if kone_xp => m.chosen.map(|_| m.block.clone()),
                    0x06 => Some(m.block.clone()),
                    _ => None,
                }
            }),
        ));
        hid
    }

    fn writes(state: &Shared) -> Vec<Vec<u8>> {
        state.lock().unwrap().sent.iter().filter(|r| r[0] == 0x06 || r[0] == 0x0E || r[0] == 0x0D).cloned().collect()
    }

    #[test]
    fn the_kone_xp_reads_its_profile_mode_brightness_and_twenty_leds() {
        let state = Arc::new(Mutex::new(Mouse {
            profile: 1,
            chosen: None,
            ready: true,
            block: kone_xp_block(kone_xp::STATIC),
            direct_packet: Vec::new(),
            stores: true,
            sent: Vec::new(),
        }));
        let model = find(0x1E7D, 0x2C8B).expect("the Kone XP model");
        assert_eq!((model.interface, model.usage_page), (Some(3), Some(0xFF01)));
        let task = start_for_test(Box::new(fake(state.clone(), true)), model, 0x2C8B, true, temp("kx-read")).unwrap();
        assert!(task.info.problem.is_none() && task.info.editable && task.info.changes_stay);
        assert_eq!(task.info.settings.leds.len(), kone_xp::LEDS);
        assert_eq!(task.info.settings.leds[0], Led { mode: kone_xp::STATIC, brightness: Some(100), color: RED });
        assert_eq!(task.info.settings.leds[18].color, GREEN);
        assert_eq!(task.info.settings.options.get(SPEED), Some(&6u16));
        assert_eq!(task.info.limits.leds.len(), kone_xp::LEDS);
        assert_eq!(task.info.limits.leds[0].name, "Left LED 1");
        assert_eq!(task.info.limits.leds[18].name, "Scrollwheel");
        assert!(writes(&state).is_empty(), "a read changes nothing");
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn a_kone_xp_change_is_written_checksummed_read_back_and_undone_unless_kept() {
        let state = Arc::new(Mutex::new(Mouse {
            profile: 0,
            chosen: None,
            ready: true,
            block: kone_xp_block(kone_xp::STATIC),
            direct_packet: Vec::new(),
            stores: true,
            sent: Vec::new(),
        }));
        let model = find(0x1E7D, 0x2C8B).unwrap();
        let mut task =
            start_for_test(Box::new(fake(state.clone(), true)), model, 0x2C8B, true, temp("kx-change")).unwrap();
        let mut wanted = task.info.settings.clone();
        wanted.leds[0].color = GREEN;
        wanted.leds[0].mode = kone_xp::BREATHING;
        wanted.leds[0].brightness = Some(40);
        wanted.options.insert(SPEED.into(), 3);
        task.change(&wanted, false, None).unwrap();
        {
            let m = state.lock().unwrap();
            let block = &m.block;
            assert_eq!(block[30], kone_xp::BREATHING);
            assert_eq!(block[31], 3);
            assert_eq!(block[32], raw(40));
            assert_eq!(block[38..41], GREEN.to_bytes());
            let total: u16 = block[..kone_xp::BLOCK - 2].iter().map(|&b| u16::from(b)).sum();
            assert_eq!(block[kone_xp::BLOCK - 2..], total.to_le_bytes());
            assert!(m.sent.iter().any(|r| r.len() >= 2 && r[0] == 0x0E && r[1] == 0x06));
        }
        assert_eq!(task.info.settings.leds[0].mode, kone_xp::BREATHING);
        task.expire_undo();
        crate::worker::DeviceTask::tick(&mut task).unwrap();
        let m = state.lock().unwrap();
        assert_eq!(m.block[30], kone_xp::STATIC);
        assert_eq!(m.block[32], 0xFF);
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn a_kone_xp_direct_mode_is_sent_in_its_own_packet() {
        let state = Arc::new(Mutex::new(Mouse {
            profile: 0,
            chosen: None,
            ready: true,
            block: kone_xp_block(kone_xp::STATIC),
            direct_packet: Vec::new(),
            stores: true,
            sent: Vec::new(),
        }));
        let model = find(0x1E7D, 0x2C8B).unwrap();
        let mut task =
            start_for_test(Box::new(fake(state.clone(), true)), model, 0x2C8B, true, temp("kx-direct")).unwrap();
        let mut wanted = task.info.settings.clone();
        wanted.leds[0].mode = kone_xp::DIRECT;
        wanted.leds[0].color = BLUE;
        task.change(&wanted, false, None).unwrap();
        let m = state.lock().unwrap();
        assert_eq!(m.block[30], kone_xp::DIRECT);
        assert_eq!(m.block[32], 0xFF, "direct brightness is full");
        assert_eq!(&m.direct_packet[0..2], &[0x0D, 0x7A][..]);
        assert_eq!(&m.direct_packet[2..5], &BLUE.to_bytes()[..]);
        assert!(m.sent.iter().any(|r| r.len() == 6 && r[0] == 0x0E && r[3] == 1));
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn each_flash_mouse_reads_and_changes_its_stored_mode_and_colours() {
        for (id, p) in [
            (0x2DE6, Params::Burst { leds: 1 }),
            (0x2DE1, Params::Burst { leds: 2 }),
            (0x2C88, Params::KonePro { leds: 2 }),
        ] {
            let state = Arc::new(Mutex::new(Mouse {
                profile: 0,
                chosen: None,
                ready: true,
                block: flash_block(p, flash::STATIC),
                direct_packet: Vec::new(),
                stores: true,
                sent: Vec::new(),
            }));
            let model = find(0x1E7D, id).expect("a Roccat model");
            assert_eq!((model.interface, model.usage_page), (Some(3), Some(0xFF01)));
            let mut task =
                start_for_test(Box::new(fake(state.clone(), false)), model, id, true, temp("flash")).unwrap();
            assert!(task.info.problem.is_none() && task.info.editable, "{id:04x}: {:?}", task.info.problem);
            assert_eq!(
                task.info.settings.leds.len(),
                match p {
                    Params::Burst { leds } | Params::KonePro { leds } => usize::from(leds),
                    Params::KoneXp => 0,
                }
            );
            assert_eq!(task.info.settings.leds[0].color, RED);
            let mut wanted = task.info.settings.clone();
            wanted.leds[0].mode = flash::BREATHING;
            wanted.leds[0].brightness = Some(50);
            wanted.leds[0].color = BLUE;
            task.change(&wanted, false, None).unwrap();
            {
                let m = state.lock().unwrap();
                assert_eq!(m.block[30], flash::BREATHING, "{id:04x}");
                assert_eq!(m.block[32], raw(50), "{id:04x}");
                let total: u16 = if matches!(p, Params::Burst { .. }) {
                    m.block[..61].iter().map(|&b| u16::from(b)).sum()
                } else {
                    m.block[..67].iter().map(|&b| u16::from(b)).sum()
                };
                assert_eq!(m.block[m.block.len() - 2..], total.to_le_bytes(), "{id:04x}");
                assert!(m.sent.iter().any(|r| r.len() == 6 && r[0] == 0x0E && r[3] == 0), "{id:04x}");
            }
            task.expire_undo();
            crate::worker::DeviceTask::tick(&mut task).unwrap();
            assert_eq!(state.lock().unwrap().block[30], flash::STATIC, "{id:04x}");
            let _ = std::fs::remove_dir_all(task.backups());
        }
    }

    #[test]
    fn an_unknown_or_direct_flash_mode_is_read_only() {
        for mode in [flash::DIRECT, 0x7F] {
            let state = Arc::new(Mutex::new(Mouse {
                profile: 0,
                chosen: None,
                ready: true,
                block: flash_block(Params::Burst { leds: 2 }, mode),
                direct_packet: Vec::new(),
                stores: true,
                sent: Vec::new(),
            }));
            let model = find(0x1E7D, 0x2DE1).unwrap();
            let task =
                start_for_test(Box::new(fake(state.clone(), false)), model, 0x2DE1, true, temp("flash-ro")).unwrap();
            assert!(task.info.problem.is_some() && !task.info.editable, "{mode:02x}");
            assert!(writes(&state).is_empty());
            let _ = std::fs::remove_dir_all(task.backups());
        }
    }

    #[test]
    fn a_write_the_mouse_does_not_keep_is_reported_and_put_back() {
        let state = Arc::new(Mutex::new(Mouse {
            profile: 0,
            chosen: None,
            ready: true,
            block: kone_xp_block(kone_xp::STATIC),
            direct_packet: Vec::new(),
            stores: false,
            sent: Vec::new(),
        }));
        let model = find(0x1E7D, 0x2C8B).unwrap();
        let mut task =
            start_for_test(Box::new(fake(state.clone(), true)), model, 0x2C8B, true, temp("kx-deaf")).unwrap();
        let mut wanted = task.info.settings.clone();
        wanted.leds[0].color = GREEN;
        let error = task.change(&wanted, false, None).unwrap_err().to_string();
        assert!(error.contains("reads back"), "{error}");
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn commands_outside_the_list_never_leave() {
        let state = Arc::new(Mutex::new(Mouse {
            profile: 0,
            chosen: None,
            ready: true,
            block: kone_xp_block(kone_xp::STATIC),
            direct_packet: Vec::new(),
            stores: true,
            sent: Vec::new(),
        }));
        let hid = fake(state.clone(), true);
        let mut io = Io::new(Box::new(hid), RoccatLighting::new(Params::KoneXp).commands(), true);
        assert!(io.send_numbered(&[0x06, 0x01]).is_err(), "not a mode block");
        assert!(io.send_numbered(&[0x0D, 0x01]).is_err(), "not a direct packet");
        assert!(state.lock().unwrap().sent.is_empty());
    }

    #[test]
    fn percent_and_back_is_exact() {
        for p in 0..=100 {
            assert_eq!(percent(raw(p)), p);
        }
    }
}
