// Portions of this file are ported from OpenLogi (https://github.com/AprilNEA/OpenLogi),
// crates/openlogi-device/src/pairing.rs, pairing/notification.rs and pairing/registers.rs:
// Copyright (c) 2026 AprilNEA, licensed under MIT OR Apache-2.0 (used here under MIT; see
// THIRD-PARTY-NOTICES.md). Adapted for PeriHub (fork build): synchronous, over PeriHub's `Transport`,
// with the session's state machine kept free of I/O so that it can be tested on its own.

//! Pairing and unpairing on Logitech Unifying, Nano and Logi Bolt receivers: the part of Logitech's Unifying
//! Software that this fork reimplements (no Logitech code or binary is used).
//!
//! Upstream PeriHub never sends a receiver's own HID++ 1.0 registers. This fork sends them only from the
//! **Receivers** page, only when the user asks, and only these:
//!
//! - register `0x00` (notification flags): read, then the "wireless" and "software present" bits set for the length
//!   of a pairing session and the value found put back at the end;
//! - register `0x02` (connections): read, for the number of paired devices;
//! - long register `0xB5` (receiver information): read, for the serial number, a slot's pairing information and its
//!   name (the detection also reads a slot's pairing information, see [`slot_pairing_info`]);
//! - register `0xB2` (Unifying and Nano receivers): open the pairing lock (`01`), close it (`02`), unpair a slot (`03`,
//!   Unifying only: Nano receivers do not unpair, a new pairing replaces the device of the same kind);
//! - Bolt: short register `0xC0` (discovery start `01` and stop `02`) and long register `0xC1` (pair `01`, cancel
//!   `02`, unpair `03`).
//!
//! The register layout and notifications are the ones OpenLogi documents (it checked them against Solaar and its own
//! receivers; facts only were taken from Solaar, which is GPL). Nothing here is tried on hardware by this fork yet:
//! the page says so.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::receiver::{self, Bus, Presence};
use super::{REPORT_LONG, REPORT_SHORT, Transport};
use crate::error::{Error, Result};

/// HID++ device index of the receiver itself.
pub const RECEIVER_INDEX: u8 = 0xFF;

/// HID++ 1.0 sub-ids (message types).
pub mod sub {
    pub const SET_REGISTER: u8 = 0x80;
    pub const GET_REGISTER: u8 = 0x81;
    pub const SET_LONG_REGISTER: u8 = 0x82;
    pub const GET_LONG_REGISTER: u8 = 0x83;
    pub const ERROR: u8 = 0x8F;
}

/// Receiver registers this module may use, and nothing else.
pub mod register {
    pub const NOTIFICATIONS: u8 = 0x00;
    pub const CONNECTIONS: u8 = 0x02;
    /// Unifying and Nano: pairing lock and unpair.
    pub const UNIFYING_PAIRING: u8 = 0xB2;
    pub const RECEIVER_INFO: u8 = 0xB5;
    /// Bolt: discovery start/stop (short register).
    pub const BOLT_DISCOVERY: u8 = 0xC0;
    /// Bolt: pair / cancel / unpair (long register).
    pub const BOLT_PAIRING: u8 = 0xC1;
}

/// Every register write this module can send, as (register, first byte), besides the notification flags (register
/// 0x00, whose bytes are the flags found with two bits added): for the allow-list test.
pub const WRITES: &[(u8, u8)] = &[
    (register::UNIFYING_PAIRING, 0x01),
    (register::UNIFYING_PAIRING, 0x02),
    (register::UNIFYING_PAIRING, 0x03),
    (register::BOLT_DISCOVERY, DISCOVERY_SECONDS),
    (register::BOLT_PAIRING, 0x01),
    (register::BOLT_PAIRING, 0x02),
    (register::BOLT_PAIRING, 0x03),
];

/// Notification flags (register 0x00, three bytes, big-endian).
pub const FLAG_WIRELESS: u32 = 0x00_0100;
pub const FLAG_SOFTWARE_PRESENT: u32 = 0x00_0800;

