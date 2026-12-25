//! Orbital Ghost / Pathfinder V2 (DMS v2) and Pathfinder V1 (DMS) mice (`1915`, usage page
//! `ff0a`, 64-byte report 0). Facts only, written in PeriHub's own words in
//! `docs/protocols/openmouse-drivers.md` (from OpenMouse mouse-protocol, AGPL-3.0, clean-room:
//! no code copied). No pairing commands.

use std::time::Duration;

use super::super::{Choice, Command, DpiLimits, Effect, Io, Reading, Settings};
use crate::error::{Error, Result};

const LIFT_OFF_OPTION: &str = "lift_off";
const LOD_THREE: &[(u8, &str)] = &[(0, "Low"), (1, "Medium"), (2, "High")];
const DPI_STAGES: usize = 5;
const POLLING_RATES: [u16; 6] = [125, 500, 1000, 2000, 4000, 8000];
const TIMEOUT: Duration = Duration::from_millis(1800);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    DmsV1,
    DmsV2,
}

pub(super) struct Driver {
    kind: Kind,
    product_id: u16,
    state: Option<State>,
}

#[derive(Clone)]
enum State {
    DmsV1(V1State),
    DmsV2(V2State),
}

#[derive(Clone)]
struct V1State {
    receiver: bool,
    flags: u8,
    angle: i8,
    lod: u8,
    active_stage: usize,
    stage_count: usize,
    stages: [(u16, u16); DPI_STAGES],
    sleep_seconds: u16,
    debounce: u8,
    rate_index: Option<u8>,
}

#[derive(Clone)]
struct V2State {
    receiver: bool,
    angle_snapping: bool,
    ripple_control: bool,
    motion_sync: bool,
    full_speed: bool,
    max_speed: bool,
    lift_down: bool,
    glass: bool,
    lod: u8,
    angle: i8,
    active_stage: usize,
    stage_count: usize,
    stages: [(u16, u16); DPI_STAGES],
    colors: [u8; 15],
    system: [u8; 16],
}

const fn command(prefix: &'static [u8], effect: Effect, name: &'static str) -> Command {
    Command { prefix, at: 0, effect, name }
}

fn command_list(list: &[(&'static [u8], Effect, &'static str)]) -> Vec<Command> {
    list.iter().map(|(prefix, effect, name)| command(prefix, *effect, name)).collect()
}

fn max_rate_index(kind: Kind) -> u8 {
    match kind {
        Kind::DmsV1 => 2,
        Kind::DmsV2 => 5,
    }
}

fn polling_rates(kind: Kind) -> Vec<u16> {
    POLLING_RATES[..=usize::from(max_rate_index(kind))].to_vec()
}

fn protocol_name(kind: Kind) -> &'static str {
    match kind {
        Kind::DmsV1 => "DMS protocol",
        Kind::DmsV2 => "DMS v2 protocol",
    }
}

fn paired_product_id(kind: Kind) -> u16 {
    match kind {
        Kind::DmsV1 => 0x0747,
        Kind::DmsV2 => 0x080c,
    }
}

fn le16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn write_le16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn orbital_checksum(packet: &[u8; 64]) -> u8 {
    let sum = packet[..63].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    0xa1u8.wrapping_sub(sum)
}

fn finish_packet(packet: &mut [u8; 64], routed: bool, command: [u8; 3]) {
    packet[0] = command[0] | if routed { 0x40 } else { 0 };
    packet[2] = command[1];
    packet[3] = command[2];
    packet[63] = orbital_checksum(packet);
}

fn orbital_exchange(
    io: &mut Io,
    packet: &[u8; 64],
    attempts: usize,
    answers: impl Fn(&[u8]) -> bool,
) -> Result<[u8; 64]> {
    for attempt in 0..attempts {
        let mut reply = [0u8; 64];
        match io.output_exchange(packet, &mut reply, TIMEOUT, &answers) {
            Ok(()) => return Ok(reply),
            Err(Error::Timeout) if attempt + 1 < attempts => continue,
            Err(error) => return Err(error),
        }
    }
    Err(Error::Timeout)
}

fn orbital_request(io: &mut Io, command: [u8; 3], routed: bool) -> Result<[u8; 64]> {
    let mut packet = [0u8; 64];
    finish_packet(&mut packet, routed, command);
    let attempts = if routed { 4 } else { 1 };
    orbital_exchange(io, &packet, attempts, |answer| (answer[0] & 0xbf) == command[0] && answer[3] == command[2])
}

fn orbital_write(io: &mut Io, packet: &[u8; 64], answers: impl Fn(&[u8]) -> bool) -> Result<()> {
    orbital_exchange(io, packet, 1, answers).map(|_| ())
}

fn orbital_save(io: &mut Io, receiver: bool) -> Result<()> {
    let mut packet = [0u8; 64];
    finish_packet(&mut packet, receiver, [0x0a, 0x81, 0x01]);
    orbital_write(io, &packet, |answer| matches!(answer[0], 0x0a | 0x4a))
}

