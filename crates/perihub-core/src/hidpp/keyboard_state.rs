//! What a Logitech keyboard says about its backlight (0x1982), about the computers it can switch between
//! (Easy-Switch, 0x1814 and its host details, 0x1815), and the backlight changes PeriHub offers. All reads are in
//! `READ_ONLY_CALLS`; the changes (switching host, renaming a host, setting the backlight) are experimental and go
//! through the device's normal access checks (docs/protocols/logitech-keyboard-state.md has the bytes and sources).

use serde::{Deserialize, Serialize};

use super::{HidppDevice, feature};
use crate::error::{Error, Result};

/// The computers a keyboard can be connected to (0x1814 function 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EasySwitch {
    /// How many hosts the keyboard has keys for.
    pub hosts: u8,
    /// The one it is connected to now, counted from 0.
    pub current: u8,
}

/// How a paired host of 0x1815 connects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HostConnection {
    Unifying,
    Usb,
    Bluetooth,
    Bolt,
    Unknown,
}

impl HostConnection {
    fn of(bus: u8) -> Self {
        match bus {
            1 => Self::Unifying,
            2 => Self::Usb,
            3 | 4 => Self::Bluetooth,
            5 => Self::Bolt,
            _ => Self::Unknown,
        }
    }
}

/// The operating system recorded for a host slot (0x1815 function 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostOs {
    pub kind: String,
    pub major: u8,
    pub minor: u16,
    pub patch: u16,
}

/// One computer of 0x1815 HostsInfo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostSlot {
    pub index: u8,
    pub paired: bool,
    pub connection: HostConnection,
    pub name: Option<String>,
    pub name_max_len: u8,
    pub os: Option<HostOs>,
}

/// Every host slot of a keyboard with 0x1815 HostsInfo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostsInfo {
    /// The slot the keyboard is connected to now, when it named one.
    pub current: Option<u8>,
    pub slots: Vec<HostSlot>,
    /// The names of the computers can be changed (capability bit 1).
    pub can_rename: bool,
}

/// The most host slots read: the device says how many it has.
const MAX_HOSTS: u8 = 8;
/// Bytes of a host name in one 0x1815 function 3 / 4 report.
const HOST_NAME_CHUNK: usize = 14;

/// The operating system a 0x1815 OS type names.
fn os_kind(os_type: u8) -> Option<&'static str> {
    Some(match os_type {
        1 => "windows",
        2 => "windows_embedded",
        3 => "linux",
        4 => "chrome_os",
        5 => "android",
        6 => "macos",
        7 => "ios",
        8 => "web_os",
        9 => "tizen",
        _ => return None,
    })
}

/// A friendly name from the device's bytes: up to the first zero byte, as UTF-8 with invalid sequences replaced.
fn decode_name(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
    (end > 0).then(|| String::from_utf8_lossy(&bytes[..end]).into_owned())
}

/// The backlight as the keyboard reports it (0x1982 function 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Backlight {
    /// The backlight is on (byte 0).
    pub enabled: bool,
    /// The modes the keyboard offers: lit by its ambient sensor, lit for a while after a key press, or at a fixed
    /// level (bits 3, 4 and 5 of byte 2).
    pub automatic: bool,
    pub temporary: bool,
    pub permanent: bool,
    /// The mode it is in now: bits 3 and 4 of the options byte (byte 1).
    pub mode: u8,
    /// The level it shows in the fixed mode (byte 5).
    pub level: u8,
    /// How many levels there are (function 2), from version 3 of the feature on.
    pub levels: Option<u8>,
    /// How long it stays lit, in seconds: with the hands away, with the hands near, and on external power.
    /// The keyboard counts in units of 5 seconds (bytes 6 to 11, little endian).
    pub hands_out_s: u32,
    pub hands_in_s: u32,
    pub powered_s: u32,
}

/// A backlight change, as the page asks for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BacklightChange {
    Enabled { enabled: bool },
    Automatic { automatic: bool },
    Level { level: u8 },
    Duration { seconds: u32 },
}

