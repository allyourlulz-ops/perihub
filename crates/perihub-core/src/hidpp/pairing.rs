// Portions of this file are ported from OpenLogi (https://github.com/AprilNEA/OpenLogi),
// crates/openlogi-device/src/pairing/registers.rs and pairing/notification.rs:
// Copyright (c) 2026 AprilNEA, licensed under MIT OR Apache-2.0 (used here under MIT; see
// THIRD-PARTY-NOTICES.md). Adapted for PeriHub (fork build): synchronous, over PeriHub's `Transport`.

//! Read-only inventory of Logitech Unifying, Nano and Logi Bolt receivers (no Logitech code or binary is used).
//!
//! Upstream PeriHub never sends a receiver's own HID++ 1.0 registers. This fork sends only reads, from the
//! **Receivers** page and from device detection:
//!
//! - register `0x02` (connections): read, for the number of paired devices;
//! - long register `0xB5` (receiver information): read, for the serial number, a slot's pairing information and its
//!   name (the detection also reads a slot's pairing information, see [`slot_pairing_info`]).
//!
//! Nothing here pairs or unpairs a device: no receiver configuration register is ever written.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::receiver::{self, Bus, Presence};
use super::{REPORT_LONG, REPORT_SHORT, Transport};
use crate::error::{Error, Result};

/// HID++ device index of the receiver itself.
pub const RECEIVER_INDEX: u8 = 0xFF;

/// HID++ 1.0 read sub-ids (message types).
pub mod sub {
    pub const GET_REGISTER: u8 = 0x81;
    pub const GET_LONG_REGISTER: u8 = 0x83;
    pub const ERROR: u8 = 0x8F;
}

/// Receiver registers this module reads, and nothing else.
pub mod register {
    pub const CONNECTIONS: u8 = 0x02;
    pub const RECEIVER_INFO: u8 = 0xB5;
}

/// Notification sub-ids a receiver sends.
pub mod note {
    pub const DEVICE_CONNECTION: u8 = 0x41;
    pub const UNIFYING_LOCK: u8 = 0x4A;
    pub const PASSKEY_REQUEST: u8 = 0x4D;
    pub const DEVICE_DISCOVERY: u8 = 0x4F;
    pub const DISCOVERY_STATUS: u8 = 0x53;
    pub const PAIRING_STATUS: u8 = 0x54;
}

const REPLY_TIMEOUT: Duration = Duration::from_millis(1000);

/// The three families of receivers PeriHub lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    /// Unifying (`c52b`, `c532`).
    Unifying,
    /// Nano receivers that speak HID++ (`c534`, `c52f`).
    Nano,
    /// Logi Bolt (`c548`).
    Bolt,
}

impl Family {
    pub fn of(product_id: u16) -> Option<Self> {
        if product_id == receiver::BOLT {
            Some(Self::Bolt)
        } else if receiver::NANO.contains(&product_id) {
            Some(Self::Nano)
        } else if receiver::is_unifying(product_id) {
            Some(Self::Unifying)
        } else {
            None
        }
    }

    /// Slots the receiver has (Solaar's and Logitech's numbers: 6, or 2 for the `c534` Nano receiver).
    pub fn slots(self, product_id: u16) -> u8 {
        if product_id == 0xC534 {
            2
        } else if matches!(self, Self::Nano) {
            1
        } else {
            6
        }
    }
}

/// Why a receiver register read failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "code", rename_all = "snake_case")]
pub enum PairingError {
    /// The receiver refused the request with this HID++ 1.0 error code.
    Register(u8),
    /// Reading from the receiver failed.
    Io(String),
}

impl std::fmt::Display for PairingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Register(code) => write!(f, "the receiver refused the request (HID++ 1.0 error {code:#04x})"),
            Self::Io(text) => write!(f, "{text}"),
        }
    }
}

impl From<Error> for PairingError {
    fn from(e: Error) -> Self {
        Self::Io(e.to_string())
    }
}

// ----- messages -----

/// A short register request: `[10, ff, sub_id, register, p0, p1, p2]`.
pub fn short_request(sub_id: u8, register: u8, params: [u8; 3]) -> [u8; 7] {
    [REPORT_SHORT, RECEIVER_INDEX, sub_id, register, params[0], params[1], params[2]]
}