fn decode_rate_index(raw: u8) -> Option<u8> {
    match raw {
        0 | 1 => Some(0),
        2..=6 => Some(raw - 1),
        _ => None,
    }
}

fn rate_code(index: u8) -> u8 {
    if index == 0 { 0 } else { index + 1 }
}

fn count_stages(mask: u8) -> usize {
    let count = mask.count_ones() as usize;
    if count == 0 { DPI_STAGES } else { count.min(DPI_STAGES) }
}

fn add_lift_off(reading: &mut Reading, lod: u8) {
    if !LOD_THREE.iter().any(|(code, _)| *code == lod) {
        return;
    }
    reading.settings.options.insert(LIFT_OFF_OPTION.into(), u16::from(lod));
    reading.limits.options.push(Choice {
        id: LIFT_OFF_OPTION,
        label: "Lift-off distance",
        values: LOD_THREE.iter().map(|(code, label)| (u16::from(*code), (*label).to_string())).collect(),
    });
}

impl Driver {
    pub(super) fn new(kind: Kind) -> Self {
        Self { kind, product_id: 0, state: None }
    }

    pub(super) fn identify(&mut self, product_id: u16) {
        self.product_id = product_id;
    }

    fn receiver(&self) -> bool {
        matches!(self.product_id, 0x080b | 0x0746)
    }

    pub(super) fn commands(&self) -> Vec<Command> {
        match self.kind {
            Kind::DmsV1 => command_list(&[
                (&[0x01, 0x00, 0x81, 0x01], Effect::Read, "read handshake and power"),
                (&[0x41, 0x00, 0x81, 0x01], Effect::Read, "read power (receiver)"),
                (&[0x04, 0x00, 0x81, 0x01], Effect::Read, "read settings"),
                (&[0x44, 0x00, 0x81, 0x01], Effect::Read, "read settings (receiver)"),
                (&[0x04, 0x00, 0xb5, 0x02], Effect::Change, "write DPI and sensor settings"),
                (&[0x44, 0x00, 0xb5, 0x02], Effect::Change, "write DPI and sensor settings (receiver)"),
                (&[0x04, 0x00, 0x84, 0x04], Effect::Change, "write polling rate"),
                (&[0x44, 0x00, 0x84, 0x04], Effect::Change, "write polling rate (receiver)"),
                (&[0x04, 0x00, 0x84, 0x0a], Effect::Change, "write lift-off distance"),
                (&[0x44, 0x00, 0x84, 0x0a], Effect::Change, "write lift-off distance (receiver)"),
                (&[0x04, 0x00, 0x86, 0x0e], Effect::Change, "write sleep and debounce"),
                (&[0x44, 0x00, 0x86, 0x0e], Effect::Change, "write sleep and debounce (receiver)"),
                (&[0x0a, 0x00, 0x81, 0x01], Effect::Change, "save settings"),
                (&[0x4a, 0x00, 0x81, 0x01], Effect::Change, "save settings (receiver)"),
            ]),
            Kind::DmsV2 => command_list(&[
                (&[0x01, 0x00, 0x81, 0x01], Effect::Read, "read handshake and power"),
                (&[0x41, 0x00, 0x81, 0x01], Effect::Read, "read power (receiver)"),
                (&[0x04, 0x00, 0x81, 0x01], Effect::Read, "read sensor settings"),
                (&[0x44, 0x00, 0x81, 0x01], Effect::Read, "read sensor settings (receiver)"),
                (&[0x04, 0x00, 0x83, 0x03], Effect::Read, "read system settings"),
                (&[0x44, 0x00, 0x83, 0x03], Effect::Read, "read system settings (receiver)"),
                (&[0x04, 0x00, 0xbc, 0x02], Effect::Change, "write sensor settings"),
                (&[0x44, 0x00, 0xbc, 0x02], Effect::Change, "write sensor settings (receiver)"),
                (&[0x04, 0x00, 0x90, 0x04], Effect::Change, "write system settings"),
                (&[0x44, 0x00, 0x90, 0x04], Effect::Change, "write system settings (receiver)"),
                (&[0x0a, 0x00, 0x81, 0x01], Effect::Change, "save settings"),
                (&[0x4a, 0x00, 0x81, 0x01], Effect::Change, "save settings (receiver)"),
            ]),
        }
    }

    pub(super) fn read(&mut self, io: &mut Io) -> Result<Reading> {
        match self.kind {
            Kind::DmsV1 => self.read_v1(io),
            Kind::DmsV2 => self.read_v2(io),
        }
    }

    pub(super) fn apply(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        let state = self
            .state
            .as_ref()
            .cloned()
            .ok_or_else(|| Error::Invalid("the Orbital mouse was not read first".into()))?;
        match state {
            State::DmsV1(state) => apply_v1(io, from, to, &state),
            State::DmsV2(state) => apply_v2(io, from, to, &state),
        }
    }

