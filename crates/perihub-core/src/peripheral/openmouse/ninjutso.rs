//! Ninjutso mice: Sora V2 on the legacy protocol (`1915`, feature reports 5 and 4) and Sora V3
//! and TEN / TEN AIR on the current NinjaForce protocol (`093a`, feature report 6). Facts only,
//! written in PeriHub's own words in `docs/protocols/openmouse-drivers.md` (from OpenMouse
//! mouse-protocol, AGPL-3.0, clean-room: no code copied). No pairing commands.

use std::time::Duration;

use super::super::{Choice, Command, DpiLimits, Effect, Io, Reading, Settings};
use crate::error::{Error, Result};

const LIFT_OFF_OPTION: &str = "lift_off";
const LOD_THREE: &[(u8, &str)] = &[(0, "Low"), (1, "Medium"), (2, "High")];
const LOD_TWO: &[(u8, &str)] = &[(1, "Medium"), (2, "High")];
const POLLING_RATES: [u16; 4] = [1000, 2000, 4000, 8000];
const WAIT_FIRST: Duration = Duration::from_millis(30);
const WAIT_RETRY: Duration = Duration::from_millis(60);
const READ_ATTEMPTS: usize = 4;
const CONFIRM_ATTEMPTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Legacy,
    Current,
}

pub(super) struct Driver {
    kind: Kind,
    product_id: u16,
    state: Option<State>,
}

#[derive(Clone)]
enum State {
    Legacy(LegacyState),
    Current(CurrentState),
}

#[derive(Clone)]
struct LegacyState {
    compact: bool,
    high_rate: bool,
    lod_choices: &'static [(u8, &'static str)],
}

#[derive(Clone)]
struct CurrentState {
    profile: u8,
    direct: bool,
    stage_count: usize,
}

const fn command(prefix: &'static [u8], effect: Effect, name: &'static str) -> Command {
    Command { prefix, at: 0, effect, name }
}

impl Driver {
    pub(super) fn new(kind: Kind) -> Self {
        Self { kind, product_id: 0, state: None }
    }

    pub(super) fn identify(&mut self, product_id: u16) {
        self.product_id = product_id;
    }

    pub(super) fn commands(&self) -> Vec<Command> {
        match self.kind {
            Kind::Legacy => vec![
                command(&[0x05, 0x0d], Effect::Read, "read profile"),
                command(&[0x05, 0x09], Effect::Read, "read firmware"),
                command(&[0x05, 0x28], Effect::Read, "read paired mouse"),
                command(&[0x04, 0x26], Effect::Read, "read settings"),
                command(&[0x05, 0x05], Effect::Change, "set DPI stages"),
                command(&[0x05, 0x0a], Effect::Change, "set polling rate"),
                command(&[0x05, 0x0b], Effect::Change, "set lift-off distance"),
            ],
            Kind::Current => vec![
                command(&[0x06, 0x10], Effect::Read, "read profile"),
                command(&[0x06, 0x11], Effect::Read, "read battery charging"),
                command(&[0x06, 0x12], Effect::Read, "read battery level"),
                command(&[0x06, 0x15], Effect::Read, "read firmware"),
                command(&[0x06, 0x1c], Effect::Read, "read active DPI stage"),
                command(&[0x06, 0x1e], Effect::Read, "read DPI stage count"),
                command(&[0x06, 0x04], Effect::Read, "read DPI stage"),
                command(&[0x06, 0x06], Effect::Read, "read polling rate"),
                command(&[0x06, 0x08], Effect::Read, "read lift-off distance"),
                command(&[0x06, 0xa7], Effect::Read, "read paired mouse"),
                command(&[0x03, 0x1b], Effect::Change, "pause sensor before a DPI change"),
                command(&[0x03, 0x1c], Effect::Change, "resume sensor after a DPI change"),
                command(&[0x06, 0x03], Effect::Change, "set DPI stage"),
                command(&[0x06, 0x05], Effect::Change, "set polling rate"),
                command(&[0x06, 0x07], Effect::Change, "set lift-off distance"),
            ],
        }
    }

    pub(super) fn read(&mut self, io: &mut Io) -> Result<Reading> {
        match self.kind {
            Kind::Legacy => self.read_legacy(io),
            Kind::Current => self.read_current(io),
        }
    }

    pub(super) fn apply(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        let state = self
            .state
            .as_ref()
            .cloned()
            .ok_or_else(|| Error::Invalid("the Ninjutso mouse was not read first".into()))?;
        match (self.kind, state) {
            (Kind::Legacy, State::Legacy(state)) => apply_legacy(io, from, to, &state),
            (Kind::Current, State::Current(state)) => apply_current(io, from, to, &state),
            _ => Err(Error::Invalid("the Ninjutso mouse was read with another protocol".into())),
        }
    }