/// What a report read from the receiver is, for a request with `sub_id` on `register`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// The answer: the bytes after the register byte.
    Answer(Vec<u8>),
    /// The receiver's HID++ 1.0 error code for this request.
    Refused(u8),
    /// Something else: a notification or the answer to another request.
    Other,
}

pub fn match_reply(sub_id: u8, register: u8, report: &[u8]) -> Reply {
    if report.len() < 7 || !(report[0] == REPORT_SHORT || report[0] == REPORT_LONG) || report[1] != RECEIVER_INDEX {
        return Reply::Other;
    }
    if report[2] == sub_id && report[3] == register {
        return Reply::Answer(report[4..].to_vec());
    }
    if report[2] == sub::ERROR && report[3] == sub_id && report[4] == register {
        return Reply::Refused(report[5]);
    }
    Reply::Other
}

/// Splits a raw report into `(device index, sub-id, payload)`, where `payload[0]` is the HID++ 1.0 "address" byte.
/// Short payloads are padded with zeros.
pub fn decode(report: &[u8]) -> Option<(u8, u8, [u8; 17])> {
    if report.len() < 7 || !(report[0] == REPORT_SHORT || report[0] == REPORT_LONG) {
        return None;
    }
    let mut payload = [0u8; 17];
    let end = (report.len() - 3).min(17);
    payload[..end].copy_from_slice(&report[3..3 + end]);
    Some((report[1], report[2], payload))
}

/// A receiver notification that matters to pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notification {
    /// Bolt discovery, first frame of a device: kind, BTLE address, authentication method.
    DiscoveryInfo {
        counter: u16,
        kind: u8,
        address: [u8; 6],
        authentication: u8,
    },
    /// Bolt discovery, second frame: the name.
    DiscoveryName {
        counter: u16,
        name: String,
    },
    /// Bolt pairing done, in this slot.
    PairingSucceeded {
        slot: u8,
    },
    /// Bolt pairing or discovery error.
    PairingError(u8),
    /// Bolt passkey to type (keyboard) or click (mouse).
    Passkey {
        digits: String,
        value: u32,
    },
    MalformedPasskey,
    /// A device linked in this slot (or its link went down).
    Connected {
        slot: u8,
        established: bool,
        wireless_id: u16,
        kind: u8,
    },
    /// Unifying lock changed: open or closed, with an error code (0 for none).
    UnifyingLock {
        open: bool,
        error: u8,
    },
}

/// Parses a notification (`payload` as [`decode`] gives it). `None` for anything not recognized.
pub fn parse_notification(sub_id: u8, device_index: u8, p: [u8; 17]) -> Option<Notification> {
    match sub_id {
        note::DEVICE_CONNECTION => Some(Notification::Connected {
            slot: device_index,
            // bit 6 of the flags byte set: link not established.
            established: p[1] & (1 << 6) == 0,
            kind: p[1] & 0x0F,
            wireless_id: u16::from_le_bytes([p[2], p[3]]),
        }),
        note::DEVICE_DISCOVERY => {
            let counter = u16::from(p[0]) + u16::from(p[1]) * 256;
            match p[2] {
                0 => {
                    let mut address = [0u8; 6];
                    address.copy_from_slice(&p[7..13]);
                    Some(Notification::DiscoveryInfo { counter, kind: p[4], address, authentication: p[15] })
                }
                1 => {
                    let len = usize::from(p[3]).min(p.len() - 4);
                    let name = String::from_utf8_lossy(&p[4..4 + len]).into_owned();
                    Some(Notification::DiscoveryName { counter, name })
                }
                _ => None,
            }
        }
        note::DISCOVERY_STATUS => (p[1] != 0).then_some(Notification::PairingError(p[1])),
        note::PAIRING_STATUS => {
            if p[1] != 0 {
                Some(Notification::PairingError(p[1]))
            } else if p[0] == 0x02 {
                Some(Notification::PairingSucceeded { slot: p[8] })
            } else {
                None
            }
        }
        note::PASSKEY_REQUEST => {
            let digits = &p[1..7];
            let len = digits.iter().position(|&b| b == 0).unwrap_or(digits.len());
            let digits = &digits[..len];
            if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
                return Some(Notification::MalformedPasskey);
            }
            let value = digits.iter().fold(0u32, |acc, &b| acc * 10 + u32::from(b - b'0'));
            Some(Notification::Passkey { digits: String::from_utf8_lossy(digits).into_owned(), value })
        }
        note::UNIFYING_LOCK => Some(Notification::UnifyingLock { open: p[0] & 0x01 != 0, error: p[1] }),
        _ => None,
    }
}