/// Notification sub-ids a receiver sends during pairing.
pub mod note {
    pub const DEVICE_CONNECTION: u8 = 0x41;
    pub const UNIFYING_LOCK: u8 = 0x4A;
    pub const PASSKEY_REQUEST: u8 = 0x4D;
    pub const DEVICE_DISCOVERY: u8 = 0x4F;
    pub const DISCOVERY_STATUS: u8 = 0x53;
    pub const PAIRING_STATUS: u8 = 0x54;
}

/// How long the lock or the discovery stays open on the receiver, in seconds.
pub const DISCOVERY_SECONDS: u8 = 30;
/// Overall limit of a session, so that a receiver that stops answering cannot hold it forever.
pub const SESSION_TIMEOUT: Duration = Duration::from_secs(90);
/// How long a Unifying receiver has, after taking the lock-open write, to say the lock is open (`0x4A`).
pub const LOCK_CONFIRMATION_TIMEOUT: Duration = Duration::from_secs(2);
const REPLY_TIMEOUT: Duration = Duration::from_millis(1000);

/// The three ways receivers pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    /// Unifying (`c52b`, `c532`): a lock is opened, the next device turned on links by itself; slots can be unpaired.
    Unifying,
    /// Nano receivers that speak HID++ (`c534`, `c52f`): the same lock; no unpairing, a new device replaces the one of
    /// the same kind.
    Nano,
    /// Logi Bolt (`c548`): discovery, the user picks a device, then a passkey.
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

    pub fn can_unpair(self) -> bool {
        !matches!(self, Self::Nano)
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

/// Why a session or a register request failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "code", rename_all = "snake_case")]
pub enum PairingError {
    /// The receiver refused the register with this HID++ 1.0 error code.
    Register(u8),
    /// Every slot is taken (HID++ 1.0 error 0x07, "too many devices").
    ReceiverFull,
    /// The lock or discovery closed without a device pairing.
    Timeout,
    /// The receiver did not confirm that the lock is open.
    LockNotOpened,
    /// The receiver or the device reported this pairing error.
    Device(u8),
    /// A passkey notification that does not hold digits.
    MalformedPasskey,
    /// A command that does not apply to this receiver (a device pick on a Unifying receiver, an unpair on a Nano one).
    Unsupported,
    Cancelled,
    /// Writing to or reading from the receiver failed.
    Io(String),
}

impl std::fmt::Display for PairingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Register(code) => write!(f, "the receiver refused the request (HID++ 1.0 error {code:#04x})"),
            Self::ReceiverFull => write!(f, "every slot of the receiver is taken: unpair a device first"),
            Self::Timeout => write!(f, "no device paired before the receiver closed the pairing window"),
            Self::LockNotOpened => write!(f, "the receiver did not open the pairing lock"),
            Self::Device(code) => write!(f, "pairing failed (error {code:#04x})"),
            Self::MalformedPasskey => write!(f, "the receiver sent a passkey that is not a number"),
            Self::Unsupported => write!(f, "this receiver does not do that"),
            Self::Cancelled => write!(f, "pairing was cancelled"),
            Self::Io(text) => write!(f, "{text}"),
        }
    }
}

impl From<Error> for PairingError {
    fn from(e: Error) -> Self {
        Self::Io(e.to_string())
    }
}

fn register_error(code: u8) -> PairingError {
    if code == 0x07 { PairingError::ReceiverFull } else { PairingError::Register(code) }
}

// ----- messages -----

/// A short register request: `[10, ff, sub_id, register, p0, p1, p2]`.
pub fn short_request(sub_id: u8, register: u8, params: [u8; 3]) -> [u8; 7] {
    [REPORT_SHORT, RECEIVER_INDEX, sub_id, register, params[0], params[1], params[2]]
}

/// A long register write: `[11, ff, 82, register, 16 bytes]`.
pub fn long_write(register: u8, params: [u8; 16]) -> [u8; 20] {
    let mut m = [0u8; 20];
    m[..4].copy_from_slice(&[REPORT_LONG, RECEIVER_INDEX, sub::SET_LONG_REGISTER, register]);
    m[4..].copy_from_slice(&params);
    m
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

/// Parses a notification (`payload` as [`decode`] gives it). `None` for anything pairing does not use.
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

// ----- the session, without I/O -----

/// A device Bolt discovery found nearby.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovered {
    pub address: [u8; 6],
    pub authentication: u8,
    /// 1 keyboard, 2 mouse, … (the receiver's device-kind nibble).
    pub kind: u8,
    pub name: String,
}