    fn read_legacy(&mut self, io: &mut Io) -> Result<Reading> {
        let product_id = self.product_id;
        let wireless = legacy_receiver(product_id);
        let high_rate = legacy_high_rate(product_id);
        let compact = high_rate;
        let effective = if wireless { legacy_paired_id(io)? } else { product_id };
        let lod_choices = if supports_low_lod(effective) { LOD_THREE } else { LOD_TWO };
        let settings = legacy_read_settings(io, compact)?;
        let data = &settings.data;
        if data.len() < 27 {
            return Err(Error::Protocol("short Ninjutso legacy settings".into()));
        }
        let stage_count = usize::from(data[11]).clamp(1, 4);
        let active = usize::from(data[20]).min(stage_count - 1);
        let mut stages = Vec::with_capacity(stage_count);
        for index in 0..stage_count {
            let at = 12 + index * 2;
            stages.push(legacy_decode_dpi(data[at], data[at + 1]));
        }
        let lod_raw = data[22];
        let lod = if lod_choices.iter().any(|(code, _)| *code == lod_raw) { lod_raw } else { 1 };
        let polling_hz = if high_rate { legacy_polling_rate(data[24]) } else { 1000 };
        let firmware = if wireless { legacy_firmware(io, 0).ok() } else { legacy_firmware(io, 4).ok() };
        let receiver_firmware = if wireless { legacy_firmware(io, 4).ok() } else { None };
        let mut reading =
            Reading { firmware, battery: Some((data[7].min(100), wireless && data[8] == 1)), ..Default::default() };
        if let Some(firmware) = receiver_firmware {
            reading.details.push(("Receiver firmware".into(), firmware));
        }
        reading.active_dpi = Some((active + 1) as u8);
        reading.settings.dpi_levels = stages;
        reading.settings.polling_hz = Some(polling_hz);
        reading.limits.dpi = Some(DpiLimits { min: 50, max: 30_000, step: 50 });
        reading.limits.polling_hz = if high_rate { POLLING_RATES.to_vec() } else { vec![1000] };
        add_lift_off(&mut reading, lod_choices, lod);
        self.state = Some(State::Legacy(LegacyState { compact, high_rate, lod_choices }));
        Ok(reading)
    }

    fn read_current(&mut self, io: &mut Io) -> Result<Reading> {
        let product_id = self.product_id;
        let wireless = current_receiver(product_id);
        let effective = if wireless {
            let value = current_required(io, 0xa7, 0, &[], READ_ATTEMPTS)?;
            if value.len() < 2 {
                return Err(Error::Protocol("short Ninjutso receiver reply".into()));
            }
            u16::from_le_bytes([value[0], value[1]])
        } else {
            product_id
        };
        let direct = matches!(effective, 0xe010 | 0xeb02);
        let profile_reply = current_required(io, 0x10, 0, &[], READ_ATTEMPTS)?;
        let profile = match profile_reply.first().copied() {
            Some(0) | None => 1,
            Some(profile) => profile,
        };
        let stage_reply = current_required(io, 0x1c, profile, &[], READ_ATTEMPTS)?;
        let raw_stage = stage_reply.first().copied().unwrap_or(0);
        let stage_count_reply = current_optional(io, 0x1e, profile, &[])?;
        let stage_count = stage_count_reply
            .as_ref()
            .and_then(|value| value.first().copied())
            .map_or(1, |count| usize::from(count.clamp(1, 4)));
        let stage = usize::from(raw_stage).min(stage_count - 1);
        let battery_reply = current_required(io, 0x12, profile, &[], READ_ATTEMPTS)?;
        let charging_reply = current_required(io, 0x11, profile, &[], READ_ATTEMPTS)?;
        let dpi_reply = current_required(io, 0x04, profile, &[stage as u8], READ_ATTEMPTS)?;
        let polling_reply = current_required(io, 0x06, profile, &[], READ_ATTEMPTS)?;
        let polling_hz = current_polling_rate(polling_reply.first().copied().unwrap_or(0)).unwrap_or(1000);
        let lod_reply = current_required(io, 0x08, profile, &[], READ_ATTEMPTS)?;
        let lod_raw = lod_reply.first().copied().unwrap_or(0);
        let lod = if lod_raw <= 2 { lod_raw } else { 1 };
        let mut stages = Vec::with_capacity(stage_count);
        for index in 0..stage_count {
            let value = if index == stage {
                dpi_reply.clone()
            } else {
                current_required(io, 0x04, profile, &[index as u8], READ_ATTEMPTS)?
            };
            stages.push(current_decode_dpi(&value, direct)?);
        }
        let battery = Some((
            battery_reply.first().copied().unwrap_or(0).min(100),
            charging_reply.first().copied().unwrap_or(0) != 0,
        ));
        let firmware = match current_optional(io, 0x15, 0, &[0])? {
            Some(value) => decode_current_firmware(&value),
            None => None,
        };
        let receiver_firmware = if wireless {
            match current_optional(io, 0x15, 0, &[1])? {
                Some(value) => decode_current_firmware(&value),
                None => None,
            }
        } else {
            None
        };
        let mut reading = Reading { firmware, battery, ..Default::default() };
        if let Some(firmware) = receiver_firmware {
            reading.details.push(("Receiver firmware".into(), firmware));
        }
        reading.active_dpi = Some((stage + 1) as u8);
        reading.settings.dpi_levels = stages;
        reading.settings.polling_hz = Some(polling_hz);
        reading.limits.dpi = Some(if direct {
            DpiLimits { min: 1, max: 45_000, step: 1 }
        } else {
            DpiLimits { min: 50, max: 30_000, step: 50 }
        });
        reading.limits.polling_hz = POLLING_RATES.to_vec();
        add_lift_off(&mut reading, LOD_THREE, lod);
        self.state = Some(State::Current(CurrentState { profile, direct, stage_count }));
        Ok(reading)
    }
}