    fn handshake(&self, io: &mut Io) -> Result<[u8; 64]> {
        let mut packet = [0u8; 64];
        finish_packet(&mut packet, false, [0x01, 0x81, 0x01]);
        orbital_exchange(io, &packet, 1, |answer| answer[0] == 0x01)
    }

    fn read_v1(&mut self, io: &mut Io) -> Result<Reading> {
        let receiver = self.receiver();
        if self.state.is_none() {
            self.handshake(io)?;
        }
        let power = orbital_request(io, [0x01, 0x81, 0x01], receiver)?;
        let reply = orbital_request(io, [0x04, 0x81, 0x01], receiver)?;
        let mut problems = Vec::new();
        let flags = reply[4];
        let raw_rate = reply[5];
        let rate_index = decode_rate_index(raw_rate).filter(|index| *index <= max_rate_index(self.kind));
        let (polling_hz, limits_polling) = match rate_index {
            Some(index) => (Some(POLLING_RATES[usize::from(index)]), polling_rates(self.kind)),
            None => {
                problems.push(format!("polling rate code {raw_rate}"));
                (None, Vec::new())
            }
        };
        let stage_count = count_stages(reply[6]);
        let active = usize::from(reply[7]).min(stage_count - 1);
        let mut stages = [(0u16, 0u16); DPI_STAGES];
        for (index, stage) in stages.iter_mut().enumerate() {
            *stage = (le16(&reply, 8 + index * 4), le16(&reply, 10 + index * 4));
        }
        let lod = reply[43];
        if lod > 2 {
            problems.push(format!("lift-off code {lod}"));
        }
        let angle = reply[44] as i8;
        let sleep_seconds = le16(&reply, 52);
        let debounce = reply[54];
        let mut reading = Reading { firmware: Some(protocol_name(self.kind).into()), ..Default::default() };
        let percent = power[6];
        let state = power[5];
        if percent <= 100 {
            reading.battery = Some((percent, matches!(state, 1..=3)));
        }
        reading.active_dpi = Some((active + 1) as u8);
        reading.settings.dpi_levels = stages[..stage_count].iter().map(|(x, _)| *x).collect();
        reading.settings.polling_hz = polling_hz;
        reading.limits.dpi = Some(DpiLimits { min: 50, max: 30_000, step: 50 });
        reading.limits.polling_hz = limits_polling;
        add_lift_off(&mut reading, lod);
        if !problems.is_empty() {
            reading.problem = Some(format!("unexpected settings: {}", problems.join(", ")));
        }
        self.state = Some(State::DmsV1(V1State {
            receiver,
            flags,
            angle,
            lod,
            active_stage: active,
            stage_count,
            stages,
            sleep_seconds,
            debounce,
            rate_index,
        }));
        Ok(reading)
    }

    fn read_v2(&mut self, io: &mut Io) -> Result<Reading> {
        let receiver = self.receiver();
        if self.state.is_none() {
            let handshake = self.handshake(io)?;
            if receiver {
                let vendor = le16(&handshake, 6);
                let paired = le16(&handshake, 8);
                if vendor != 0x1915 || paired != paired_product_id(self.kind) {
                    return Ok(Reading {
                        problem: Some(format!(
                            "this Orbital receiver is paired to {vendor:04x}:{paired:04x}, not an Orbital mouse PeriHub knows"
                        )),
                        ..Default::default()
                    });
                }
            }
        }
        let power = orbital_request(io, [0x01, 0x81, 0x01], receiver)?;
        let sensor = orbital_request(io, [0x04, 0x81, 0x01], receiver)?;
        let system = orbital_request(io, [0x04, 0x83, 0x03], receiver)?;
        let mut problems = Vec::new();
        let stage_count = count_stages(sensor[14]);
        let active = usize::from(sensor[13]).min(stage_count - 1);
        let mut stages = [(0u16, 0u16); DPI_STAGES];
        for (index, stage) in stages.iter_mut().enumerate() {
            *stage = (le16(&sensor, 15 + index * 4), le16(&sensor, 17 + index * 4));
        }
        let mut colors = [0u8; 15];
        colors.copy_from_slice(&sensor[43..58]);
        let lod = sensor[11];
        if lod > 2 {
            problems.push(format!("lift-off code {lod}"));
        }
        let raw_rate = system[8];
        let rate_index = decode_rate_index(raw_rate).filter(|index| *index <= max_rate_index(self.kind));
        let (polling_hz, limits_polling) = match rate_index {
            Some(index) => (Some(POLLING_RATES[usize::from(index)]), polling_rates(self.kind)),
            None => {
                problems.push(format!("polling rate code {raw_rate}"));
                (None, Vec::new())
            }
        };
        let mut reading = Reading { firmware: Some(protocol_name(self.kind).into()), ..Default::default() };
        let percent = power[11];
        let raw_state = power[10];
        let state = if raw_state == 3 { 0 } else { raw_state };
        if percent <= 100 {
            reading.battery = Some((percent, matches!(state, 1..=2)));
        }
        reading.active_dpi = Some((active + 1) as u8);
        reading.settings.dpi_levels = stages[..stage_count].iter().map(|(x, _)| *x).collect();
        reading.settings.polling_hz = polling_hz;
        reading.limits.dpi = Some(DpiLimits { min: 50, max: 30_000, step: 50 });
        reading.limits.polling_hz = limits_polling;
        add_lift_off(&mut reading, lod);
        if !problems.is_empty() {
            reading.problem = Some(format!("unexpected settings: {}", problems.join(", ")));
        }
        let mut system_raw = [0u8; 16];
        system_raw.copy_from_slice(&system[4..20]);
        self.state = Some(State::DmsV2(V2State {
            receiver,
            angle_snapping: sensor[4] != 0,
            ripple_control: sensor[5] != 0,
            motion_sync: sensor[6] != 0,
            full_speed: sensor[7] != 0,
            max_speed: sensor[8] != 0,
            lift_down: sensor[9] != 0,
            glass: sensor[10] != 0,
            lod,
            angle: sensor[12] as i8,
            active_stage: active,
            stage_count,
            stages,
            colors,
            system: system_raw,
        }));
        Ok(reading)
    }
}