/// The keyboard reports its delays in units of this many seconds.
const DELAY_UNIT_S: u32 = 5;
/// Longest duration the feature accepts, in 5-second units (7200 seconds).
const MAX_DURATION_UNITS: u32 = 0x05a0;

/// Parses 0x1982 function 0: enabled, options, supported modes, effects (2 bytes), level, three delays (2 bytes each).
fn parse_backlight(reply: &[u8; 16]) -> Backlight {
    let delay = |at: usize| u32::from(u16::from_le_bytes([reply[at], reply[at + 1]])) * DELAY_UNIT_S;
    Backlight {
        enabled: reply[0] != 0,
        automatic: reply[2] & 0x08 != 0,
        temporary: reply[2] & 0x10 != 0,
        permanent: reply[2] & 0x20 != 0,
        mode: (reply[1] >> 3) & 0x03,
        level: reply[5],
        levels: None,
        hands_out_s: delay(6),
        hands_in_s: delay(8),
        powered_s: delay(10),
    }
}

impl HidppDevice {
    /// The hosts of a keyboard with Easy-Switch: function 0 of 0x1814 gives their number and the current one.
    pub fn easy_switch(&mut self) -> Result<EasySwitch> {
        let reply = self.call(feature::CHANGE_HOST, 0, &[])?;
        if reply[0] == 0 || reply[1] >= reply[0] {
            return Err(Error::Protocol(format!("Easy-Switch answered {} hosts, on {}", reply[0], reply[1])));
        }
        Ok(EasySwitch { hosts: reply[0], current: reply[1] })
    }

    /// Switches the device to host `host` (counted from 0): 0x1814 function 1. Sent without waiting for a reply:
    /// the device usually resets and leaves this computer after acting on it.
    pub fn switch_host(&mut self, host: u8) -> Result<()> {
        let now = self.easy_switch()?;
        if host >= now.hosts {
            return Err(Error::Invalid(format!("Easy-Switch has hosts 1 to {}", now.hosts)));
        }
        if host == now.current {
            return Err(Error::Invalid("the device is already on that computer".into()));
        }
        self.notify(feature::CHANGE_HOST, 1, &[host])
    }