fn add_lift_off(reading: &mut Reading, choices: &[(u8, &'static str)], current: u8) {
    if !choices.iter().any(|(code, _)| *code == current) {
        return;
    }
    reading.settings.options.insert(LIFT_OFF_OPTION.into(), u16::from(current));
    reading.limits.options.push(Choice {
        id: LIFT_OFF_OPTION,
        label: "Lift-off distance",
        values: choices.iter().map(|(code, label)| (u16::from(*code), (*label).to_string())).collect(),
    });
}

fn legacy_receiver(product_id: u16) -> bool {
    matches!(product_id, 0xae1c | 0xae8c | 0xae8a)
}

fn legacy_high_rate(product_id: u16) -> bool {
    matches!(product_id, 0xae8c | 0xae8a)
}

fn supports_low_lod(effective: u16) -> bool {
    matches!(effective, 0xae14..=0xae16)
}

fn legacy_report(command: u8, profile: u8, value: Option<u8>) -> [u8; 32] {
    let mut report = [0u8; 32];
    report[0] = 5;
    report[1] = command;
    report[4] = 1;
    report[6] = profile;
    report[7] = 22;
    if let Some(value) = value {
        report[9] = value;
    }
    report
}

fn legacy_paired_report() -> [u8; 32] {
    let mut report = [0u8; 32];
    report[0] = 5;
    report[1] = 40;
    report[4] = 1;
    report[7] = 2;
    report
}

fn legacy_firmware_report(selector: u8) -> [u8; 32] {
    let mut report = legacy_report(9, 0, None);
    report[7] = selector;
    report
}

fn normalize_legacy(bytes: &[u8], report_id: u8, command: u8) -> Result<Vec<u8>> {
    let full = if bytes.first().copied() != Some(report_id) && bytes.first().copied() == Some(command) {
        let mut padded = Vec::with_capacity(bytes.len() + 1);
        padded.push(report_id);
        padded.extend_from_slice(bytes);
        padded
    } else {
        bytes.to_vec()
    };
    if full.first().copied() != Some(report_id) || full.get(1).copied() != Some(command) {
        return Err(Error::Protocol("unexpected Ninjutso feature report".into()));
    }
    Ok(full)
}

fn legacy_exchange(io: &mut Io, report_id: u8, command: u8, length: usize) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; length];
    let n = io.read_numbered(report_id, &mut buf)?;
    let bytes = &buf[..n.min(buf.len())];
    normalize_legacy(bytes, report_id, command)
}

fn legacy_send(io: &mut Io, report: &[u8], wait_ms: u64, report_id: u8, command: u8, length: usize) -> Result<Vec<u8>> {
    io.send_numbered(report)?;
    std::thread::sleep(Duration::from_millis(wait_ms));
    legacy_exchange(io, report_id, command, length)
}

struct LegacySettings {
    profile: u8,
    data: Vec<u8>,
}

fn legacy_read_settings(io: &mut Io, compact: bool) -> Result<LegacySettings> {
    let mut profile = 0u8;
    for attempt in 0..2 {
        let reply = legacy_send(io, &legacy_report(13, 0, None), 15, 5, 13, 32)?;
        if reply.len() < 10 {
            return Err(Error::Protocol("short Ninjutso legacy profile reply".into()));
        }
        profile = reply[9];
        if profile != 0 || attempt == 1 {
            break;
        }
    }
    let payload_len = if compact { 73 } else { 703 };
    let mut request = vec![0u8; payload_len + 1];
    request[0] = 4;
    request[1] = 38;
    request[4] = 1;
    request[6] = profile;
    let reply = legacy_send(io, &request, 90, 4, 38, payload_len + 1)?;
    let expected_len = if compact { 74 } else { 704 };
    if reply.len() < expected_len {
        return Err(Error::Protocol("short Ninjutso legacy settings reply".into()));
    }
    let (sum_end, checksum_at) = if compact { (71, 72) } else { (701, 702) };
    let sum: u32 = reply[..sum_end].iter().map(|byte| u32::from(*byte)).sum();
    let expected = u32::from(u16::from_le_bytes([reply[checksum_at], reply[checksum_at + 1]]));
    if sum != expected {
        return Err(Error::Protocol("the Ninjutso settings checksum did not match".into()));
    }
    Ok(LegacySettings { profile, data: reply[9..].to_vec() })
}

fn legacy_paired_id(io: &mut Io) -> Result<u16> {
    let reply = legacy_send(io, &legacy_paired_report(), 5, 5, 40, 32)?;
    if reply.len() < 11 {
        return Err(Error::Protocol("short Ninjutso receiver reply".into()));
    }
    Ok(u16::from_le_bytes([reply[9], reply[10]]))
}

fn legacy_firmware(io: &mut Io, selector: u8) -> Result<String> {
    let reply = legacy_send(io, &legacy_firmware_report(selector), 15, 5, 9, 32)?;
    if reply.len() < 13 {
        return Err(Error::Protocol("short Ninjutso firmware reply".into()));
    }
    Ok(format!("{:02X}{:02X}{:02X}{:02X}", reply[12], reply[11], reply[10], reply[9]))
}

fn legacy_polling_rate(code: u8) -> u16 {
    POLLING_RATES.get(usize::from(code)).copied().unwrap_or(1000)
}

fn legacy_polling_code(rate: u16) -> Option<u8> {
    Some(match rate {
        1000 => 0,
        2000 => 1,
        4000 => 2,
        8000 => 3,
        _ => return None,
    })
}

fn legacy_decode_dpi(low: u8, high: u8) -> u16 {
    let raw = u16::from_le_bytes([low, high]);
    (u32::from(raw) * 50 + 50).min(u32::from(u16::MAX)) as u16
}