fn check_dpi(dpi: u16) -> Result<()> {
    if !(50..=30_000).contains(&dpi) || !dpi.is_multiple_of(50) {
        return Err(Error::Invalid(format!("{dpi} DPI")));
    }
    Ok(())
}

fn apply_v1(io: &mut Io, from: &Settings, to: &Settings, state: &V1State) -> Result<()> {
    let mut stages = state.stages;
    let mut lod = state.lod;
    let mut polling: Option<u8> = None;
    let mut changed = false;
    if to.polling_hz != from.polling_hz {
        let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
        let index = polling_rates(Kind::DmsV1)
            .iter()
            .position(|rate| *rate == hz)
            .ok_or_else(|| Error::Invalid(format!("{hz} Hz")))? as u8;
        polling = Some(index);
        changed = true;
    }
    if to.dpi_levels != from.dpi_levels {
        if to.dpi_levels.len() != state.stage_count {
            return Err(Error::Invalid("DPI stage count".into()));
        }
        if state.stages[..state.stage_count].iter().any(|(x, y)| x != y) {
            return Err(Error::Invalid(
                "this Orbital mouse has different X and Y DPI values; its DPI stages are not changed".into(),
            ));
        }
        for (index, dpi) in to.dpi_levels.iter().enumerate() {
            if from.dpi_levels.get(index) == Some(dpi) {
                continue;
            }
            check_dpi(*dpi)?;
            stages[index] = (*dpi, *dpi);
            changed = true;
        }
    }
    if to.options.get(LIFT_OFF_OPTION) != from.options.get(LIFT_OFF_OPTION) {
        let value =
            to.options.get(LIFT_OFF_OPTION).copied().ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
        lod = u8::try_from(value)
            .ok()
            .filter(|code| *code <= 2)
            .ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
        changed = true;
    }
    if !changed {
        return Ok(());
    }
    let rate_index = match polling {
        Some(index) => index,
        None => state.rate_index.ok_or_else(|| Error::Invalid("polling rate".into()))?,
    };
    let rate = rate_code(rate_index);
    let flags = state.flags;
    let angle = state.angle as u8;
    let sleep = state.sleep_seconds;
    let debounce = state.debounce;
    let mask = (1u8 << state.stage_count) - 1;
    let mut main = [0u8; 64];
    main[4] = flags;
    main[5] = rate;
    main[6] = mask;
    main[7] = state.active_stage as u8;
    for (index, (x, y)) in stages.iter().enumerate() {
        write_le16(&mut main, 8 + index * 4, *x);
        write_le16(&mut main, 10 + index * 4, *y);
    }
    main[43] = lod;
    main[44] = angle;
    write_le16(&mut main, 50, sleep);
    write_le16(&mut main, 52, sleep);
    main[54] = debounce;
    finish_packet(&mut main, state.receiver, [0x04, 0xb5, 0x02]);
    orbital_write(io, &main, |answer| (answer[0] & 0xbf) == 0x04 && answer[3] == 0x02)?;
    orbital_save(io, state.receiver)?;
    let mut rate_packet = [0u8; 64];
    rate_packet[4] = rate;
    finish_packet(&mut rate_packet, state.receiver, [0x04, 0x84, 0x04]);
    orbital_write(io, &rate_packet, |answer| (answer[0] & 0xbf) == 0x04 && answer[3] == 0x04)?;
    orbital_save(io, state.receiver)?;
    let mut sensor = [0u8; 64];
    sensor[4] = flags;
    sensor[5] = lod;
    sensor[6] = angle;
    finish_packet(&mut sensor, state.receiver, [0x04, 0x84, 0x0a]);
    orbital_write(io, &sensor, |answer| (answer[0] & 0xbf) == 0x04 && answer[3] == 0x0a)?;
    orbital_save(io, state.receiver)?;
    let mut system = [0u8; 64];
    write_le16(&mut system, 4, sleep);
    write_le16(&mut system, 6, sleep);
    system[8] = debounce;
    finish_packet(&mut system, state.receiver, [0x04, 0x86, 0x0e]);
    orbital_write(io, &system, |answer| (answer[0] & 0xbf) == 0x04 && answer[3] == 0x0e)?;
    orbital_save(io, state.receiver)?;
    Ok(())
}