    /// Everything 0x1815 HostsInfo says: the paired computers, their names, OS and connection. `None` when the
    /// device does not have the feature.
    pub fn hosts_info(&mut self) -> Result<Option<HostsInfo>> {
        let info = match self.call(feature::HOSTS_INFO, 0, &[]) {
            Ok(info) => info,
            Err(Error::FeatureMissing(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let capabilities = info[0];
        let host_count = info[2].min(MAX_HOSTS);
        let current = (info[3] != 0xFF && info[3] < host_count).then_some(info[3]);
        let mut slots = Vec::with_capacity(host_count as usize);
        for index in 0..host_count {
            slots.push(self.host_slot(index)?);
        }
        Ok(Some(HostsInfo { current, slots, can_rename: capabilities & 0x02 != 0 }))
    }

    fn host_slot(&mut self, index: u8) -> Result<HostSlot> {
        let slot = self.call(feature::HOSTS_INFO, 1, &[index])?;
        if slot[0] != index {
            return Err(Error::Protocol(format!("host slot {index} answered as {}", slot[0])));
        }
        let paired = slot[1] == 1;
        let connection = HostConnection::of(slot[2]);
        let name_len = slot[4];
        let name_max_len = slot[5];
        let (name, os) = if paired { (self.host_name(index, name_len)?, self.host_os(index)?) } else { (None, None) };
        Ok(HostSlot { index, paired, connection, name, name_max_len, os })
    }

    fn host_name(&mut self, index: u8, name_len: u8) -> Result<Option<String>> {
        if name_len == 0 {
            return Ok(None);
        }
        let mut bytes = Vec::with_capacity(usize::from(name_len));
        let mut offset = 0u8;
        while offset < name_len {
            match self.call(feature::HOSTS_INFO, 3, &[index, offset]) {
                Ok(chunk) if chunk[0] == index && chunk[1] == offset => {
                    let take = usize::from(name_len - offset).min(HOST_NAME_CHUNK);
                    bytes.extend_from_slice(&chunk[2..2 + take]);
                    offset = offset.saturating_add(HOST_NAME_CHUNK as u8);
                }
                Ok(_) => return Err(Error::Protocol("a host name chunk answered out of order".into())),
                Err(Error::Hidpp(_)) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        bytes.truncate(usize::from(name_len));
        Ok(decode_name(&bytes))
    }

    fn host_os(&mut self, index: u8) -> Result<Option<HostOs>> {
        match self.call(feature::HOSTS_INFO, 7, &[index]) {
            Ok(reply) if reply[0] != index => Err(Error::Protocol("a host OS answered for another slot".into())),
            Ok(reply) => Ok(os_kind(reply[1]).map(|kind| HostOs {
                kind: kind.to_string(),
                major: reply[2],
                minor: u16::from_be_bytes([reply[3], reply[4]]),
                patch: u16::from_be_bytes([reply[5], reply[6]]),
            })),
            Err(Error::Hidpp(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Renames the computer on host `slot` (0x1815 function 4), writing its whole name buffer zero-padded and
    /// reading it back. Returns the slots as the device reports them afterwards.
    pub fn rename_host(&mut self, slot: u8, name: &str, max_len: u8) -> Result<HostsInfo> {
        let bytes = name.as_bytes();
        if bytes.is_empty() {
            return Err(Error::Invalid("a host name cannot be empty".into()));
        }
        if bytes.len() > usize::from(max_len) {
            return Err(Error::Invalid(format!("the host name is longer than {max_len} bytes")));
        }
        let mut offset = 0u8;
        while offset < max_len {
            let start = usize::from(offset).min(bytes.len());
            let end = (usize::from(offset) + HOST_NAME_CHUNK).min(bytes.len());
            let mut params = [0u8; 16];
            params[0] = slot;
            params[1] = offset;
            params[2..2 + (end - start)].copy_from_slice(&bytes[start..end]);
            self.call(feature::HOSTS_INFO, 4, &params)?;
            offset = offset.saturating_add(HOST_NAME_CHUNK as u8);
        }
        let after = self.hosts_info()?.ok_or(Error::FeatureMissing(feature::HOSTS_INFO))?;
        let actual = after.slots.iter().find(|s| s.index == slot).and_then(|s| s.name.as_deref());
        if actual != Some(name) {
            return Err(Error::Protocol(format!("the host name was not kept (read back {actual:?})")));
        }
        Ok(after)
    }

    /// The backlight of a keyboard with 0x1982. `version` is the version of the feature the device lists: the number
    /// of levels is only asked from version 3 on, where the function exists.
    pub fn backlight(&mut self, version: u8) -> Result<Backlight> {
        let mut backlight = parse_backlight(&self.call(feature::BACKLIGHT2, 0, &[])?);
        if version >= 3 {
            backlight.levels = self.call(feature::BACKLIGHT2, 2, &[]).ok().map(|reply| reply[0]).filter(|&n| n > 0);
        }
        Ok(backlight)
    }

    /// Changes the backlight, keeping every byte the change does not touch as it was read (the effect, the
    /// durations, the options without a name), then reads it back. The change is kept by the keyboard.
    pub fn set_backlight(&mut self, version: u8, change: BacklightChange) -> Result<Backlight> {
        let config = self.call(feature::BACKLIGHT2, 0, &[])?;
        let info = if version >= 3 { Some(self.call(feature::BACKLIGHT2, 2, &[])?) } else { None };
        let automatic_supported = config[2] & 0x08 != 0;
        let manual_supported = config[2] & 0x20 != 0;
        let levels = info.as_ref().map(|reply| reply[0]);
        let shown_level = info.as_ref().map_or(config[5], |reply| reply[1]);
        let mut enabled = config[0] & 1 != 0;
        let options = config[1];
        let mut mode = (config[1] >> 3) & 0x03;
        let mut level = config[5];
        let mut durations = [0u16; 4];
        for (i, duration) in durations.iter_mut().enumerate() {
            *duration = u16::from_le_bytes([config[6 + 2 * i], config[7 + 2 * i]]);
        }
        match change {
            BacklightChange::Enabled { enabled: on } => enabled = on,
            BacklightChange::Automatic { automatic: true } => {
                if !(automatic_supported && manual_supported) {
                    return Err(Error::Invalid(
                        "this keyboard does not offer automatic and fixed backlight modes".into(),
                    ));
                }
                mode = 1;
            }
            BacklightChange::Automatic { automatic: false } => {
                if !manual_supported {
                    return Err(Error::Invalid("this keyboard does not offer a fixed backlight level".into()));
                }
                mode = 3;
                if version >= 3 {
                    level = shown_level;
                }
            }
            BacklightChange::Level { level: wanted } => {
                if !manual_supported {
                    return Err(Error::Invalid("this keyboard does not offer a fixed backlight level".into()));
                }
                if version < 3 {
                    return Err(Error::Invalid(
                        "this keyboard does not let software choose the backlight level".into(),
                    ));
                }
                let available = levels.ok_or(Error::Protocol("the keyboard reported no backlight levels".into()))?;
                if wanted >= available {
                    return Err(Error::Invalid(format!("this keyboard has backlight levels 0 to {}", available - 1)));
                }
                mode = 3;
                level = wanted;
            }
            BacklightChange::Duration { seconds } => {
                if version < 3 {
                    return Err(Error::Invalid("this keyboard does not let software set the backlight timer".into()));
                }
                if seconds == 0 || !seconds.is_multiple_of(DELAY_UNIT_S) {
                    return Err(Error::Invalid("the backlight timer is a whole number of 5 seconds".into()));
                }
                let units = seconds / DELAY_UNIT_S;
                if units > MAX_DURATION_UNITS {
                    return Err(Error::Invalid("the backlight timer is at most 7200 seconds".into()));
                }
                let units = units as u16;
                durations[0] = units;
                durations[1] = units;
            }
        }
        let options_byte = (options & !0x18) | ((mode & 0x03) << 3);
        let mut args = [0u8; 16];
        args[0] = u8::from(enabled);
        args[1] = options_byte;
        args[2] = 0xFF;
        args[3] = level;
        for (i, duration) in durations.iter().enumerate() {
            args[4 + 2 * i..6 + 2 * i].copy_from_slice(&duration.to_le_bytes());
        }
        self.call(feature::BACKLIGHT2, 1, &args)?;
        let after = self.call(feature::BACKLIGHT2, 0, &[])?;
        let after_info = if version >= 3 { Some(self.call(feature::BACKLIGHT2, 2, &[])?) } else { None };
        let mut out = parse_backlight(&after);
        out.levels = after_info.map(|reply| reply[0]).filter(|&n| n > 0);
        let kept = match change {
            BacklightChange::Enabled { enabled: wanted } => out.enabled == wanted,
            BacklightChange::Automatic { automatic: true } => matches!(out.mode, 1 | 2),
            BacklightChange::Automatic { automatic: false } => out.mode == 3,
            BacklightChange::Level { level: wanted } => out.mode == 3 && out.level == wanted,
            BacklightChange::Duration { seconds } => out.hands_out_s == seconds && out.hands_in_s == seconds,
        };
        if !kept {
            return Err(Error::Protocol("the backlight read-back differs from the requested value".into()));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::super::REPORT_LONG;
    use super::super::tests::{FakeDevice, reply};
    use super::*;

    const FEATURES: &[u16] = &[feature::ROOT, feature::CHANGE_HOST, feature::HOSTS_INFO, feature::BACKLIGHT2];

    /// A keyboard: three hosts, the second one current; backlight on in the fixed mode at level 3 of 7, with the
    /// delays 10 s, 20 s and 600 s, and all three modes offered. Host slot 1 is paired as "Studio" with macOS.
    fn keyboard() -> FakeDevice {
        let backlight = Arc::new(Mutex::new([1u8, 0x18, 0x38, 0, 0, 3, 2, 0, 4, 0, 120, 0, 0, 0, 0, 0]));
        FakeDevice::new(move |request| {
            if request[0] != REPORT_LONG {
                return Vec::new();
            }
            let (index, function) = (request[2] as usize, request[3] >> 4);
            let p = &request[4..];
            let payload: Vec<u8> = match (FEATURES.get(index).copied(), function) {
                (Some(feature::ROOT), 0) => {
                    let id = u16::from_be_bytes([request[4], request[5]]);
                    vec![FEATURES.iter().position(|&f| f == id).unwrap_or(0) as u8, 0, 3]
                }
                (Some(feature::ROOT), 1) => vec![4, 5, request[6]],
                (Some(feature::CHANGE_HOST), 0) => vec![3, 1],
                (Some(feature::CHANGE_HOST), 1) => vec![],
                (Some(feature::HOSTS_INFO), 0) => vec![0x0A, 0x03, 3, 1],
                (Some(feature::HOSTS_INFO), 1) => match p[0] {
                    0 => vec![0, 0, 0, 0, 0, 0],
                    1 => vec![1, 1, 5, 1, 6, 32],
                    _ => vec![2, 0, 1, 0, 0, 0],
                },
                (Some(feature::HOSTS_INFO), 3) => {
                    let offset = p[1];
                    let mut out = vec![p[0], offset];
                    let name = b"Studio";
                    let start = usize::from(offset);
                    let mut chunk = vec![0u8; 14];
                    if let Some(rest) = name.get(start..) {
                        let take = rest.len().min(14);
                        chunk[..take].copy_from_slice(&rest[..take]);
                    }
                    out.extend(chunk);
                    out
                }
                (Some(feature::HOSTS_INFO), 4) => vec![],
                (Some(feature::HOSTS_INFO), 7) => {
                    if p[0] == 1 {
                        vec![1, 6, 15, 0x01, 0x02, 0x03, 0x04]
                    } else {
                        vec![p[0], 0]
                    }
                }
                (Some(feature::BACKLIGHT2), 0) => backlight.lock().unwrap().to_vec(),
                (Some(feature::BACKLIGHT2), 1) => {
                    let mut current = backlight.lock().unwrap();
                    current[0] = p[0];
                    current[1] = p[1];
                    current[5] = p[3];
                    current[6..14].copy_from_slice(&p[4..12]);
                    vec![]
                }
                (Some(feature::BACKLIGHT2), 2) => vec![7, 3, 5, 0],
                _ => return vec![],
            };
            vec![reply(request, &payload)]
        })
    }

    #[test]
    fn the_hosts_and_the_backlight_are_read_as_documented() {
        let fake = keyboard();
        let written = fake.written.clone();
        let mut dev = HidppDevice::over_bluetooth(fake, true).unwrap();
        assert_eq!(dev.easy_switch().unwrap(), EasySwitch { hosts: 3, current: 1 });
        let backlight = dev.backlight(3).unwrap();
        assert_eq!(
            backlight,
            Backlight {
                enabled: true,
                automatic: true,
                temporary: true,
                permanent: true,
                mode: 3,
                level: 3,
                levels: Some(7),
                hands_out_s: 10,
                hands_in_s: 20,
                powered_s: 600,
            }
        );
        // Before version 3 the number of levels is not asked.
        let before = written.lock().unwrap().len();
        assert_eq!(dev.backlight(2).unwrap().levels, None);
        let sent = written.lock().unwrap()[before..].to_vec();
        assert!(sent.iter().all(|r| r[3] >> 4 == 0 || r[2] == 0), "{sent:?}");
        // Only reads went out, and the connection refuses a change on a read-only device.
        for request in written.lock().unwrap().iter().filter(|r| r[2] > 0) {
            assert!(super::super::is_read_call(FEATURES[request[2] as usize], request[3] >> 4, &request[4..]));
        }
        assert!(dev.notify(feature::CHANGE_HOST, 1, &[0]).is_err());
        assert!(dev.call(feature::BACKLIGHT2, 1, &[1, 0x18, 0xFF, 3, 0, 0, 0, 0, 0, 0, 0, 0]).is_err());
    }

    #[test]
    fn host_slots_names_and_os_are_read() {
        let mut dev = HidppDevice::over_bluetooth(keyboard(), true).unwrap();
        let hosts = dev.hosts_info().unwrap().unwrap();
        assert_eq!(hosts.current, Some(1));
        assert!(hosts.can_rename);
        assert_eq!(hosts.slots.len(), 3);
        assert_eq!(hosts.slots[1].name.as_deref(), Some("Studio"));
        assert_eq!(hosts.slots[1].connection, HostConnection::Bolt);
        assert_eq!(hosts.slots[1].name_max_len, 32);
        let os = hosts.slots[1].os.as_ref().unwrap();
        assert_eq!((os.kind.as_str(), os.major, os.minor, os.patch), ("macos", 15, 258, 772));
        assert!(!hosts.slots[0].paired && hosts.slots[2].name.is_none());
    }

    #[test]
    fn switching_and_renaming_hosts_and_setting_the_backlight_are_read_back() {
        let fake = keyboard();
        let written = fake.written.clone();
        let mut dev = HidppDevice::over_bluetooth(fake, false).unwrap();
        dev.switch_host(2).unwrap();
        let host_switch = written.lock().unwrap().iter().any(|r| r[2] == 1 && r[3] >> 4 == 1 && r[4] == 2);
        assert!(host_switch, "the host switch was not sent");
        assert!(dev.switch_host(3).is_err(), "past the host count");

        // Rename: the write covers the whole 32-byte buffer, zero-padded.
        let fake = keyboard();
        let written = fake.written.clone();
        let mut dev = HidppDevice::over_bluetooth(fake, false).unwrap();
        let after = dev.rename_host(1, "Studio", 32).unwrap();
        assert_eq!(after.slots[1].name.as_deref(), Some("Studio"));
        let writes: Vec<Vec<u8>> =
            written.lock().unwrap().iter().filter(|r| r[2] == 2 && r[3] >> 4 == 4).map(|r| r[4..20].to_vec()).collect();
        assert_eq!(writes.len(), 3, "32 bytes in 14-byte chunks");
        assert!(writes.iter().all(|p| p[0] == 1 && p[2..].iter().all(|&b| b == 0 || b >= b' ')));

        // Backlight: enabling, level, duration and automatic mode.
        let fake = keyboard();
        let written = fake.written.clone();
        let mut dev = HidppDevice::over_bluetooth(fake, false).unwrap();
        let off = dev.set_backlight(3, BacklightChange::Enabled { enabled: false }).unwrap();
        assert!(!off.enabled && off.mode == 3 && off.level == 3);
        let level = dev.set_backlight(3, BacklightChange::Level { level: 2 }).unwrap();
        assert_eq!((level.mode, level.level, level.levels), (3, 2, Some(7)));
        let timer = dev.set_backlight(3, BacklightChange::Duration { seconds: 15 }).unwrap();
        assert_eq!((timer.hands_out_s, timer.hands_in_s, timer.powered_s), (15, 15, 600));
        let auto = dev.set_backlight(3, BacklightChange::Automatic { automatic: true }).unwrap();
        assert_eq!(auto.mode, 1);
        assert!(dev.set_backlight(2, BacklightChange::Level { level: 2 }).is_err());
        let last: Vec<u8> = written
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|r| r[2] == 3 && r[3] >> 4 == 1)
            .map(|r| r[4..8].to_vec())
            .unwrap();
        assert_eq!(last, [0, 0x08, 0xFF, 2], "disabled, automatic mode, keep effect, held level");
        assert_eq!(dev.hosts_info().unwrap().unwrap().slots[1].name.as_deref(), Some("Studio"));
    }

    #[test]
    fn a_backlight_without_the_modes_bits_offers_none() {
        let mut bytes = [0u8; 16];
        bytes[0] = 1;
        let backlight = parse_backlight(&bytes);
        assert!(backlight.enabled && !backlight.automatic && !backlight.temporary && !backlight.permanent);
        assert_eq!((backlight.mode, backlight.hands_out_s), (0, 0));
    }
}