fn legacy_encode_dpi(dpi: u16) -> Result<[u8; 2]> {
    if !(50..=30_000).contains(&dpi) || !dpi.is_multiple_of(50) {
        return Err(Error::Invalid(format!("{dpi} DPI")));
    }
    Ok((dpi / 50 - 1).to_le_bytes())
}

fn apply_legacy(io: &mut Io, from: &Settings, to: &Settings, state: &LegacyState) -> Result<()> {
    let settings = legacy_read_settings(io, state.compact)?;
    let data = &settings.data;
    if data.len() < 27 {
        return Err(Error::Protocol("short Ninjutso legacy settings".into()));
    }
    let count = usize::from(data[11]).clamp(1, 4);
    let polling = if to.polling_hz != from.polling_hz {
        let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
        let rates: &[u16] = if state.high_rate { &POLLING_RATES } else { &[1000] };
        if !rates.contains(&hz) {
            return Err(Error::Invalid(format!("{hz} Hz")));
        }
        Some((hz, legacy_polling_code(hz).ok_or_else(|| Error::Invalid(format!("{hz} Hz")))?))
    } else {
        None
    };
    let lod = if to.options.get(LIFT_OFF_OPTION) != from.options.get(LIFT_OFF_OPTION) {
        let value =
            to.options.get(LIFT_OFF_OPTION).copied().ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
        let code = u8::try_from(value)
            .ok()
            .filter(|code| state.lod_choices.iter().any(|(choice, _)| choice == code))
            .ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
        Some(code)
    } else {
        None
    };
    let dpi = if to.dpi_levels != from.dpi_levels {
        if to.dpi_levels.len() != from.dpi_levels.len() || to.dpi_levels.len() != count {
            return Err(Error::Invalid("DPI stage count".into()));
        }
        let mut stages = [0u16; 4];
        for (index, stage) in stages.iter_mut().take(count).enumerate() {
            *stage = legacy_decode_dpi(data[12 + index * 2], data[13 + index * 2]);
        }
        for (index, target) in to.dpi_levels.iter().enumerate() {
            legacy_encode_dpi(*target)?;
            stages[index] = *target;
        }
        Some((count, stages))
    } else {
        None
    };
    if polling.is_none() && lod.is_none() && dpi.is_none() {
        return Ok(());
    }
    if let Some((_, code)) = polling {
        io.send_numbered(&legacy_report(10, settings.profile, Some(code)))?;
    }
    if let Some(code) = lod {
        io.send_numbered(&legacy_report(11, settings.profile, Some(code)))?;
    }
    if let Some((count, stages)) = dpi {
        let mut report = legacy_report(5, settings.profile, None);
        report[9] = count as u8;
        for (index, stage) in stages.iter().enumerate().take(4) {
            let encoded = if index < count { legacy_encode_dpi(*stage)? } else { [0, 0] };
            report[10 + index * 2] = encoded[0];
            report[11 + index * 2] = encoded[1];
        }
        io.send_numbered(&report)?;
    }
    let confirm = legacy_read_settings(io, state.compact)?;
    let data = &confirm.data;
    if data.len() < 27 {
        return Err(Error::Protocol("short Ninjutso legacy settings reply".into()));
    }
    if let Some((hz, _)) = polling {
        let stored = if state.high_rate { legacy_polling_rate(data[24]) } else { 1000 };
        if stored != hz {
            return Err(Error::Protocol(format!("the mouse kept {stored} Hz instead of {hz} Hz")));
        }
    }
    if let Some(code) = lod
        && data[22] != code
    {
        return Err(Error::Protocol(format!("the mouse kept lift-off code {} instead of {code}", data[22])));
    }
    if let Some((count, stages)) = dpi {
        let confirmed_count = usize::from(data[11]).clamp(1, 4);
        if confirmed_count != count {
            return Err(Error::Protocol("the mouse changed its DPI stage count".into()));
        }
        for (index, target) in stages.iter().take(count).enumerate() {
            let confirmed = legacy_decode_dpi(data[12 + index * 2], data[13 + index * 2]);
            if confirmed != *target {
                return Err(Error::Protocol(format!(
                    "the mouse kept {confirmed} DPI at stage {} instead of {target}",
                    index + 1
                )));
            }
        }
    }
    Ok(())
}

const fn current_uses_profile(command: u8) -> bool {
    matches!(command, 0x04 | 0x06 | 0x08 | 0x1c | 0x1e)
}

fn current_receiver(product_id: u16) -> bool {
    matches!(product_id, 0xeb01 | 0xeb02)
}

fn current_report(command: u8, profile: u8, args: &[u8]) -> Result<[u8; 16]> {
    if args.len() > 8 {
        return Err(Error::Invalid("Ninjutso command arguments are too long".into()));
    }
    let mut report = [0u8; 16];
    report[0] = 6;
    report[1] = command;
    report[4] = 1;
    report[6] = args.len() as u8;
    report[7] = profile;
    report[8..8 + args.len()].copy_from_slice(args);
    Ok(report)
}

fn current_value(report: &[u8], command: u8) -> Option<Vec<u8>> {
    if report.len() >= 9 && report[1] == command {
        return Some(report[8..].to_vec());
    }
    if report.len() >= 8 && report[0] == command && report.get(5).is_some_and(|byte| *byte != 0) {
        return Some(report[7..].to_vec());
    }
    None
}