fn apply_v2(io: &mut Io, from: &Settings, to: &Settings, state: &V2State) -> Result<()> {
    let mut stages = state.stages;
    let mut lod = state.lod;
    let mut sensor_changed = false;
    let mut polling = None;
    if to.polling_hz != from.polling_hz {
        let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
        let index = polling_rates(Kind::DmsV2)
            .iter()
            .position(|rate| *rate == hz)
            .ok_or_else(|| Error::Invalid(format!("{hz} Hz")))? as u8;
        polling = Some(index);
    }
    if to.dpi_levels != from.dpi_levels {
        if to.dpi_levels.len() != state.stage_count {
            return Err(Error::Invalid("DPI stage count".into()));
        }
        if state.stages[..state.stage_count].iter().any(|(x, y)| x != y) {
            return Err(Error::Invalid(
                "this Orbital mouse has different X and Y DPI values; its DPI stages are not changed".into(),
            ));
        }
        for (index, dpi) in to.dpi_levels.iter().enumerate() {
            if from.dpi_levels.get(index) == Some(dpi) {
                continue;
            }
            check_dpi(*dpi)?;
            stages[index] = (*dpi, *dpi);
            sensor_changed = true;
        }
    }
    if to.options.get(LIFT_OFF_OPTION) != from.options.get(LIFT_OFF_OPTION) {
        let value =
            to.options.get(LIFT_OFF_OPTION).copied().ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
        lod = u8::try_from(value)
            .ok()
            .filter(|code| *code <= 2)
            .ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
        sensor_changed = true;
    }
    if sensor_changed {
        let mut packet = [0u8; 64];
        packet[4] = u8::from(state.angle_snapping);
        packet[5] = u8::from(state.ripple_control);
        packet[6] = u8::from(state.motion_sync);
        packet[7] = u8::from(state.full_speed);
        packet[8] = u8::from(state.max_speed);
        packet[9] = u8::from(state.lift_down);
        packet[10] = u8::from(state.glass);
        packet[11] = lod;
        packet[12] = state.angle as u8;
        packet[13] = state.active_stage as u8;
        packet[14] = (1u8 << state.stage_count) - 1;
        for (index, (x, y)) in stages.iter().enumerate() {
            write_le16(&mut packet, 15 + index * 4, *x);
            write_le16(&mut packet, 17 + index * 4, *y);
        }
        packet[43..58].copy_from_slice(&state.colors);
        finish_packet(&mut packet, state.receiver, [0x04, 0xbc, 0x02]);
        orbital_write(io, &packet, |answer| (answer[0] & 0xbf) == 0x04 && answer[3] == 0x02)?;
        orbital_save(io, state.receiver)?;
    }
    if let Some(index) = polling {
        let mut packet = [0u8; 64];
        packet[4..6].copy_from_slice(&state.system[0..2]);
        packet[6..8].copy_from_slice(&state.system[0..2]);
        packet[8] = rate_code(index);
        packet[9..20].copy_from_slice(&state.system[5..16]);
        finish_packet(&mut packet, state.receiver, [0x04, 0x90, 0x04]);
        orbital_write(io, &packet, |answer| (answer[0] & 0xbf) == 0x04 && answer[3] == 0x04)?;
        orbital_save(io, state.receiver)?;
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
        let root = std::env::temp_dir().join(format!("perihub-test-orbital-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    struct FakeMouse {
        kind: Kind,
        receiver: bool,
        paired: (u16, u16),
        battery: u8,
        charge_state: u8,
        profile: u8,
        flags: u8,
        angle: i8,
        lod: u8,
        stage_count: usize,
        active_stage: usize,
        stages: [(u16, u16); DPI_STAGES],
        sleep_seconds: u16,
        debounce: u8,
        rate_index: u8,
        sensor_flags: [u8; 7],
        colors: [u8; 15],
        system: [u8; 16],
        sent: Vec<Vec<u8>>,
    }

    fn fill_settings_reply(state: &FakeMouse, reply: &mut [u8]) {
        let mask = (1u8 << state.stage_count) - 1;
        match state.kind {
            Kind::DmsV1 => {
                reply[4] = state.flags;
                reply[5] = rate_code(state.rate_index);
                reply[6] = mask;
                reply[7] = state.active_stage as u8;
                for (index, (x, y)) in state.stages.iter().enumerate() {
                    reply[8 + index * 4..10 + index * 4].copy_from_slice(&x.to_le_bytes());
                    reply[10 + index * 4..12 + index * 4].copy_from_slice(&y.to_le_bytes());
                }
                reply[43] = state.lod;
                reply[44] = state.angle as u8;
                reply[50..52].copy_from_slice(&state.sleep_seconds.to_le_bytes());
                reply[52..54].copy_from_slice(&state.sleep_seconds.to_le_bytes());
                reply[54] = state.debounce;
            }
            Kind::DmsV2 => {
                reply[4..11].copy_from_slice(&state.sensor_flags);
                reply[11] = state.lod;
                reply[12] = state.angle as u8;
                reply[13] = state.active_stage as u8;
                reply[14] = mask;
                for (index, (x, y)) in state.stages.iter().enumerate() {
                    reply[15 + index * 4..17 + index * 4].copy_from_slice(&x.to_le_bytes());
                    reply[17 + index * 4..19 + index * 4].copy_from_slice(&y.to_le_bytes());
                }
                reply[43..58].copy_from_slice(&state.colors);
            }
        }
    }

    fn fake_hid(fake: Arc<Mutex<FakeMouse>>) -> FakeHid {
        FakeHid::new(move |request: &[u8]| {
            let mut state = fake.lock().unwrap();
            assert_eq!(request.len(), 64);
            let sum = request[..63].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
            assert_eq!(request[63], 0xa1u8.wrapping_sub(sum), "checksum");
            state.sent.push(request.to_vec());
            let family = request[0] & 0xbf;
            let routed = request[0] & 0x40 != 0;
            let mut reply = vec![0u8; 64];
            if family == 0x01 && request[3] == 1 && !routed && state.receiver {
                reply[0] = 0x01;
                reply[3] = 1;
                let (vendor, product) = state.paired;
                reply[6..8].copy_from_slice(&vendor.to_le_bytes());
                reply[8..10].copy_from_slice(&product.to_le_bytes());
                return vec![reply];
            }
            if state.receiver {
                assert!(routed, "a receiver request other than the handshake must be routed: {:02x?}", &request[..4]);
            }
            reply[0] = request[0];
            match family {
                0x01 => {
                    reply[2] = 0x81;
                    reply[3] = 1;
                    let (charge_at, percent_at, profile_at) = match state.kind {
                        Kind::DmsV1 => (5, 6, 7),
                        Kind::DmsV2 => (10, 11, 12),
                    };
                    reply[charge_at] = state.charge_state;
                    reply[percent_at] = state.battery;
                    reply[profile_at] = state.profile;
                }
                0x0a => {
                    reply[0] = if state.receiver { 0x4a } else { 0x0a };
                    reply[3] = 1;
                }
                0x04 => match (request[2], request[3]) {
                    (0x81, 1) => {
                        reply[3] = 1;
                        fill_settings_reply(&state, &mut reply);
                    }
                    (0x83, 3) => {
                        reply[3] = 3;
                        reply[4..20].copy_from_slice(&state.system);
                        reply[8] = rate_code(state.rate_index);
                    }
                    (0xb5, 2) => {
                        state.flags = request[4];
                        state.rate_index = decode_rate_index(request[5]).expect("V1 rate code");
                        state.stage_count = count_stages(request[6]);
                        state.active_stage = usize::from(request[7]);
                        for (index, stage) in state.stages.iter_mut().enumerate() {
                            *stage = (le16(request, 8 + index * 4), le16(request, 10 + index * 4));
                        }
                        state.lod = request[43];
                        state.angle = request[44] as i8;
                        state.sleep_seconds = le16(request, 52);
                        state.debounce = request[54];
                        reply[3] = 2;
                    }
                    (0x84, 4) => {
                        state.rate_index = decode_rate_index(request[4]).expect("V1 rate code");
                        reply[3] = 4;
                    }
                    (0x84, 0x0a) => {
                        state.flags = request[4];
                        state.lod = request[5];
                        state.angle = request[6] as i8;
                        reply[3] = 0x0a;
                    }
                    (0x86, 0x0e) => {
                        state.sleep_seconds = le16(request, 4);
                        state.debounce = request[8];
                        reply[3] = 0x0e;
                    }
                    (0xbc, 2) => {
                        state.sensor_flags.copy_from_slice(&request[4..11]);
                        state.lod = request[11];
                        state.angle = request[12] as i8;
                        state.active_stage = usize::from(request[13]);
                        state.stage_count = count_stages(request[14]);
                        for (index, stage) in state.stages.iter_mut().enumerate() {
                            *stage = (le16(request, 15 + index * 4), le16(request, 17 + index * 4));
                        }
                        state.colors.copy_from_slice(&request[43..58]);
                        reply[3] = 2;
                    }
                    (0x90, 4) => {
                        state.system.copy_from_slice(&request[4..20]);
                        state.rate_index = decode_rate_index(request[8]).expect("V2 rate code");
                        reply[3] = 4;
                    }
                    other => panic!("unexpected request {:02x?}", other),
                },
                other => panic!("unexpected family {other:#04x}"),
            }
            vec![reply]
        })
    }

    fn base_mouse(kind: Kind, receiver: bool) -> FakeMouse {
        FakeMouse {
            kind,
            receiver,
            paired: (0x1915, paired_product_id(kind)),
            battery: 82,
            charge_state: 1,
            profile: 2,
            flags: 0x73,
            angle: -5,
            lod: 1,
            stage_count: 3,
            active_stage: 1,
            stages: [(400, 400), (800, 800), (1600, 1600), (3200, 3200), (6400, 6400)],
            sleep_seconds: 300,
            debounce: 4,
            rate_index: 2,
            sensor_flags: [1, 0, 1, 1, 1, 0, 0],
            colors: [10, 20, 30, 40, 50, 60, 70, 80, 90, 11, 22, 33, 44, 55, 66],
            system: [0x2c, 0x01, 0x2c, 0x01, 3, 4, 1, 1, 0, 1, 0, 7, 2, 3, 4, 5],
            sent: Vec::new(),
        }
    }

    #[test]
    fn orbital_packets_checksum_and_route_before_the_checksum() {
        let mut packet = [0u8; 64];
        finish_packet(&mut packet, false, [0x04, 0x81, 0x01]);
        assert_eq!((packet[0], packet[2], packet[3]), (0x04, 0x81, 0x01));
        let sum = packet[..63].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
        assert_eq!(packet[63], 0xa1u8.wrapping_sub(sum));
        let mut routed = [0u8; 64];
        finish_packet(&mut routed, true, [0, 0, 0]);
        assert_eq!(routed[0], 0x40);
        assert_eq!(routed[63], 0x61);
    }

    #[test]
    fn orbital_dms_v2_wired_reads_and_changes_dpi_polling_and_lift_off() {
        let fake = Arc::new(Mutex::new(base_mouse(Kind::DmsV2, false)));
        let hid = fake_hid(fake.clone());
        let model = find(0x1915, 0x080c).expect("Orbital Ghost / Pathfinder V2");
        let mut task = start_for_test(Box::new(hid), model, 0x080c, true, temp("v2-wired")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.firmware.as_deref(), Some("DMS v2 protocol"));
        assert_eq!(task.info.battery.map(|b| (b.level, b.charging)), Some((82, true)));
        assert_eq!(task.info.active_dpi, Some(2));
        assert_eq!(task.info.settings.dpi_levels, vec![400, 800, 1600]);
        assert_eq!(task.info.settings.polling_hz, Some(1000));
        assert_eq!(task.info.settings.options.get(LIFT_OFF_OPTION), Some(&1));
        assert_eq!(task.info.limits.polling_hz, vec![125, 500, 1000, 2000, 4000, 8000]);
        assert_eq!(task.info.limits.dpi.map(|l| (l.min, l.max, l.step)), Some((50, 30_000, 50)));
        let lod = task.info.limits.options.iter().find(|choice| choice.id == LIFT_OFF_OPTION).unwrap();
        assert_eq!(lod.values.iter().map(|(code, _)| *code).collect::<Vec<_>>(), vec![0, 1, 2]);
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[1] = 1200;
        wanted.polling_hz = Some(4000);
        wanted.options.insert(LIFT_OFF_OPTION.into(), 0);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        {
            let state = fake.lock().unwrap();
            assert_eq!(state.sensor_flags, [1, 0, 1, 1, 1, 0, 0], "sensor flags preserved");
            assert_eq!(state.colors, [10, 20, 30, 40, 50, 60, 70, 80, 90, 11, 22, 33, 44, 55, 66]);
            assert_eq!(state.angle, -5);
            assert_eq!(state.sleep_seconds, 300);
            assert_eq!(state.debounce, 4);
            assert_eq!(state.system[4], 5, "4000 Hz written as code 5");
            assert_eq!(
                state.system[5..16].to_vec(),
                vec![4, 1, 1, 0, 1, 0, 7, 2, 3, 4, 5],
                "other system bytes preserved"
            );
        }
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn orbital_dms_v2_receiver_reads_battery_and_routes_every_request() {
        let fake = Arc::new(Mutex::new(base_mouse(Kind::DmsV2, true)));
        {
            let mut state = fake.lock().unwrap();
            state.battery = 64;
            state.charge_state = 0;
            state.rate_index = 5;
            state.lod = 2;
        }
        let hid = fake_hid(fake.clone());
        let model = find(0x1915, 0x080b).expect("Orbital Ghost / Pathfinder V2 receiver");
        let mut task = start_for_test(Box::new(hid), model, 0x080b, true, temp("v2-receiver")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.battery.map(|b| (b.level, b.charging)), Some((64, false)));
        assert_eq!(task.info.settings.polling_hz, Some(8000));
        assert_eq!(task.info.settings.options.get(LIFT_OFF_OPTION), Some(&2));
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[0] = 800;
        wanted.polling_hz = Some(1000);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        {
            let state = fake.lock().unwrap();
            assert_eq!(state.sent[0][0], 0x01, "the handshake is not routed");
            assert!(state.sent[1..].iter().all(|packet| packet[0] & 0x40 != 0), "receiver requests are routed");
        }
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn orbital_dms_v1_receiver_reads_and_changes_dpi_polling_and_lift_off() {
        let fake = Arc::new(Mutex::new(base_mouse(Kind::DmsV1, true)));
        {
            let mut state = fake.lock().unwrap();
            state.battery = 55;
            state.charge_state = 0;
            state.lod = 2;
            state.stage_count = 2;
            state.stages = [(400, 400), (800, 800), (0, 0), (0, 0), (0, 0)];
            state.active_stage = 0;
            state.rate_index = 1;
        }
        let hid = fake_hid(fake.clone());
        let model = find(0x1915, 0x0746).expect("Orbital Pathfinder V1 receiver");
        let mut task = start_for_test(Box::new(hid), model, 0x0746, true, temp("v1-receiver")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.firmware.as_deref(), Some("DMS protocol"));
        assert_eq!(task.info.battery.map(|b| (b.level, b.charging)), Some((55, false)));
        assert_eq!(task.info.active_dpi, Some(1));
        assert_eq!(task.info.settings.dpi_levels, vec![400, 800]);
        assert_eq!(task.info.settings.polling_hz, Some(500));
        assert_eq!(task.info.settings.options.get(LIFT_OFF_OPTION), Some(&2));
        assert_eq!(task.info.limits.polling_hz, vec![125, 500, 1000]);
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[0] = 1600;
        wanted.polling_hz = Some(1000);
        wanted.options.insert(LIFT_OFF_OPTION.into(), 0);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        {
            let state = fake.lock().unwrap();
            assert_eq!(state.flags, 0x73, "V1 sensor flags preserved");
            assert_eq!(state.angle, -5);
            assert_eq!(state.sleep_seconds, 300);
            assert_eq!(state.debounce, 4);
            assert_eq!(state.sent[0][0], 0x01, "the handshake is not routed");
            assert!(state.sent[1..].iter().all(|packet| packet[0] & 0x40 != 0), "receiver requests are routed");
        }
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn orbital_receiver_paired_to_another_mouse_is_left_read_only() {
        let fake = Arc::new(Mutex::new(base_mouse(Kind::DmsV2, true)));
        fake.lock().unwrap().paired = (0x1915, 0x0747);
        let hid = fake_hid(fake);
        let model = find(0x1915, 0x080b).expect("Orbital Ghost / Pathfinder V2 receiver");
        let task = start_for_test(Box::new(hid), model, 0x080b, true, temp("wrong-pair")).unwrap();
        assert!(task.info.problem.is_some(), "a receiver paired to another mouse is read-only");
        assert!(!task.info.editable);
        assert!(task.info.settings.dpi_levels.is_empty());
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn fuzz_orbital_codecs() {
        for raw in 0..=u8::MAX {
            if let Some(index) = decode_rate_index(raw) {
                assert!(index <= 5);
                assert_eq!(decode_rate_index(rate_code(index)), Some(index));
            }
            let stages = count_stages(raw);
            assert!((1..=DPI_STAGES).contains(&stages));
        }
        for index in 0..=5u8 {
            assert_eq!(decode_rate_index(rate_code(index)), Some(index));
        }
        for kind in [Kind::DmsV1, Kind::DmsV2] {
            let rates = polling_rates(kind);
            assert!(!rates.is_empty());
            assert!(rates.iter().all(|hz| POLLING_RATES.contains(hz)));
        }
        let mut seed = 0x0f1e_2d3c_4b5a_6978u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..2000 {
            let mut packet: [u8; 64] = std::array::from_fn(|_| next() as u8);
            let routed = next() & 1 == 0;
            let first = next() as u8;
            let second = next() as u8;
            let third = next() as u8;
            let command = [first, second, third];
            finish_packet(&mut packet, routed, command);
            assert_eq!(packet[0], command[0] | if routed { 0x40 } else { 0 });
            assert_eq!((packet[2], packet[3]), (command[1], command[2]));
            let sum = packet[..63].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
            assert_eq!(packet[63], 0xa1u8.wrapping_sub(sum));
        }
    }
}