impl Discovered {
    /// Keyboards authenticate with 20 bits of passkey, everything else 10.
    fn entropy(&self) -> u8 {
        if self.kind == 1 { 20 } else { 10 }
    }
}

/// What the page shows while a session runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PairingEvent {
    /// The lock (Unifying, Nano) or discovery (Bolt) is open.
    Searching,
    /// Bolt: a device to pick.
    Found {
        device: Discovered,
    },
    /// Bolt: type these digits on the keyboard and press Enter, or click this sequence with the mouse.
    Passkey {
        digits: String,
        clicks: Option<Vec<String>>,
    },
    Paired {
        slot: u8,
        wireless_id: Option<u16>,
    },
    Failed {
        error: PairingError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    BoltDiscovery,
    BoltPairing {
        authentication: u8,
    },
    /// The lock-open write was taken; waiting for the receiver to confirm it with `0x4A`.
    UnifyingOpening,
    UnifyingPairing,
}

/// A register write the session asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    Short { register: u8, params: [u8; 3] },
    Long { register: u8, params: [u8; 16] },
}

/// A pairing session as a state machine: it says what to write, and turns notifications into events.
#[derive(Debug)]
pub struct Session {
    pub state: State,
    partial: Vec<(u16, Partial)>,
}

#[derive(Debug, Default)]
struct Partial {
    kind: Option<u8>,
    address: Option<[u8; 6]>,
    authentication: Option<u8>,
    name: Option<String>,
    emitted: bool,
}

impl Partial {
    fn build(&mut self) -> Option<Discovered> {
        if self.emitted {
            return None;
        }
        let d = Discovered {
            kind: self.kind? & 0x0F,
            address: self.address?,
            authentication: self.authentication?,
            name: self.name.clone()?,
        };
        self.emitted = true;
        Some(d)
    }
}

/// What a notification did to the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Nothing,
    Event(PairingEvent),
    /// The session is over (paired or failed): the event says how.
    Done(PairingEvent),
}

/// A Bolt passkey as the 10 left/right clicks a mouse enters, most significant bit first.
pub fn passkey_clicks(value: u32) -> Vec<String> {
    (0..10).rev().map(|bit| if value & (1 << bit) != 0 { "right" } else { "left" }.to_string()).collect()
}

impl Session {
    pub fn new(family: Family) -> Self {
        let state = match family {
            Family::Bolt => State::BoltDiscovery,
            Family::Unifying | Family::Nano => State::UnifyingOpening,
        };
        Self { state, partial: Vec::new() }
    }

    /// The write that opens the lock or the discovery.
    pub fn open(&self) -> Write {
        match self.state {
            State::BoltDiscovery => {
                Write::Short { register: register::BOLT_DISCOVERY, params: [DISCOVERY_SECONDS, 0x01, 0x00] }
            }
            _ => Write::Short { register: register::UNIFYING_PAIRING, params: [0x01, 0x00, DISCOVERY_SECONDS] },
        }
    }

    /// Whether the session waits for the receiver to confirm the lock.
    pub fn awaiting_lock(&self) -> bool {
        self.state == State::UnifyingOpening
    }

    /// The write that ends the session early, for the state it is in.
    pub fn cancel(&self) -> Write {
        match self.state {
            State::BoltDiscovery => {
                Write::Short { register: register::BOLT_DISCOVERY, params: [DISCOVERY_SECONDS, 0x02, 0x00] }
            }
            State::BoltPairing { .. } => {
                let mut p = [0u8; 16];
                p[0] = 0x02;
                Write::Long { register: register::BOLT_PAIRING, params: p }
            }
            State::UnifyingOpening | State::UnifyingPairing => {
                Write::Short { register: register::UNIFYING_PAIRING, params: [0x02, 0x00, 0x00] }
            }
        }
    }