// ----- I/O -----

/// A receiver opened for its registers: on Windows its short and long HID++ collections, on Linux one node.
pub struct ReceiverIo<'a> {
    pub short: &'a dyn Transport,
    pub long: Option<&'a dyn Transport>,
    pub bus: Option<Bus>,
    /// Reports read while waiting for an answer that were not that answer.
    pub notifications: VecDeque<Vec<u8>>,
}

impl<'a> ReceiverIo<'a> {
    pub fn new(short: &'a dyn Transport, long: Option<&'a dyn Transport>, bus: Option<Bus>) -> Self {
        Self { short, long, bus, notifications: VecDeque::new() }
    }

    fn writer(&self, report: &[u8]) -> &'a dyn Transport {
        if report[0] == REPORT_LONG { self.long.unwrap_or(self.short) } else { self.short }
    }

    /// Reads one report from either collection, waiting up to `wait`.
    pub fn read_one(&mut self, wait: Duration) -> Result<Option<Vec<u8>>> {
        let mut buf = [0u8; 64];
        let deadline = Instant::now() + wait;
        loop {
            let mut sources: Vec<&dyn Transport> = vec![self.short];
            sources.extend(self.long);
            for s in sources {
                let left = deadline.saturating_duration_since(Instant::now());
                let ms = (left.as_millis() as i32).clamp(1, 10);
                let n = s.read_timeout(&mut buf, ms)?;
                if n > 0 {
                    return Ok(Some(buf[..n].to_vec()));
                }
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
        }
    }

    /// Sends a read request and waits for its answer.
    fn request(&mut self, report: &[u8], sub_id: u8, register: u8) -> std::result::Result<Vec<u8>, PairingError> {
        let bus = self.bus.clone();
        let _turn = bus.as_ref().map(receiver::take_turn);
        self.writer(report).write(report)?;
        let deadline = Instant::now() + REPLY_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(PairingError::Io(Error::Timeout.to_string()));
            }
            let Some(r) = self.read_one(left)? else { continue };
            match match_reply(sub_id, register, &r) {
                Reply::Answer(a) => return Ok(a),
                Reply::Refused(code) => return Err(PairingError::Register(code)),
                Reply::Other => self.notifications.push_back(r),
            }
        }
    }

    pub fn read_register(&mut self, register: u8) -> std::result::Result<[u8; 3], PairingError> {
        let a = self.request(&short_request(sub::GET_REGISTER, register, [0; 3]), sub::GET_REGISTER, register)?;
        Ok([a.first().copied().unwrap_or(0), a.get(1).copied().unwrap_or(0), a.get(2).copied().unwrap_or(0)])
    }

    /// Long register 0xB5, sub-register `sub_register`: 16 bytes, the first the sub-register again.
    pub fn read_info(&mut self, sub_register: u8) -> std::result::Result<Vec<u8>, PairingError> {
        let request = short_request(sub::GET_LONG_REGISTER, register::RECEIVER_INFO, [sub_register, 0, 0]);
        let a = self.request(&request, sub::GET_LONG_REGISTER, register::RECEIVER_INFO)?;
        if a.first() != Some(&sub_register) {
            return Err(PairingError::Io(format!("receiver information {sub_register:#04x}: unexpected answer")));
        }
        Ok(a)
    }
}

/// A slot of a receiver as the Receivers page lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PairedSlot {
    pub slot: u8,
    /// Online, asleep (paired but off or out of range), or empty.
    pub presence: &'static str,
    pub wireless_id: Option<u16>,
    /// 1 keyboard, 2 mouse, 3 numpad, 4 presenter, 8 trackball, 9 touchpad (the receiver's kind nibble).
    pub kind: Option<u8>,
    /// The name the receiver keeps for it (Unifying), or the fork's device table gives its wireless id.
    pub name: Option<String>,
}