fn current_read(io: &mut Io, command: u8, profile: u8, args: &[u8], attempts: usize) -> Result<Option<Vec<u8>>> {
    let profile = if current_uses_profile(command) { profile } else { 0 };
    let request = current_report(command, profile, args)?;
    for attempt in 0..attempts {
        io.send_numbered(&request)?;
        std::thread::sleep(if attempt == 0 { WAIT_FIRST } else { WAIT_RETRY });
        let mut buf = [0u8; 16];
        let n = io.read_numbered(0x06, &mut buf)?;
        if n == 0 {
            continue;
        }
        let bytes = &buf[..n.min(buf.len())];
        if let Some(value) = current_value(bytes, command) {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn current_required(io: &mut Io, command: u8, profile: u8, args: &[u8], attempts: usize) -> Result<Vec<u8>> {
    current_read(io, command, profile, args, attempts)?.ok_or(Error::Timeout)
}

fn current_optional(io: &mut Io, command: u8, profile: u8, args: &[u8]) -> Result<Option<Vec<u8>>> {
    current_read(io, command, profile, args, 1)
}

fn current_send(io: &mut Io, command: u8, profile: u8, args: &[u8]) -> Result<()> {
    let request = current_report(command, profile, args)?;
    io.send_numbered(&request)
}

fn current_control(io: &mut Io, resume: bool) -> Result<()> {
    let mut report = [0u8; 64];
    report[0] = 3;
    if resume {
        report[1] = 0x1c;
        report[2] = 0x1b;
    } else {
        report[1] = 0x1b;
        report[2] = 0x1a;
    }
    report[5] = 1;
    io.send_numbered(&report)?;
    std::thread::sleep(WAIT_FIRST);
    Ok(())
}

fn current_polling_code(rate: u16) -> Option<u8> {
    Some(match rate {
        1000 => 1,
        2000 => 2,
        4000 => 3,
        8000 => 4,
        _ => return None,
    })
}

fn current_polling_rate(code: u8) -> Option<u16> {
    match code {
        1 => Some(1000),
        2 => Some(2000),
        3 => Some(4000),
        4 => Some(8000),
        _ => None,
    }
}

fn current_decode_dpi(value: &[u8], direct: bool) -> Result<u16> {
    if value.len() < 3 {
        return Err(Error::Protocol("short Ninjutso DPI reply".into()));
    }
    let encoded = u32::from(value[0]) | (u32::from(value[1]) << 8);
    let dpi = if direct { (encoded * 10 + u32::from(value[2]) + 5) / 10 } else { (encoded + 1) * 50 };
    u16::try_from(dpi).map_err(|_| Error::Protocol("Ninjutso DPI is out of range".into()))
}

fn current_encode_dpi(dpi: u16, direct: bool) -> Result<[u8; 3]> {
    let value = u32::from(dpi);
    let encoded = if direct {
        if !(1..=45_000).contains(&value) {
            return Err(Error::Invalid(format!("{dpi} DPI")));
        }
        value
    } else {
        if !(50..=30_000).contains(&value) || !value.is_multiple_of(50) {
            return Err(Error::Invalid(format!("{dpi} DPI")));
        }
        value / 50 - 1
    };
    Ok([(encoded & 0xff) as u8, ((encoded >> 8) & 0xff) as u8, 0])
}

fn decode_current_firmware(value: &[u8]) -> Option<String> {
    if value.len() < 3 {
        return None;
    }
    Some(format!("{:02X}{:02X}{:02X}", value[2], value[1], value[0]))
}

fn apply_current(io: &mut Io, from: &Settings, to: &Settings, state: &CurrentState) -> Result<()> {
    if to.polling_hz != from.polling_hz {
        let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
        let code = current_polling_code(hz).ok_or_else(|| Error::Invalid(format!("{hz} Hz")))?;
        current_send(io, 0x05, state.profile, &[code])?;
        let value = current_required(io, 0x06, state.profile, &[], CONFIRM_ATTEMPTS)?;
        let confirmed = value.first().copied().and_then(current_polling_rate);
        if confirmed != Some(hz) {
            return Err(Error::Protocol(format!(
                "the mouse kept {} instead of {hz} Hz",
                confirmed.map_or_else(|| format!("polling code {code}"), |rate| format!("{rate} Hz"))
            )));
        }
    }
    if to.options.get(LIFT_OFF_OPTION) != from.options.get(LIFT_OFF_OPTION) {
        let value =
            to.options.get(LIFT_OFF_OPTION).copied().ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
        let code = u8::try_from(value)
            .ok()
            .filter(|code| *code <= 2)
            .ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
        current_send(io, 0x07, state.profile, &[code])?;
        let reply = current_required(io, 0x08, state.profile, &[], CONFIRM_ATTEMPTS)?;
        let confirmed = reply.first().copied().unwrap_or(0);
        if confirmed != code {
            return Err(Error::Protocol(format!("the mouse kept lift-off code {confirmed} instead of {code}")));
        }
    }
    if to.dpi_levels != from.dpi_levels {
        if to.dpi_levels.len() != from.dpi_levels.len()
            || to.dpi_levels.len() != state.stage_count
            || state.stage_count == 0
            || state.stage_count > 4
        {
            return Err(Error::Invalid("DPI stage count".into()));
        }
        for (index, dpi) in to.dpi_levels.iter().enumerate() {
            if from.dpi_levels.get(index) != Some(dpi) {
                current_encode_dpi(*dpi, state.direct)?;
            }
        }
        for (index, dpi) in to.dpi_levels.iter().enumerate() {
            if from.dpi_levels.get(index) == Some(dpi) {
                continue;
            }
            let encoded = current_encode_dpi(*dpi, state.direct)?;
            current_control(io, false)?;
            let sent = current_send(io, 0x03, state.profile, &[index as u8, encoded[0], encoded[1], encoded[2]]);
            let resumed = current_control(io, true);
            sent?;
            resumed?;
            let reply = current_required(io, 0x04, state.profile, &[index as u8], CONFIRM_ATTEMPTS)?;
            let confirmed = current_decode_dpi(&reply, state.direct)?;
            if confirmed != *dpi {
                return Err(Error::Protocol(format!(
                    "the mouse kept {confirmed} DPI at stage {} instead of {dpi}",
                    index + 1
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use crate::peripheral::fake::FakeHid;
    use crate::peripheral::find;
    use crate::peripheral::task::start_for_test;

    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("perihub-test-ninjutso-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    struct LegacyFake {
        compact: bool,
        profile: u8,
        battery: u8,
        charging: u8,
        stage_count: u8,
        stages: [u16; 4],
        active: u8,
        lod: u8,
        polling_code: u8,
        effective: u16,
        firmware_low: [u8; 4],
        firmware_high: [u8; 4],
        last_command: u8,
        last_selector: u8,
    }

    fn legacy_hid(fake: Arc<Mutex<LegacyFake>>) -> FakeHid {
        let hid = FakeHid::new(|_| Vec::new());
        let sent_state = fake.clone();
        let read_state = fake;
        hid.0.lock().unwrap().numbered = Some((
            Box::new(move |data: &[u8]| {
                let mut state = sent_state.lock().unwrap();
                match data[0] {
                    5 => {
                        let command = data[1];
                        state.last_command = command;
                        match command {
                            5 => {
                                let count = usize::from(data[9]).clamp(1, 4);
                                state.stage_count = count as u8;
                                for (index, stage) in state.stages.iter_mut().enumerate().take(count) {
                                    let raw = u16::from_le_bytes([data[10 + index * 2], data[11 + index * 2]]);
                                    *stage = (u32::from(raw) + 1).saturating_mul(50).min(u32::from(u16::MAX)) as u16;
                                }
                            }
                            10 => state.polling_code = data[9],
                            11 => state.lod = data[9],
                            9 => state.last_selector = data[7],
                            _ => {}
                        }
                    }
                    4 => {
                        assert_eq!(data.len(), if state.compact { 74 } else { 704 });
                        state.last_command = 38;
                    }
                    _ => {}
                }
                true
            }),
            Box::new(move |id| {
                let state = read_state.lock().unwrap();
                match id {
                    5 => {
                        let mut reply = vec![0u8; 32];
                        reply[0] = 5;
                        reply[1] = state.last_command;
                        reply[4] = 1;
                        match state.last_command {
                            13 => reply[9] = state.profile,
                            40 => {
                                reply[9] = (state.effective & 0xff) as u8;
                                reply[10] = (state.effective >> 8) as u8;
                            }
                            9 => {
                                let firmware =
                                    if state.last_selector == 0 { state.firmware_low } else { state.firmware_high };
                                reply[9..13].copy_from_slice(&firmware);
                            }
                            _ => {}
                        }
                        Some(reply)
                    }
                    4 => {
                        let len = if state.compact { 74 } else { 704 };
                        let mut reply = vec![0u8; len];
                        reply[0] = 4;
                        reply[1] = 38;
                        reply[4] = 1;
                        reply[6] = state.profile;
                        let data = &mut reply[9..];
                        data[7] = state.battery;
                        data[8] = state.charging;
                        data[11] = state.stage_count;
                        let count = usize::from(state.stage_count).clamp(1, 4);
                        for (index, stage) in state.stages.iter().take(count).enumerate() {
                            let encoded = (*stage / 50).saturating_sub(1);
                            data[12 + index * 2] = (encoded & 0xff) as u8;
                            data[13 + index * 2] = (encoded >> 8) as u8;
                        }
                        data[20] = state.active;
                        data[22] = state.lod;
                        data[24] = state.polling_code;
                        let (sum_end, checksum_at) = if state.compact { (71, 72) } else { (701, 702) };
                        let sum: u32 = reply[..sum_end].iter().map(|byte| u32::from(*byte)).sum();
                        reply[checksum_at] = (sum & 0xff) as u8;
                        reply[checksum_at + 1] = ((sum >> 8) & 0xff) as u8;
                        Some(reply)
                    }
                    _ => None,
                }
            }),
        ));
        hid
    }

    #[test]
    fn sora_v2_legacy_reads_and_changes_dpi_and_lift_off() {
        let fake = Arc::new(Mutex::new(LegacyFake {
            compact: false,
            profile: 1,
            battery: 87,
            charging: 0,
            stage_count: 4,
            stages: [400, 800, 1600, 3200],
            active: 1,
            lod: 1,
            polling_code: 0,
            effective: 0xae11,
            firmware_low: [0, 0, 0, 0],
            firmware_high: [0x03, 0x0f, 0x01, 0xae],
            last_command: 0,
            last_selector: 0,
        }));
        let hid = legacy_hid(fake.clone());
        let model = find(0x1915, 0xae11).expect("Ninjutso Sora V2");
        let mut task = start_for_test(Box::new(hid), model, 0xae11, true, temp("legacy-wired")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.firmware.as_deref(), Some("AE010F03"));
        assert_eq!(task.info.battery.map(|b| (b.level, b.charging)), Some((87, false)));
        assert_eq!(task.info.active_dpi, Some(2));
        assert_eq!(task.info.settings.dpi_levels, vec![400, 800, 1600, 3200]);
        assert_eq!(task.info.settings.polling_hz, Some(1000));
        assert_eq!(task.info.settings.options.get(LIFT_OFF_OPTION), Some(&1));
        let lift_off_limit = task.info.limits.options.iter().find(|choice| choice.id == LIFT_OFF_OPTION).unwrap();
        assert_eq!(lift_off_limit.values.iter().map(|(code, _)| *code).collect::<Vec<_>>(), vec![1, 2]);
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[1] = 1200;
        wanted.options.insert(LIFT_OFF_OPTION.into(), 2);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn sora_v2_8k_receiver_reads_and_changes_dpi_polling_and_lift_off() {
        let fake = Arc::new(Mutex::new(LegacyFake {
            compact: true,
            profile: 1,
            battery: 64,
            charging: 0,
            stage_count: 1,
            stages: [1600, 0, 0, 0],
            active: 0,
            lod: 1,
            polling_code: 3,
            effective: 0xae14,
            firmware_low: [0x04, 0x01, 0x11, 0xae],
            firmware_high: [0x07, 0x06, 0x05, 0xcc],
            last_command: 0,
            last_selector: 0,
        }));
        let hid = legacy_hid(fake.clone());
        let model = find(0x1915, 0xae8c).expect("Ninjutso Sora V2 receiver");
        let mut task = start_for_test(Box::new(hid), model, 0xae8c, true, temp("legacy-receiver")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.firmware.as_deref(), Some("AE110104"));
        assert!(
            task.info.details.iter().any(|(label, value)| label == "Receiver firmware" && value == "CC050607"),
            "{:?}",
            task.info.details
        );
        assert_eq!(task.info.battery.map(|b| (b.level, b.charging)), Some((64, false)));
        assert_eq!(task.info.active_dpi, Some(1));
        assert_eq!(task.info.settings.dpi_levels, vec![1600]);
        assert_eq!(task.info.settings.polling_hz, Some(8000));
        assert_eq!(task.info.settings.options.get(LIFT_OFF_OPTION), Some(&1));
        let lod = task.info.limits.options.iter().find(|choice| choice.id == LIFT_OFF_OPTION).unwrap();
        assert_eq!(lod.values.iter().map(|(code, _)| *code).collect::<Vec<_>>(), vec![0, 1, 2]);
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[0] = 3200;
        wanted.polling_hz = Some(4000);
        wanted.options.insert(LIFT_OFF_OPTION.into(), 0);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        let _ = std::fs::remove_dir_all(task.backups());
    }

    struct CurrentFake {
        direct: bool,
        profile: u8,
        battery: u8,
        charging: u8,
        stage_count: u8,
        stages: [u16; 4],
        active: u8,
        lod: u8,
        polling_code: u8,
        paired_pid: u16,
        firmware_mouse: [u8; 3],
        firmware_receiver: [u8; 3],
        last_command: u8,
        last_args: Vec<u8>,
        busy_reads: u8,
        controls: Vec<u8>,
    }

    fn current_hid(fake: Arc<Mutex<CurrentFake>>) -> FakeHid {
        let hid = FakeHid::new(|_| Vec::new());
        let sent_state = fake.clone();
        let read_state = fake;
        hid.0.lock().unwrap().numbered = Some((
            Box::new(move |data: &[u8]| {
                let mut state = sent_state.lock().unwrap();
                match data[0] {
                    3 => {
                        state.controls.push(data[1]);
                        return true;
                    }
                    6 => {
                        let command = data[1];
                        let count = usize::from(data[6]).min(8);
                        let args = data[8..8 + count].to_vec();
                        state.last_command = command;
                        state.last_args = args.clone();
                        match command {
                            0x03 => {
                                let stage = usize::from(args[0]).min(3);
                                let encoded = u32::from(args[1]) | (u32::from(args[2]) << 8);
                                let dpi =
                                    if state.direct { encoded + u32::from(args[3]) / 10 } else { (encoded + 1) * 50 };
                                state.stages[stage] = u16::try_from(dpi).unwrap();
                                state.busy_reads = 2;
                            }
                            0x05 => {
                                state.polling_code = args[0];
                                state.busy_reads = 2;
                            }
                            0x07 => {
                                state.lod = args[0];
                                state.busy_reads = 2;
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
                true
            }),
            Box::new(move |id| {
                assert_eq!(id, 6);
                let mut state = read_state.lock().unwrap();
                let command = state.last_command;
                let mut reply = vec![0u8; 16];
                if state.busy_reads > 0 {
                    state.busy_reads -= 1;
                    return Some(reply);
                }
                reply[0] = 6;
                reply[1] = command;
                match command {
                    0x10 => reply[8] = state.profile,
                    0x11 => reply[8] = state.charging,
                    0x12 => reply[8] = state.battery,
                    0x15 => {
                        let selector = state.last_args.first().copied().unwrap_or(0);
                        let firmware = if selector == 1 { state.firmware_receiver } else { state.firmware_mouse };
                        reply[8..11].copy_from_slice(&firmware);
                    }
                    0x1c => reply[8] = state.active,
                    0x1e => reply[8] = state.stage_count,
                    0x04 => {
                        let stage = usize::from(state.last_args.first().copied().unwrap_or(0)).min(3);
                        let dpi = state.stages[stage];
                        let (low, high, tenth) = if state.direct {
                            let encoded = u32::from(dpi);
                            ((encoded & 0xff) as u8, ((encoded >> 8) & 0xff) as u8, 0)
                        } else {
                            let encoded = (dpi / 50 - 1) as u32;
                            ((encoded & 0xff) as u8, ((encoded >> 8) & 0xff) as u8, 0)
                        };
                        reply[8] = low;
                        reply[9] = high;
                        reply[10] = tenth;
                    }
                    0x06 => reply[8] = state.polling_code,
                    0x08 => reply[8] = state.lod,
                    0xa7 => {
                        reply[8] = (state.paired_pid & 0xff) as u8;
                        reply[9] = (state.paired_pid >> 8) as u8;
                    }
                    _ => {}
                }
                Some(reply)
            }),
        ));
        hid
    }

    #[test]
    fn sora_v3_current_reads_and_changes_dpi_polling_and_lift_off() {
        let fake = Arc::new(Mutex::new(CurrentFake {
            direct: true,
            profile: 1,
            battery: 73,
            charging: 1,
            stage_count: 4,
            stages: [800, 1600, 3200, 6400],
            active: 1,
            lod: 1,
            polling_code: 4,
            paired_pid: 0xe010,
            firmware_mouse: [0x03, 0x0f, 0xae],
            firmware_receiver: [0xff, 0xee, 0xdd],
            last_command: 0,
            last_args: Vec::new(),
            busy_reads: 0,
            controls: Vec::new(),
        }));
        let hid = current_hid(fake.clone());
        let model = find(0x093a, 0xe010).expect("Ninjutso Sora V3");
        let mut task = start_for_test(Box::new(hid), model, 0xe010, true, temp("current-wired")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.firmware.as_deref(), Some("AE0F03"));
        assert_eq!(task.info.battery.map(|b| (b.level, b.charging)), Some((73, true)));
        assert_eq!(task.info.active_dpi, Some(2));
        assert_eq!(task.info.settings.dpi_levels, vec![800, 1600, 3200, 6400]);
        assert_eq!(task.info.settings.polling_hz, Some(8000));
        assert_eq!(task.info.settings.options.get(LIFT_OFF_OPTION), Some(&1));
        assert_eq!(task.info.limits.dpi.map(|limits| (limits.min, limits.max, limits.step)), Some((1, 45_000, 1)));
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[1] = 1500;
        wanted.polling_hz = Some(2000);
        wanted.options.insert(LIFT_OFF_OPTION.into(), 2);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        assert!(fake.lock().unwrap().controls.windows(2).any(|pair| pair[0] == 0x1b && pair[1] == 0x1c));
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn ten_receiver_reads_and_changes_dpi_polling_and_lift_off() {
        let fake = Arc::new(Mutex::new(CurrentFake {
            direct: false,
            profile: 1,
            battery: 55,
            charging: 0,
            stage_count: 4,
            stages: [50, 400, 3200, 30_000],
            active: 2,
            lod: 0,
            polling_code: 2,
            paired_pid: 0xe020,
            firmware_mouse: [0x03, 0x0f, 0xae],
            firmware_receiver: [0xff, 0xee, 0xdd],
            last_command: 0,
            last_args: Vec::new(),
            busy_reads: 0,
            controls: Vec::new(),
        }));
        let hid = current_hid(fake.clone());
        let model = find(0x093a, 0xeb01).expect("Ninjutso TEN / TEN AIR receiver");
        let mut task = start_for_test(Box::new(hid), model, 0xeb01, true, temp("current-receiver")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.firmware.as_deref(), Some("AE0F03"));
        assert!(
            task.info.details.iter().any(|(label, value)| label == "Receiver firmware" && value == "DDEEFF"),
            "{:?}",
            task.info.details
        );
        assert_eq!(task.info.battery.map(|b| (b.level, b.charging)), Some((55, false)));
        assert_eq!(task.info.active_dpi, Some(3));
        assert_eq!(task.info.settings.dpi_levels, vec![50, 400, 3200, 30_000]);
        assert_eq!(task.info.settings.polling_hz, Some(2000));
        assert_eq!(task.info.settings.options.get(LIFT_OFF_OPTION), Some(&0));
        assert_eq!(task.info.limits.dpi.map(|limits| (limits.min, limits.max, limits.step)), Some((50, 30_000, 50)));
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[2] = 1600;
        wanted.polling_hz = Some(1000);
        wanted.options.insert(LIFT_OFF_OPTION.into(), 2);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn fuzz_ninjutso_codecs() {
        for dpi in 0..=u16::MAX {
            for direct in [false, true] {
                if let Ok(encoded) = current_encode_dpi(dpi, direct) {
                    assert_eq!(current_decode_dpi(&encoded, direct).unwrap(), dpi, "{dpi} direct={direct}");
                }
            }
            if let Ok(encoded) = legacy_encode_dpi(dpi) {
                assert_eq!(legacy_decode_dpi(encoded[0], encoded[1]), dpi, "{dpi}");
            }
        }
        for rate in 0..=u16::MAX {
            if let Some(code) = current_polling_code(rate) {
                assert_eq!(current_polling_rate(code), Some(rate));
            }
        }
        for code in 0..=u8::MAX {
            if let Some(hz) = current_polling_rate(code) {
                assert_eq!(current_polling_code(hz), Some(code));
            }
        }
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..5000 {
            let len = (next() % 12) as usize;
            let bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            let direct = next() & 1 == 0;
            let _ = current_decode_dpi(&bytes, direct);
            let _ = decode_current_firmware(&bytes);
        }
    }
}