    /// Bolt: the user picked this device. Returns the pair write.
    pub fn select(&mut self, device: &Discovered) -> std::result::Result<Write, PairingError> {
        match self.state {
            State::BoltDiscovery | State::BoltPairing { .. } => {
                self.state = State::BoltPairing { authentication: device.authentication };
                let mut p = [0u8; 16];
                p[0] = 0x01; // pair
                p[1] = 0x00; // first free slot
                p[2..8].copy_from_slice(&device.address);
                p[8] = device.authentication;
                p[9] = device.entropy();
                Ok(Write::Long { register: register::BOLT_PAIRING, params: p })
            }
            _ => Err(PairingError::Unsupported),
        }
    }

    pub fn on_notification(&mut self, n: Notification) -> Step {
        match n {
            Notification::DiscoveryInfo { counter, kind, address, authentication } => {
                if self.state != State::BoltDiscovery {
                    return Step::Nothing;
                }
                let e = self.entry(counter);
                e.kind = Some(kind);
                e.address = Some(address);
                e.authentication = Some(authentication);
                e.build().map_or(Step::Nothing, |device| Step::Event(PairingEvent::Found { device }))
            }
            Notification::DiscoveryName { counter, name } => {
                if self.state != State::BoltDiscovery {
                    return Step::Nothing;
                }
                let e = self.entry(counter);
                e.name = Some(name);
                e.build().map_or(Step::Nothing, |device| Step::Event(PairingEvent::Found { device }))
            }
            Notification::Passkey { digits, value } => {
                let clicks = match self.state {
                    State::BoltPairing { authentication } if authentication & 0x01 != 0 => None,
                    _ => Some(passkey_clicks(value)),
                };
                Step::Event(PairingEvent::Passkey { digits, clicks })
            }
            Notification::MalformedPasskey => {
                Step::Done(PairingEvent::Failed { error: PairingError::MalformedPasskey })
            }
            Notification::PairingSucceeded { slot } => Step::Done(PairingEvent::Paired { slot, wireless_id: None }),
            Notification::PairingError(code) => Step::Done(PairingEvent::Failed { error: PairingError::Device(code) }),
            Notification::Connected { slot, established, wireless_id, .. } => {
                if self.state == State::UnifyingPairing && established {
                    Step::Done(PairingEvent::Paired { slot, wireless_id: Some(wireless_id) })
                } else {
                    Step::Nothing
                }
            }
            Notification::UnifyingLock { open, error } => {
                if error != 0 {
                    return Step::Done(PairingEvent::Failed { error: PairingError::Device(error) });
                }
                match (open, &self.state) {
                    (true, State::UnifyingOpening) => {
                        self.state = State::UnifyingPairing;
                        Step::Event(PairingEvent::Searching)
                    }
                    (true, _) => Step::Nothing,
                    (false, State::UnifyingOpening) => {
                        Step::Done(PairingEvent::Failed { error: PairingError::LockNotOpened })
                    }
                    (false, _) => Step::Done(PairingEvent::Failed { error: PairingError::Timeout }),
                }
            }
        }
    }

    fn entry(&mut self, counter: u16) -> &mut Partial {
        let i = match self.partial.iter().position(|(c, _)| *c == counter) {
            Some(i) => i,
            None => {
                self.partial.push((counter, Partial::default()));
                self.partial.len() - 1
            }
        };
        &mut self.partial[i].1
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

    /// Sends `report` and waits for the answer to (`sub_id`, `register`).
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
                Reply::Refused(code) => return Err(register_error(code)),
                Reply::Other => self.notifications.push_back(r),
            }
        }
    }

    pub fn read_register(&mut self, register: u8) -> std::result::Result<[u8; 3], PairingError> {
        let a = self.request(&short_request(sub::GET_REGISTER, register, [0; 3]), sub::GET_REGISTER, register)?;
        Ok([a.first().copied().unwrap_or(0), a.get(1).copied().unwrap_or(0), a.get(2).copied().unwrap_or(0)])
    }

    pub fn write(&mut self, w: &Write) -> std::result::Result<(), PairingError> {
        match *w {
            Write::Short { register, params } => {
                self.request(&short_request(sub::SET_REGISTER, register, params), sub::SET_REGISTER, register)?;
            }
            Write::Long { register, params } => {
                self.request(&long_write(register, params), sub::SET_LONG_REGISTER, register)?;
            }
        }
        Ok(())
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

    pub fn notification_flags(&mut self) -> std::result::Result<u32, PairingError> {
        let r = self.read_register(register::NOTIFICATIONS)?;
        Ok(u32::from_be_bytes([0, r[0], r[1], r[2]]))
    }

    pub fn set_notification_flags(&mut self, flags: u32) -> std::result::Result<(), PairingError> {
        let b = flags.to_be_bytes();
        self.write(&Write::Short { register: register::NOTIFICATIONS, params: [b[1], b[2], b[3]] })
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
    /// The name the receiver keeps for it (Unifying), or that the fork's device table gives its wireless id.
    pub name: Option<String>,
}

/// What the Receivers page shows of one receiver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReceiverPairing {
    pub product_id: u16,
    pub name: &'static str,
    pub family: Family,
    pub can_unpair: bool,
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
        can_unpair: family.can_unpair(),
        slot_count,
        serial,
        paired,
        slots,
        errors,
    })
}