/// What the Receivers page shows of one receiver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReceiverPairing {
    pub product_id: u16,
    pub name: &'static str,
    pub family: Family,
    pub slot_count: u8,
    pub serial: Option<String>,
    /// Paired devices as register 0x02 counts them.
    pub paired: Option<u8>,
    pub slots: Vec<PairedSlot>,
    /// What could not be read, for the page.
    pub errors: Vec<String>,
}

/// Unifying pairing information (0xB5, 0x20 + slot - 1): wireless id big-endian at 3..5, kind at 7. Bolt (0xB5,
/// 0x50 + slot): kind at 1, wireless id little-endian at 2..4.
pub fn parse_pairing_info(family: Family, info: &[u8]) -> Option<(u16, u8)> {
    if info.len() < 8 {
        return None;
    }
    let (id, kind) = match family {
        Family::Bolt => (u16::from_le_bytes([info[2], info[3]]), info[1] & 0x0F),
        _ => (u16::from_be_bytes([info[3], info[4]]), info[7] & 0x0F),
    };
    (id != 0 && id != 0xFFFF).then_some((id, kind))
}

/// What a Unifying or Nano receiver keeps for `slot` (long register 0xB5, 0x20 + slot - 1): the wireless id and the
/// kind of the device paired there. Only reads. The detection asks it for a device that does not tell its wireless id
/// itself, such as the M325 (HID++ 2.0) behind a Nano receiver. `None` for a Bolt or LIGHTSPEED receiver, for a
/// slot out of range, and when the receiver refuses or does not answer.
pub fn slot_pairing_info(io: &mut ReceiverIo<'_>, product_id: u16, slot: u8) -> Option<(u16, u8)> {
    let family = Family::of(product_id)?;
    if family == Family::Bolt || !(1..=6).contains(&slot) {
        return None;
    }
    let info = io.read_info(0x20 + slot - 1).ok()?;
    parse_pairing_info(family, &info)
}

/// A Unifying name register answer: `[sub, length, bytes…]`.
pub fn parse_name(info: &[u8]) -> Option<String> {
    let len = usize::from(*info.get(1)?).min(info.len().saturating_sub(2));
    let s = std::str::from_utf8(info.get(2..2 + len)?).ok()?.trim_end_matches('\0').trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Reads what is paired with a receiver: only reads.
pub fn read_receiver(io: &mut ReceiverIo<'_>, product_id: u16) -> Option<ReceiverPairing> {
    let family = Family::of(product_id)?;
    let mut errors = Vec::new();
    let serial = match io.read_info(0x03) {
        Ok(i) if i.len() >= 5 => Some(i[1..5].iter().map(|b| format!("{b:02X}")).collect()),
        Ok(_) => None,
        Err(e) => {
            errors.push(format!("serial number: {e}"));
            None
        }
    };
    let paired = match io.read_register(register::CONNECTIONS) {
        Ok(r) => Some(r[1]),
        Err(e) => {
            errors.push(format!("paired devices: {e}"));
            None
        }
    };
    let slot_count = family.slots(product_id);
    let mut slots = Vec::new();
    for slot in 1..=slot_count {
        let presence = {
            let bus = io.bus.clone();
            let _turn = bus.as_ref().map(receiver::take_turn);
            receiver::ping(io.short, io.long, slot)
        };
        let presence = match presence {
            Ok(Presence::Online) => "online",
            Ok(Presence::Asleep) => "asleep",
            Ok(Presence::Empty) => "empty",
            Err(_) => "unknown",
        };
        let info_sub = if family == Family::Bolt { 0x50 + slot } else { 0x20 + slot - 1 };
        let info = io.read_info(info_sub).ok().and_then(|i| parse_pairing_info(family, &i));
        let name =
            if family == Family::Bolt { None } else { io.read_info(0x40 + slot - 1).ok().and_then(|i| parse_name(&i)) };
        let name = name.or_else(|| info.and_then(|(id, _)| super::models::office_name(id).map(str::to_string)));
        if presence == "empty" && info.is_none() {
            continue;
        }
        slots.push(PairedSlot { slot, presence, wireless_id: info.map(|i| i.0), kind: info.map(|i| i.1), name });
    }
    Some(ReceiverPairing {
        product_id,
        name: receiver::name(product_id),
        family,
        slot_count,
        serial,
        paired,
        slots,
        errors,
    })
}

/// A receiver opened for the Receivers page: its own connection, next to PeriHub's other ones (Windows gives each
/// connection its own copy of every report, Linux's hidraw too), with the receiver's bus taken for each request.
pub struct Opened {
    pub product_id: u16,
    short: hidapi::HidDevice,
    long: Option<hidapi::HidDevice>,
    bus: Bus,
}

impl Opened {
    pub fn io(&self) -> ReceiverIo<'_> {
        ReceiverIo::new(&self.short, self.long.as_ref().map(|l| l as &dyn Transport), Some(self.bus.clone()))
    }

    pub fn family(&self) -> Option<Family> {
        Family::of(self.product_id)
    }
}