/// Unpairs `slot`. Nano receivers cannot.
pub fn unpair(io: &mut ReceiverIo<'_>, family: Family, slot: u8) -> std::result::Result<(), PairingError> {
    if !(1..=6).contains(&slot) {
        return Err(PairingError::Unsupported);
    }
    match family {
        Family::Nano => Err(PairingError::Unsupported),
        Family::Unifying => {
            io.write(&Write::Short { register: register::UNIFYING_PAIRING, params: [0x03, slot, 0x00] })
        }
        Family::Bolt => {
            let mut p = [0u8; 16];
            p[0] = 0x03;
            p[1] = slot;
            io.write(&Write::Long { register: register::BOLT_PAIRING, params: p })
        }
    }
}

/// What the page sends into a running session.
pub enum Command {
    /// Bolt: pair the device found.
    Pair(Discovered),
    Cancel,
}

/// Runs a pairing session to its end, calling `event` for each step. The notification flags found are put back at
/// the end, and on any failure the lock or discovery is closed.
pub fn run(
    io: &mut ReceiverIo<'_>,
    family: Family,
    commands: &mpsc::Receiver<Command>,
    cancel: &AtomicBool,
    event: &mut dyn FnMut(PairingEvent),
) -> std::result::Result<(), PairingError> {
    let original = io.notification_flags()?;
    let mut session = Session::new(family);
    let result = drive(io, &mut session, original, commands, cancel, event);
    if result.is_err() {
        let _ = io.write(&session.cancel());
    }
    let _ = io.set_notification_flags(original);
    if let Err(ref e) = result {
        event(PairingEvent::Failed { error: e.clone() });
    }
    result
}

fn drive(
    io: &mut ReceiverIo<'_>,
    session: &mut Session,
    original: u32,
    commands: &mpsc::Receiver<Command>,
    cancel: &AtomicBool,
    event: &mut dyn FnMut(PairingEvent),
) -> std::result::Result<(), PairingError> {
    io.set_notification_flags(original | FLAG_WIRELESS | FLAG_SOFTWARE_PRESENT)?;
    io.write(&session.open())?;
    if !session.awaiting_lock() {
        event(PairingEvent::Searching);
    }
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(PairingError::Cancelled);
        }
        if start.elapsed() > SESSION_TIMEOUT {
            return Err(PairingError::Timeout);
        }
        if session.awaiting_lock() && start.elapsed() > LOCK_CONFIRMATION_TIMEOUT {
            return Err(PairingError::LockNotOpened);
        }
        match commands.try_recv() {
            Ok(Command::Pair(device)) => {
                let w = session.select(&device)?;
                io.write(&w)?;
            }
            Ok(Command::Cancel) => return Err(PairingError::Cancelled),
            Err(_) => {}
        }
        let report = match io.notifications.pop_front() {
            Some(r) => r,
            None => match io.read_one(Duration::from_millis(100))? {
                Some(r) => r,
                None => continue,
            },
        };
        let Some((index, sub_id, payload)) = decode(&report) else { continue };
        let Some(n) = parse_notification(sub_id, index, payload) else { continue };
        match session.on_notification(n) {
            Step::Nothing => {}
            Step::Event(e) => event(e),
            Step::Done(PairingEvent::Failed { error }) => return Err(error),
            Step::Done(e) => {
                event(e);
                return Ok(());
            }
        }
    }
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