/// Opens every connected receiver that PeriHub lists (Unifying, Nano, Bolt), or the one with `product_id`. Receivers
/// the system refuses to open (on Linux, without the optional rule) are left out, with the reason in the second list.
pub fn open_receivers(product_id: Option<u16>) -> Result<(Vec<Opened>, Vec<String>)> {
    const LOGITECH: u16 = 0x046D;
    let api = hidapi::HidApi::new()?;
    let mut ids: Vec<u16> = api
        .device_list()
        .filter(|d| d.vendor_id() == LOGITECH && Family::of(d.product_id()).is_some())
        .map(|d| d.product_id())
        .filter(|id| product_id.is_none_or(|p| p == *id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let mut opened = Vec::new();
    let mut refused = Vec::new();
    for id in ids {
        let infos: Vec<&hidapi::DeviceInfo> =
            api.device_list().filter(|d| d.vendor_id() == LOGITECH && d.product_id() == id).collect();
        let usage = |u: u16| infos.iter().find(|d| d.usage_page() == 0xFF00 && d.usage() == u).copied();
        let (short, long) = match (usage(1), usage(2)) {
            (Some(s), Some(l)) if s.path() != l.path() => (s, Some(l)),
            (Some(s), _) => (s, None),
            (None, Some(l)) => (l, None),
            (None, None) => {
                let Some(d) = infos.iter().find(|d| d.interface_number() == receiver::hidpp_interface(id)) else {
                    refused.push(format!("{}: no HID++ collection found", receiver::name(id)));
                    continue;
                };
                (*d, None)
            }
        };
        let open = |d: &hidapi::DeviceInfo| api.open_path(d.path());
        match (open(short), long.map(open).transpose()) {
            (Ok(s), Ok(l)) => {
                let bus = receiver::bus(long.unwrap_or(short).path());
                opened.push(Opened { product_id: id, short: s, long: l, bus });
            }
            (Err(e), _) | (_, Err(e)) => refused.push(format!("{}: {e}", receiver::name(id))),
        }
    }
    Ok((opened, refused))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn long_note(sub_id: u8, index: u8, p: [u8; 17]) -> Vec<u8> {
        let mut r = vec![REPORT_LONG, index, sub_id];
        r.extend_from_slice(&p);
        r
    }

    #[test]
    fn decode_puts_the_address_byte_first() {
        let mut p = [0u8; 17];
        p[0] = 0x07;
        let (index, sub_id, payload) = decode(&long_note(note::DEVICE_DISCOVERY, 0xFF, p)).unwrap();
        assert_eq!((index, sub_id, payload[0]), (0xFF, note::DEVICE_DISCOVERY, 0x07));
        let (_, _, short) = decode(&[REPORT_SHORT, 1, 0x41, 0x04, 0x61, 0x0A, 0x40]).unwrap();
        assert_eq!(&short[..5], &[0x04, 0x61, 0x0A, 0x40, 0]);
        assert!(decode(&[0x02, 0, 0, 0, 0, 0, 0]).is_none(), "not HID++");
    }

    #[test]
    fn parses_discovery_frames() {
        let mut info = [0u8; 17];
        info[0] = 5;
        info[4] = 0x02;
        info[7..13].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF, 1, 2]);
        info[15] = 0x00;
        let mut name = [0u8; 17];
        name[0] = 5;
        name[2] = 1;
        name[3] = 5;
        name[4..9].copy_from_slice(b"MX Ky");
        let a = parse_notification(note::DEVICE_DISCOVERY, 0xFF, info).unwrap();
        assert_eq!(
            a,
            Notification::DiscoveryInfo {
                counter: 5,
                kind: 2,
                address: [0xDE, 0xAD, 0xBE, 0xEF, 1, 2],
                authentication: 0
            }
        );
        let b = parse_notification(note::DEVICE_DISCOVERY, 0xFF, name).unwrap();
        assert_eq!(b, Notification::DiscoveryName { counter: 5, name: "MX Ky".into() });
    }

    #[test]
    fn passkeys() {
        let mut p = [0u8; 17];
        p[1..7].copy_from_slice(b"123456");
        assert_eq!(
            parse_notification(note::PASSKEY_REQUEST, 0xFF, p),
            Some(Notification::Passkey { digits: "123456".into(), value: 123456 })
        );
        p[1..7].copy_from_slice(b"12a456");
        assert_eq!(parse_notification(note::PASSKEY_REQUEST, 0xFF, p), Some(Notification::MalformedPasskey));
    }

    #[test]
    fn bolt_status_notifications() {
        let mut p = [0u8; 17];
        p[0] = 0x02;
        p[8] = 3;
        assert_eq!(parse_notification(note::PAIRING_STATUS, 0xFF, p), Some(Notification::PairingSucceeded { slot: 3 }));
        p[1] = 0x01;
        assert_eq!(parse_notification(note::PAIRING_STATUS, 0xFF, p), Some(Notification::PairingError(1)));
        let ok = [0u8; 17];
        assert_eq!(parse_notification(note::DISCOVERY_STATUS, 0xFF, ok), None);
        assert_eq!(parse_notification(0x10, 0xFF, ok), None);
    }

    #[test]
    fn replies_are_matched_to_their_request() {
        let answer = [REPORT_SHORT, 0xFF, sub::GET_REGISTER, 0x02, 0x00, 0x02, 0x00];
        assert_eq!(match_reply(sub::GET_REGISTER, 0x02, &answer), Reply::Answer(vec![0, 2, 0]));
        assert_eq!(match_reply(sub::GET_REGISTER, 0x00, &answer), Reply::Other);
        let refused = [REPORT_SHORT, 0xFF, sub::ERROR, sub::GET_REGISTER, 0x02, 0x07, 0];
        assert_eq!(match_reply(sub::GET_REGISTER, 0x02, &refused), Reply::Refused(0x07));
        let note = [REPORT_SHORT, 0x01, 0x41, 0x04, 0x61, 0x0A, 0x40];
        assert_eq!(match_reply(sub::GET_REGISTER, 0x02, &note), Reply::Other);
    }

    #[test]
    fn pairing_info_and_names() {
        // Unifying: wireless id 400a big-endian at 3..5, kind 2 (mouse) at 7.
        let info = [0x20, 0x08, 0x08, 0x40, 0x0A, 0x04, 0x02, 0x02, 0x07, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(parse_pairing_info(Family::Unifying, &info), Some((0x400A, 2)));
        let bolt = [0x51, 0x42, 0x82, 0xB0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(parse_pairing_info(Family::Bolt, &bolt), Some((0xB082, 2)));
        assert_eq!(parse_pairing_info(Family::Unifying, &[0x20; 4]), None);
        assert_eq!(parse_pairing_info(Family::Unifying, &[0x20, 0, 0, 0, 0, 0, 0, 0]), None, "empty slot");
        let name = [0x40, 4, b'M', b'3', b'2', b'5', 0, 0];
        assert_eq!(parse_name(&name).as_deref(), Some("M325"));
        assert_eq!(parse_name(&[0x40, 200, b'A']).as_deref(), Some("A"), "a length past the end is cut");
        assert_eq!(parse_name(&[0x40, 0]), None);
    }

    /// A Nano or Unifying receiver that answers the pairing information of its slots: an M325 (wireless id 400a,
    /// a mouse) in slot 1, nothing elsewhere.
    struct PairingInfo {
        queue: Arc<Mutex<VecDeque<Vec<u8>>>>,
        written: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl Transport for PairingInfo {
        fn write(&self, data: &[u8]) -> Result<()> {
            self.written.lock().unwrap().push(data.to_vec());
            let mut q = self.queue.lock().unwrap();
            if data[2] == sub::GET_LONG_REGISTER && data[3] == register::RECEIVER_INFO && data[4] == 0x20 {
                let mut r = vec![REPORT_LONG, 0xFF, sub::GET_LONG_REGISTER, register::RECEIVER_INFO];
                r.extend_from_slice(&[0x20, 0x08, 0x08, 0x40, 0x0A, 0x04, 0x02, 0x02, 0x07, 0, 0, 0, 0, 0, 0, 0]);
                q.push_back(r);
            } else if data[2] == 0 && data[6] == 0x5A {
                let slot = data[1];
                if slot == 1 {
                    q.push_back(vec![REPORT_SHORT, slot, 0, data[3], 4, 5, 0x5A]);
                } else {
                    q.push_back(vec![REPORT_SHORT, slot, 0x8F, 0, data[3], 0x08, 0]);
                }
            } else {
                q.push_back(vec![REPORT_SHORT, 0xFF, sub::ERROR, data[2], data[3], 0x02, 0]);
            }
            Ok(())
        }

        fn read_timeout(&self, buf: &mut [u8], _millis: i32) -> Result<usize> {
            match self.queue.lock().unwrap().pop_front() {
                Some(r) => {
                    buf[..r.len()].copy_from_slice(&r);
                    Ok(r.len())
                }
                None => Ok(0),
            }
        }
    }

    #[test]
    fn a_slots_pairing_information_is_read_on_nano_and_unifying_receivers_only() {
        for receiver in [0xC52F, 0xC534, 0xC52B, 0xC532] {
            let r = PairingInfo { queue: Arc::default(), written: Arc::default() };
            let mut io = ReceiverIo::new(&r, None, None);
            assert_eq!(slot_pairing_info(&mut io, receiver, 1), Some((0x400A, 2)), "{receiver:04x}");
            assert_eq!(slot_pairing_info(&mut io, receiver, 2), None, "{receiver:04x}: refused");
            // Two reads, nothing else: a short request for long register 0xB5.
            let w = r.written.lock().unwrap();
            assert_eq!(w[0], vec![REPORT_SHORT, 0xFF, sub::GET_LONG_REGISTER, register::RECEIVER_INFO, 0x20, 0, 0]);
            assert_eq!(w.len(), 2);
            assert!(w.iter().all(|m| m[2] == sub::GET_LONG_REGISTER));
        }
        let r = PairingInfo { queue: Arc::default(), written: Arc::default() };
        let mut io = ReceiverIo::new(&r, None, None);
        assert_eq!(slot_pairing_info(&mut io, 0xC548, 1), None, "Bolt keeps it elsewhere");
        assert_eq!(slot_pairing_info(&mut io, 0xC539, 1), None, "LIGHTSPEED");
        assert_eq!(slot_pairing_info(&mut io, 0xC52F, 0), None);
        assert_eq!(slot_pairing_info(&mut io, 0xC52F, 7), None);
        assert!(r.written.lock().unwrap().is_empty());
    }

    #[test]
    fn receiver_inventory_sends_only_read_requests() {
        let r = PairingInfo { queue: Arc::default(), written: Arc::default() };
        let mut io = ReceiverIo::new(&r, None, None);
        let pairing = read_receiver(&mut io, 0xC52B).expect("a Unifying receiver");
        assert_eq!(pairing.slots.len(), 1);
        assert_eq!(pairing.slots[0].wireless_id, Some(0x400A));
        for request in r.written.lock().unwrap().iter() {
            assert_ne!(request[2], 0x80, "set register");
            assert_ne!(request[2], 0x82, "set long register");
            if request[2] == sub::GET_REGISTER || request[2] == sub::GET_LONG_REGISTER {
                assert!(
                    matches!(request[3], register::CONNECTIONS | register::RECEIVER_INFO),
                    "unexpected register {:#04x}",
                    request[3]
                );
            }
        }
    }

    #[test]
    fn families() {
        assert_eq!(Family::of(0xC52B), Some(Family::Unifying));
        assert_eq!(Family::of(0xC532), Some(Family::Unifying));
        assert_eq!(Family::of(0xC534), Some(Family::Nano));
        assert_eq!(Family::of(0xC52F), Some(Family::Nano));
        assert_eq!(Family::of(0xC548), Some(Family::Bolt));
        assert_eq!(Family::of(0xC539), None, "LIGHTSPEED receivers are only read through their paired mice");
        assert_eq!(Family::Nano.slots(0xC534), 2);
        assert_eq!(Family::Unifying.slots(0xC52B), 6);
    }
}