/// Opens every connected receiver that pairs (Unifying, Nano, Bolt), or the one with `product_id`. Receivers the
/// system refuses to open (on Linux, without the optional rule) are left out, with the reason in the second list.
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
    fn parses_discovery_frames_and_builds_one_device() {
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
        let mut s = Session::new(Family::Bolt);
        let a = parse_notification(note::DEVICE_DISCOVERY, 0xFF, info).unwrap();
        assert_eq!(s.on_notification(a.clone()), Step::Nothing, "no name yet");
        let b = parse_notification(note::DEVICE_DISCOVERY, 0xFF, name).unwrap();
        let Step::Event(PairingEvent::Found { device }) = s.on_notification(b.clone()) else { panic!() };
        assert_eq!(device.name, "MX Ky");
        assert_eq!(device.kind, 2);
        assert_eq!(s.on_notification(b), Step::Nothing, "a device is shown once");
    }

    #[test]
    fn a_bolt_pick_writes_pair_with_address_and_entropy() {
        let mut s = Session::new(Family::Bolt);
        let d = Discovered { address: [1, 2, 3, 4, 5, 6], authentication: 1, kind: 1, name: "K".into() };
        let Write::Long { register, params } = s.select(&d).unwrap() else { panic!() };
        assert_eq!(register, register::BOLT_PAIRING);
        assert_eq!(&params[..10], &[1, 0, 1, 2, 3, 4, 5, 6, 1, 20]);
        assert_eq!(s.state, State::BoltPairing { authentication: 1 });
        assert_eq!(
            s.cancel(),
            Write::Long {
                register: register::BOLT_PAIRING,
                params: {
                    let mut p = [0; 16];
                    p[0] = 2;
                    p
                }
            }
        );
    }

    #[test]
    fn a_unifying_session_cannot_pick_a_device() {
        let mut s = Session::new(Family::Unifying);
        let d = Discovered { address: [0; 6], authentication: 0, kind: 2, name: String::new() };
        assert_eq!(s.select(&d), Err(PairingError::Unsupported));
    }

    #[test]
    fn unifying_lock_states() {
        let mut s = Session::new(Family::Unifying);
        assert_eq!(s.open(), Write::Short { register: 0xB2, params: [1, 0, DISCOVERY_SECONDS] });
        assert!(s.awaiting_lock());
        // A connection before the lock is confirmed does not count.
        let c = Notification::Connected { slot: 2, established: true, wireless_id: 0x400A, kind: 2 };
        assert_eq!(s.on_notification(c.clone()), Step::Nothing);
        assert_eq!(
            s.on_notification(Notification::UnifyingLock { open: true, error: 0 }),
            Step::Event(PairingEvent::Searching)
        );
        assert_eq!(s.on_notification(Notification::UnifyingLock { open: true, error: 0 }), Step::Nothing);
        let offline = Notification::Connected { slot: 2, established: false, wireless_id: 0x400A, kind: 2 };
        assert_eq!(s.on_notification(offline), Step::Nothing);
        assert_eq!(s.on_notification(c), Step::Done(PairingEvent::Paired { slot: 2, wireless_id: Some(0x400A) }));
    }

    #[test]
    fn unifying_lock_closing_or_failing() {
        let mut s = Session::new(Family::Nano);
        assert_eq!(
            s.on_notification(Notification::UnifyingLock { open: false, error: 0 }),
            Step::Done(PairingEvent::Failed { error: PairingError::LockNotOpened })
        );
        let mut s = Session::new(Family::Unifying);
        s.on_notification(Notification::UnifyingLock { open: true, error: 0 });
        assert_eq!(
            s.on_notification(Notification::UnifyingLock { open: false, error: 0 }),
            Step::Done(PairingEvent::Failed { error: PairingError::Timeout })
        );
        let mut s = Session::new(Family::Unifying);
        assert_eq!(
            s.on_notification(Notification::UnifyingLock { open: true, error: 3 }),
            Step::Done(PairingEvent::Failed { error: PairingError::Device(3) })
        );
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
        let clicks = passkey_clicks(0b10_0000_0001);
        assert_eq!(clicks.len(), 10);
        assert_eq!((clicks[0].as_str(), clicks[1].as_str(), clicks[9].as_str()), ("right", "left", "right"));
        // A mouse gets clicks, a keyboard (authentication bit 0) the digits only.
        let mut s = Session::new(Family::Bolt);
        let Step::Event(PairingEvent::Passkey { clicks, .. }) =
            s.on_notification(Notification::Passkey { digits: "1".into(), value: 1 })
        else {
            panic!()
        };
        assert!(clicks.is_some());
        s.state = State::BoltPairing { authentication: 1 };
        let Step::Event(PairingEvent::Passkey { clicks, .. }) =
            s.on_notification(Notification::Passkey { digits: "1".into(), value: 1 })
        else {
            panic!()
        };
        assert!(clicks.is_none());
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
        let refused = [REPORT_SHORT, 0xFF, sub::ERROR, sub::SET_REGISTER, 0xB2, 0x07, 0];
        assert_eq!(match_reply(sub::SET_REGISTER, 0xB2, &refused), Reply::Refused(0x07));
        assert_eq!(register_error(0x07), PairingError::ReceiverFull);
        assert_eq!(register_error(0x03), PairingError::Register(0x03));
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
    fn families() {
        assert_eq!(Family::of(0xC52B), Some(Family::Unifying));
        assert_eq!(Family::of(0xC532), Some(Family::Unifying));
        assert_eq!(Family::of(0xC534), Some(Family::Nano));
        assert_eq!(Family::of(0xC52F), Some(Family::Nano));
        assert_eq!(Family::of(0xC548), Some(Family::Bolt));
        assert_eq!(Family::of(0xC539), None, "LIGHTSPEED receivers are not paired from PeriHub");
        assert!(!Family::Nano.can_unpair());
        assert_eq!(Family::Nano.slots(0xC534), 2);
        assert_eq!(Family::Unifying.slots(0xC52B), 6);
    }

    /// A fake receiver: answers register requests, records writes, and can send notifications.
    struct Fake {
        written: Arc<Mutex<Vec<Vec<u8>>>>,
        queue: Arc<Mutex<VecDeque<Vec<u8>>>>,
        flags: Arc<Mutex<[u8; 3]>>,
        /// Notifications to send after the lock-open write.
        on_open: Vec<Vec<u8>>,
        refuse_unpair: bool,
    }

    impl Transport for Fake {
        fn write(&self, data: &[u8]) -> Result<()> {
            self.written.lock().unwrap().push(data.to_vec());
            let mut q = self.queue.lock().unwrap();
            let (s, r) = (data[2], data[3]);
            match (s, r) {
                (sub::GET_REGISTER, register::NOTIFICATIONS) => {
                    let f = *self.flags.lock().unwrap();
                    q.push_back(vec![REPORT_SHORT, 0xFF, s, r, f[0], f[1], f[2]]);
                }
                (sub::SET_REGISTER, register::NOTIFICATIONS) => {
                    *self.flags.lock().unwrap() = [data[4], data[5], data[6]];
                    q.push_back(vec![REPORT_SHORT, 0xFF, s, r, 0, 0, 0]);
                }
                (sub::SET_REGISTER, register::UNIFYING_PAIRING) if data[4] == 0x03 && self.refuse_unpair => {
                    q.push_back(vec![REPORT_SHORT, 0xFF, sub::ERROR, s, r, 0x02, 0]);
                }
                (sub::SET_REGISTER, register::UNIFYING_PAIRING) => {
                    // A notification that beats the answer is kept for the session.
                    if data[4] == 0x01 {
                        q.extend(self.on_open.iter().cloned());
                    }
                    q.push_back(vec![REPORT_SHORT, 0xFF, s, r, 0, 0, 0]);
                }
                _ => q.push_back(vec![REPORT_SHORT, 0xFF, sub::ERROR, s, r, 0x02, 0]),
            }
            Ok(())
        }

        fn read_timeout(&self, buf: &mut [u8], _millis: i32) -> Result<usize> {
            match self.queue.lock().unwrap().pop_front() {
                Some(r) => {
                    buf[..r.len()].copy_from_slice(&r);
                    Ok(r.len())
                }
                None => {
                    std::thread::sleep(Duration::from_millis(1));
                    Ok(0)
                }
            }
        }
    }

    fn fake(on_open: Vec<Vec<u8>>) -> Fake {
        Fake {
            written: Arc::default(),
            queue: Arc::default(),
            flags: Arc::new(Mutex::new([0x10, 0x01, 0x00])),
            on_open,
            refuse_unpair: false,
        }
    }

    #[test]
    fn a_unifying_session_pairs_and_puts_the_flags_back() {
        let lock = vec![REPORT_SHORT, 0xFF, note::UNIFYING_LOCK, 0x01, 0, 0, 0];
        let linked = vec![REPORT_SHORT, 0x03, note::DEVICE_CONNECTION, 0x04, 0x02, 0x0A, 0x40];
        let f = fake(vec![lock, linked]);
        let mut io = ReceiverIo::new(&f, None, None);
        let (_tx, rx) = mpsc::channel();
        let mut events = Vec::new();
        run(&mut io, Family::Unifying, &rx, &AtomicBool::new(false), &mut |e| events.push(e)).unwrap();
        assert_eq!(events, [PairingEvent::Searching, PairingEvent::Paired { slot: 3, wireless_id: Some(0x400A) }]);
        assert_eq!(*f.flags.lock().unwrap(), [0x10, 0x01, 0x00], "flags restored");
        let w = f.written.lock().unwrap();
        assert_eq!(w[1], vec![REPORT_SHORT, 0xFF, 0x80, 0x00, 0x10, 0x09, 0x00], "wireless and software present added");
        assert_eq!(w[2], vec![REPORT_SHORT, 0xFF, 0x80, 0xB2, 0x01, 0x00, DISCOVERY_SECONDS]);
        // Only allowed writes were sent.
        for m in w.iter().filter(|m| {
            (m[2] == sub::SET_REGISTER || m[2] == sub::SET_LONG_REGISTER) && m[3] != register::NOTIFICATIONS
        }) {
            assert!(WRITES.contains(&(m[3], m[4])), "{m:02x?}");
        }
    }

    #[test]
    fn a_lock_never_confirmed_is_closed_again() {
        let f = fake(vec![]);
        let mut io = ReceiverIo::new(&f, None, None);
        let (_tx, rx) = mpsc::channel();
        let mut events = Vec::new();
        let r = run(&mut io, Family::Unifying, &rx, &AtomicBool::new(false), &mut |e| events.push(e));
        assert_eq!(r, Err(PairingError::LockNotOpened));
        let w = f.written.lock().unwrap();
        assert!(w.contains(&vec![REPORT_SHORT, 0xFF, 0x80, 0xB2, 0x02, 0, 0]), "lock closed");
        assert_eq!(events, [PairingEvent::Failed { error: PairingError::LockNotOpened }]);
    }

    #[test]
    fn cancel_ends_the_session() {
        let lock = vec![REPORT_SHORT, 0xFF, note::UNIFYING_LOCK, 0x01, 0, 0, 0];
        let f = fake(vec![lock]);
        let mut io = ReceiverIo::new(&f, None, None);
        let (tx, rx) = mpsc::channel();
        tx.send(Command::Cancel).unwrap();
        let r = run(&mut io, Family::Unifying, &rx, &AtomicBool::new(false), &mut |_| {});
        assert_eq!(r, Err(PairingError::Cancelled));
    }

    #[test]
    fn unpair_writes_the_slot_and_nano_receivers_refuse() {
        let f = fake(vec![]);
        let mut io = ReceiverIo::new(&f, None, None);
        unpair(&mut io, Family::Unifying, 2).unwrap();
        assert_eq!(f.written.lock().unwrap()[0], vec![REPORT_SHORT, 0xFF, 0x80, 0xB2, 0x03, 0x02, 0x00]);
        assert_eq!(unpair(&mut io, Family::Nano, 1), Err(PairingError::Unsupported));
        assert_eq!(unpair(&mut io, Family::Unifying, 7), Err(PairingError::Unsupported));
        let mut f = fake(vec![]);
        f.refuse_unpair = true;
        let mut io = ReceiverIo::new(&f, None, None);
        assert_eq!(unpair(&mut io, Family::Unifying, 1), Err(PairingError::Register(0x02)));
    }
}
