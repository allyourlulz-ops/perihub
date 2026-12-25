//! Keychron Launcher mice on the collections Launcher uses: the 8k collection (`ffc1`), the 1k
//! collection (`8c`), the 4K and 8K Nordic collection (`ff0a`) and the Nape Pro raw HID collection
//! (`ff60`). Facts only, written in PeriHub's own words in `docs/protocols/openmouse-drivers.md`
//! (from OpenMouse mouse-protocol, AGPL-3.0, clean-room: no code copied). No pairing commands.

use std::time::Duration;

use super::super::{Choice, Command, DpiLimits, Effect, Io, Reading, Settings};
use crate::error::{Error, Result};

const DPI_STAGES: usize = 5;
const POLLING_RATES: [u16; 6] = [125, 500, 1000, 2000, 4000, 8000];
const NAPE_POLLING_RATES: [u16; 7] = [8000, 4000, 2000, 1000, 500, 250, 125];
const TIMEOUT_8K: Duration = Duration::from_millis(1200);
const TIMEOUT_4K: Duration = Duration::from_millis(1500);
const TIMEOUT_NORDIC: Duration = Duration::from_millis(1000);
const TIMEOUT_NAPE: Duration = Duration::from_millis(1200);
const LIFT_OFF_OPTION: &str = "lift_off";

const LOD_1_2: &[(u8, &str)] = &[(1, "1 mm"), (2, "2 mm")];
const LOD_8K: &[(u8, &str)] = &[(3, "0.7 mm"), (1, "1 mm"), (2, "2 mm")];
const LOD_NORDIC: &[(u8, &str)] = &[(0, "0.7 mm"), (1, "1 mm"), (2, "2 mm")];

/// Keychron's shared command bytes on the 8k and 1k collections.
const SET_DPI: u8 = 0x40;
const SET_POLLING: u8 = 0x41;
const SET_SENSOR: u8 = 0x42;
const SET_VERSION: u8 = 0x02;
const SET_POLLING_SETS: u8 = 0x4a;
const SET_READ_POLLING_SETS: u8 = 0x4b;
const ACK: u8 = 0xe4;

#[derive(Clone, Copy)]
pub(super) enum Kind {
    EightK,
    OneK,
    FourK,
    EightKNordic,
    Nape,
}

#[derive(Clone, Copy)]
struct ModelFacts {
    dpi_min: u16,
    dpi_max: u16,
    dpi_step: u16,
    max_polling: u16,
    lod: &'static [(u8, &'static str)],
}

const fn facts(dpi_min: u16, dpi_max: u16, max_polling: u16, lod: &'static [(u8, &'static str)]) -> ModelFacts {
    ModelFacts { dpi_min, dpi_max, dpi_step: 50, max_polling, lod }
}

fn model_facts(product_id: u16) -> Option<ModelFacts> {
    Some(match product_id {
        0xd033 | 0xd035 | 0xd059 | 0xd036 | 0xd03b | 0xd03d | 0xd03f | 0xd043 | 0xd044 => {
            facts(100, 26_000, 1000, LOD_1_2)
        }
        0xd060 => facts(100, 26_000, 1000, LOD_8K),
        0xd04f | 0xd064 | 0xd067 => facts(50, 12_000, 1000, &[]),
        0xd04d => facts(50, 26_000, 1000, LOD_1_2),
        0xd056 | 0xd048 | 0xd049 | 0xd050 | 0xd051 | 0xd052 | 0xd053 | 0xd054 | 0xd055 => {
            facts(50, 30_000, 8000, LOD_8K)
        }
        0xd076 => facts(50, 26_000, 8000, LOD_1_2),
        0xd040 | 0xd046 | 0xd03c | 0xd037 | 0xd041 | 0xd045 => facts(100, 26_000, 4000, LOD_1_2),
        0xd077 | 0x2801 | 0xd05b | 0xd078 => facts(100, 30_000, 8000, LOD_NORDIC),
        0x0440 | 0xd026 | 0xd029 => facts(50, 4000, 8000, &[]),
        _ => return None,
    })
}

fn receiver_pid(product_id: u16) -> bool {
    matches!(product_id, 0xd024 | 0xd026 | 0xd027 | 0xd028 | 0xd029 | 0xd030 | 0xd031 | 0xd05a)
}

fn le16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn write_le16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn firmware_nibbles(major: u8, nibbles: u8) -> Option<String> {
    Some(format!("v{major}.{}.{}", nibbles >> 4, nibbles & 0x0f))
}

fn launcher_firmware(payload: &[u8]) -> Option<String> {
    if payload.len() < 2 {
        return None;
    }
    let len = usize::from(payload[1]).min(payload.len().saturating_sub(2));
    let text: String =
        payload[2..2 + len].iter().copied().filter(|b| (0x20..0x7f).contains(b)).map(char::from).collect();
    let text = text.trim();
    (!text.is_empty()).then(|| if text.starts_with('v') { text.to_string() } else { format!("v{text}") })
}

#[derive(Clone, Copy)]
struct KcSettings {
    levels: [u8; 3],
    stages: [u16; DPI_STAGES],
    stage_count: usize,
    lod: u8,
    ripple: bool,
    angle: bool,
    motion_sync: bool,
    scroll_reversed: bool,
}

fn parse_settings(payload: &[u8]) -> Option<KcSettings> {
    if payload.len() < 18 {
        return None;
    }
    let stage_count = match payload[16] {
        0 => DPI_STAGES,
        n => usize::from(n).min(DPI_STAGES),
    };
    let mut stages = [0u16; DPI_STAGES];
    for (i, stage) in stages.iter_mut().enumerate() {
        *stage = le16(payload, 5 + i * 2);
    }
    let flags = payload[15];
    Some(KcSettings {
        levels: [payload[2], payload[3], payload[4]],
        stages,
        stage_count: stage_count.max(1),
        lod: flags & 0x03,
        ripple: flags & 0x04 != 0,
        angle: flags & 0x08 != 0,
        motion_sync: flags & 0x10 != 0,
        scroll_reversed: flags & 0x40 != 0,
    })
}

fn active_stage(settings: &KcSettings, work_mode: u8) -> usize {
    let conn = usize::from(work_mode.min(2));
    usize::from(settings.levels[conn] & 0x0f).min(settings.stage_count - 1)
}

fn active_gear(settings: &KcSettings, work_mode: u8) -> u8 {
    (settings.levels[usize::from(work_mode.min(2))] >> 4) & 0x0f
}

fn encode_dpi(levels: [u8; 3], stages: &[u16; DPI_STAGES], count: u8) -> [u8; 20] {
    let mut p = [0u8; 20];
    p[0] = SET_DPI;
    p[1..4].copy_from_slice(&levels);
    for (i, dpi) in stages.iter().enumerate() {
        write_le16(&mut p, 4 + i * 2, *dpi);
    }
    p[14] = count;
    p
}

fn encode_sensor(settings: &KcSettings, lod: u8, max_speed: Option<bool>, lod_level: Option<u8>) -> [u8; 20] {
    let mut p = [0u8; 20];
    p[0] = SET_SENSOR;
    p[1] = lod;
    p[2] = if settings.ripple { 1 } else { 2 };
    p[3] = if settings.angle { 1 } else { 2 };
    p[4] = if settings.motion_sync { 1 } else { 2 };
    p[6] = if settings.scroll_reversed { 2 } else { 1 };
    if let Some(on) = max_speed {
        p[8] = if on { 2 } else { 1 };
    }
    if let Some(level) = lod_level {
        p[11] = level;
    }
    p
}

fn add_lift_off(reading: &mut Reading, choices: &[(u8, &'static str)], current: u8) {
    if choices.iter().any(|(code, _)| *code == current) {
        reading.settings.options.insert(LIFT_OFF_OPTION.into(), u16::from(current));
        reading.limits.options.push(Choice {
            id: LIFT_OFF_OPTION,
            label: "Lift-off distance",
            values: choices.iter().map(|(code, label)| (u16::from(*code), (*label).to_string())).collect(),
        });
    }
}

fn check_lift_off(choices: &[(u8, &'static str)], value: u16) -> Result<u8> {
    u8::try_from(value)
        .ok()
        .filter(|code| choices.iter().any(|(c, _)| c == code))
        .ok_or_else(|| Error::Invalid("lift-off distance".into()))
}

const fn command(prefix: &'static [u8], effect: Effect, name: &'static str) -> Command {
    Command { prefix, at: 0, effect, name }
}

fn command_list(list: &[(&'static [u8], Effect, &'static str)]) -> Vec<Command> {
    list.iter().map(|(prefix, effect, name)| command(prefix, *effect, name)).collect()
}

fn finish_packet(packet: &mut [u8; 64], routed: bool, command: [u8; 3]) {
    packet[0] = command[0];
    packet[2] = command[1];
    packet[3] = command[2];
    if routed {
        packet[0] |= 0x40;
    }
    let sum = packet[..63].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    packet[63] = 0xa1u8.wrapping_sub(sum);
}

// ── The 8k and 1k settings layout ────────────────────────────────────────────────────────────────

#[derive(Clone)]
struct Kc1kState {
    settings: KcSettings,
    model: ModelFacts,
    lod_choices: Vec<(u8, &'static str)>,
    supported_polling: Vec<u16>,
}

#[derive(Clone, Copy)]
struct Kc8kPollingSet {
    level: u8,
    count: usize,
    table: [u8; 6],
}

fn eight_k_rate(polling: &Kc8kPollingSet) -> Option<u16> {
    polling.table.get(usize::from(polling.level)).and_then(|index| POLLING_RATES.get(usize::from(*index))).copied()
}

fn one_k_rate(gear: u8) -> Option<u16> {
    [125u16, 500, 1000].get(usize::from(gear)).copied()
}

fn nordic_rate(gears: KcNordicGears) -> Option<u16> {
    gears.rates.get(usize::from(gears.level)).and_then(|index| POLLING_RATES.get(usize::from(*index))).copied()
}

#[derive(Clone)]
struct Kc8kState {
    settings: KcSettings,
    model: ModelFacts,
    dpi_limits: DpiLimits,
    polling_gears: bool,
    polling: Kc8kPollingSet,
    polling_sets: Option<[Kc8kPollingSet; 2]>,
    polling_selected: usize,
    max_speed: bool,
    lod_level_mode: bool,
    lod_choices: Vec<(u8, &'static str)>,
}

#[derive(Clone)]
struct Kc4kState {
    receiver: bool,
    flags: u8,
    polling_index: u8,
    stage_count: usize,
    active_stage: usize,
    stages: [(u16, u16); DPI_STAGES],
    lod: u8,
    sleep_seconds: u16,
    debounce: u8,
}

#[derive(Clone, Copy)]
struct KcNordicGears {
    level: u8,
    count: usize,
    rates: [u8; 6],
}

#[derive(Clone)]
struct KcNordicSensor {
    angle_snapping: bool,
    ripple_control: bool,
    motion_sync: bool,
    max_speed: bool,
    reserved: [u8; 3],
    lod: u8,
    angle: i8,
    active_stage: usize,
    stage_count: usize,
    stages: [(u16, u16); DPI_STAGES],
    colors: [u8; 15],
}

#[derive(Clone)]
struct KcNordicState {
    receiver: bool,
    separate_rates: bool,
    gears: [KcNordicGears; 2],
    sleep_seconds: u16,
    ble_sleep_seconds: u16,
    debounce: u8,
    reserved: [u8; 10],
    sensor: KcNordicSensor,
}

#[derive(Clone)]
enum State {
    EightK(Kc8kState),
    OneK(Kc1kState),
    FourK(Kc4kState),
    Nordic(KcNordicState),
    Nape,
}

pub(super) struct Driver {
    kind: Kind,
    product_id: u16,
    state: Option<State>,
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
            Kind::EightK => vec![
                command(&[0xb3, 0x04], Effect::Read, "read firmware"),
                command(&[0xb3, 0x06], Effect::Read, "read settings"),
                command(&[0xb5, 0x02], Effect::Read, "read protocol version"),
                command(&[0xb5, 0x4b], Effect::Read, "read polling rate sets"),
                command(&[0xb5, 0x40], Effect::Change, "set DPI stages"),
                command(&[0xb5, 0x41], Effect::Change, "set polling rate"),
                command(&[0xb5, 0x42], Effect::Change, "set sensor settings"),
                command(&[0xb5, 0x4a], Effect::Change, "set polling rate sets"),
            ],
            Kind::OneK => vec![
                command(&[0x51, 0x04], Effect::Read, "read firmware"),
                command(&[0x51, 0x06], Effect::Read, "read identity and battery"),
                command(&[0x51, 0x07], Effect::Read, "read settings"),
                command(&[0x51, 0x40], Effect::Change, "set DPI stages"),
                command(&[0x51, 0x41], Effect::Change, "set polling rate"),
                command(&[0x51, 0x42], Effect::Change, "set sensor settings"),
            ],
            Kind::FourK => command_list(&[
                (&[0x00, 0x00, 0x81, 0x00], Effect::Read, "read version"),
                (&[0x01, 0x00, 0x81, 0x01], Effect::Read, "read power"),
                (&[0x04, 0x00, 0x81, 0x01], Effect::Read, "read settings"),
                (&[0x04, 0x00, 0xb5, 0x02], Effect::Change, "write settings"),
                (&[0x0a, 0x00, 0x81, 0x01], Effect::Change, "save settings"),
                (&[0x40, 0x00, 0x81, 0x00], Effect::Read, "read version (receiver)"),
                (&[0x41, 0x00, 0x81, 0x01], Effect::Read, "read power (receiver)"),
                (&[0x44, 0x00, 0x81, 0x01], Effect::Read, "read settings (receiver)"),
                (&[0x44, 0x00, 0xb5, 0x02], Effect::Change, "write settings (receiver)"),
                (&[0x4a, 0x00, 0x81, 0x01], Effect::Change, "save settings (receiver)"),
            ]),
            Kind::EightKNordic => command_list(&[
                (&[0x00, 0x00, 0x81, 0x00], Effect::Read, "read version"),
                (&[0x01, 0x00, 0x81, 0x01], Effect::Read, "read status and power"),
                (&[0x04, 0x00, 0x81, 0x01], Effect::Read, "read sensor settings"),
                (&[0x04, 0x00, 0x83, 0x03], Effect::Read, "read system settings"),
                (&[0x04, 0x00, 0xbc, 0x02], Effect::Change, "write sensor settings"),
                (&[0x04, 0x00, 0x98, 0x04], Effect::Change, "write system settings"),
                (&[0x04, 0x00, 0xa0, 0x04], Effect::Change, "write system settings (two rate sets)"),
                (&[0x0a, 0x00, 0x81, 0x01], Effect::Change, "save settings"),
                (&[0x40, 0x00, 0x81, 0x00], Effect::Read, "read version (receiver)"),
                (&[0x41, 0x00, 0x81, 0x01], Effect::Read, "read status and power (receiver)"),
                (&[0x44, 0x00, 0x81, 0x01], Effect::Read, "read sensor settings (receiver)"),
                (&[0x44, 0x00, 0x83, 0x03], Effect::Read, "read system settings (receiver)"),
                (&[0x44, 0x00, 0xbc, 0x02], Effect::Change, "write sensor settings (receiver)"),
                (&[0x44, 0x00, 0x98, 0x04], Effect::Change, "write system settings (receiver)"),
                (&[0x44, 0x00, 0xa0, 0x04], Effect::Change, "write system settings (two rate sets, receiver)"),
                (&[0x4a, 0x00, 0x81, 0x01], Effect::Change, "save settings (receiver)"),
            ]),
            Kind::Nape => vec![
                command(&[0xa1], Effect::Read, "read firmware"),
                command(&[0xa7, 0x0d], Effect::Read, "read polling rate"),
                command(&[0xa7, 0x20], Effect::Read, "read orientation"),
                command(&[0xa7, 0x21], Effect::Read, "read DPI stage"),
                command(&[0xa7, 0x24], Effect::Read, "read DPI value"),
                command(&[0xa7, 0x31], Effect::Read, "read battery"),
                command(&[0xa7, 0x36], Effect::Read, "read custom DPI"),
                command(&[0xa7, 0x0e], Effect::Change, "set polling rate"),
                command(&[0xa7, 0x22], Effect::Change, "select DPI stage"),
                command(&[0xa7, 0x23], Effect::Change, "set DPI value"),
                command(&[0xa7, 0x37], Effect::Change, "set custom DPI"),
            ],
        }
    }

    pub(super) fn read(&mut self, io: &mut Io) -> Result<Reading> {
        match self.kind {
            Kind::EightK => self.read_8k(io),
            Kind::OneK => self.read_1k(io),
            Kind::FourK => self.read_4k(io),
            Kind::EightKNordic => self.read_nordic(io),
            Kind::Nape => self.read_nape(io),
        }
    }

    pub(super) fn apply(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        match self.kind {
            Kind::EightK => self.apply_8k(io, from, to),
            Kind::OneK => self.apply_1k(io, from, to),
            Kind::FourK => self.apply_4k(io, from, to),
            Kind::EightKNordic => self.apply_nordic(io, from, to),
            Kind::Nape => self.apply_nape(io, from, to),
        }
    }
}

// ── 8k collection (0xffc1): 63-byte reports 0xb3/0xb4 and 20-byte reports 0xb5/0xb6 ──────────────

fn kc8k_query(io: &mut Io, command: u8, args: &[u8]) -> Result<Vec<u8>> {
    let mut frame = [0u8; 64];
    frame[0] = 0xb3;
    frame[1] = command;
    for (i, byte) in args.iter().enumerate().take(61) {
        frame[2 + i] = *byte;
    }
    let mut reply = [0u8; 64];
    io.numbered_output_exchange(&frame, &mut reply, TIMEOUT_8K, |a| a.len() == 64 && a[0] == 0xb4 && a[1] == command)?;
    Ok(reply[1..].to_vec())
}

fn kc8k_query_settings(io: &mut Io, command: u8, args: &[u8]) -> Result<Vec<u8>> {
    let mut frame = [0u8; 21];
    frame[0] = 0xb5;
    frame[1] = command;
    for (i, byte) in args.iter().enumerate().take(19) {
        frame[2 + i] = *byte;
    }
    let mut reply = [0u8; 21];
    io.numbered_output_exchange(&frame, &mut reply, TIMEOUT_8K, |a| a.len() == 21 && a[0] == 0xb6 && a[1] == command)?;
    Ok(reply[1..].to_vec())
}

fn kc8k_write_settings(io: &mut Io, payload: &[u8; 20]) -> Result<()> {
    let mut frame = [0u8; 21];
    frame[0] = 0xb5;
    frame[1..].copy_from_slice(payload);
    let command = payload[0];
    let mut reply = [0u8; 21];
    io.numbered_output_exchange(&frame, &mut reply, TIMEOUT_8K, |a| {
        a.len() == 21 && a[0] == 0xb6 && (a[1] == command || (a[1] == ACK && a[3] == command))
    })?;
    if reply[1] == ACK && reply[2] != 0 {
        return Err(Error::Protocol(format!("the Keychron mouse rejected command {command:#04x} (code {})", reply[2])));
    }
    Ok(())
}

impl Driver {
    fn read_8k(&mut self, io: &mut Io) -> Result<Reading> {
        let fallback_mode = u8::from(receiver_pid(self.product_id));
        let version = kc8k_query_settings(io, SET_VERSION, &[fallback_mode]).ok();
        let work_mode = version.as_ref().filter(|v| v.len() > 9).map_or(fallback_mode, |v| v[9] & 0x07);
        let ascii = kc8k_query(io, 0x04, &[work_mode]).ok().and_then(|p| launcher_firmware(&p));
        let mut firmware = ascii;
        if firmware.is_none()
            && let Some(v) = &version
            && v.len() > 8
        {
            firmware = firmware_nibbles(v[8], v[7]);
        }
        let protocol = version.as_ref().filter(|v| v.len() > 2).map_or(0, |v| u16::from_le_bytes([v[1], v[2]]));
        let status = kc8k_query(io, 0x06, &[])?;
        if status.len() < 62 {
            return Err(Error::Protocol("short Keychron 8k status".into()));
        }
        let settings = parse_settings(&status).ok_or_else(|| Error::Protocol("short Keychron 8k settings".into()))?;
        let flags = if protocol >= 6
            && let Some(v) = &version
            && v.len() > 15
        {
            [v[11], v[12], v[13], v[15]]
        } else {
            [status[26], status[53], status[60], 0]
        };
        let dpi_limits_flag = flags[0] & 0x08 != 0;
        let polling_gears = flags[0] & 0x10 != 0;
        let separate_polling = flags[2] & 0x02 != 0;
        let lod_level_mode = flags[3] & 0x10 != 0;
        let known_model = model_facts(self.product_id);
        let model = known_model.unwrap_or_else(|| facts(100, 26_000, 1000, LOD_8K));
        let mut reading = Reading { firmware, ..Default::default() };
        if status[19] & 0x7f <= 100 {
            reading.battery = Some((status[19] & 0x7f, status[19] & 0x80 != 0));
        }
        let stage_count = settings.stage_count;
        let active = active_stage(&settings, work_mode);
        reading.active_dpi = Some((active + 1) as u8);
        reading.settings.dpi_levels = settings.stages[..stage_count].to_vec();
        let max_dpi = if dpi_limits_flag {
            let reported = le16(&status, 40);
            if reported > model.dpi_min { reported } else { model.dpi_max }
        } else {
            model.dpi_max
        };
        let step = if dpi_limits_flag && status[42] > 0 { u16::from(status[42]) } else { model.dpi_step };
        let dpi_limits = DpiLimits { min: model.dpi_min, max: max_dpi, step };
        reading.limits.dpi = Some(dpi_limits);

        let (polling_sets, polling_selected, polling) = if separate_polling {
            let reply = kc8k_query_settings(io, SET_READ_POLLING_SETS, &[])?;
            let parse = |set: usize| -> Kc8kPollingSet {
                let level = reply.get(1 + set).copied().unwrap_or(0);
                let raw_count = reply.get(3 + set).copied().unwrap_or(0);
                let count = if raw_count == 0 { 6 } else { usize::from(raw_count.min(6)) };
                let mut table = [0u8; 6];
                for (i, byte) in table.iter_mut().enumerate() {
                    *byte = reply.get(5 + set * 6 + i).copied().unwrap_or(0);
                }
                Kc8kPollingSet { level: level.min(count.saturating_sub(1) as u8), count, table }
            };
            let sets = [parse(0), parse(1)];
            let selected = usize::from(work_mode == 1);
            (Some(sets), selected, sets[selected])
        } else {
            let count = match status[49] {
                0 => 6,
                n => usize::from(n.min(6)),
            };
            let mut table = [0u8; 6];
            table.copy_from_slice(&status[43..49]);
            let level = active_gear(&settings, work_mode).min(count.saturating_sub(1) as u8);
            (None, 0, Kc8kPollingSet { level, count, table })
        };
        let active_rate = eight_k_rate(&polling);
        let mut supported: Vec<u16> = if active_rate.is_none() {
            Vec::new()
        } else if polling_gears && known_model.is_some() {
            POLLING_RATES.iter().copied().filter(|rate| *rate <= model.max_polling).collect()
        } else {
            polling
                .table
                .iter()
                .take(polling.count)
                .filter_map(|index| POLLING_RATES.get(usize::from(*index)).copied())
                .collect()
        };
        supported.sort_unstable();
        supported.dedup();
        if supported.is_empty()
            && let Some(rate) = active_rate
        {
            supported.push(rate);
        }
        reading.settings.polling_hz = active_rate;
        reading.limits.polling_hz = supported;

        let lod_level = status[61] & 0x0f;
        let lod_count = usize::from(status[61] >> 4);
        let mut lod_choices: Vec<(u8, &'static str)> = model.lod.to_vec();
        if lod_level_mode {
            lod_choices.sort_by_key(|(code, _)| *code);
            if lod_count > 0 {
                lod_choices.truncate(lod_count);
            }
        }
        let lod_current = if lod_level_mode { lod_level } else { settings.lod };
        add_lift_off(&mut reading, &lod_choices, lod_current);
        let max_speed = status[52] & 0x01 != 0;
        self.state = Some(State::EightK(Kc8kState {
            settings,
            model,
            dpi_limits,
            polling_gears,
            polling,
            polling_sets,
            polling_selected,
            max_speed,
            lod_level_mode,
            lod_choices,
        }));
        Ok(reading)
    }

    fn apply_8k(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        let State::EightK(state) = self
            .state
            .as_ref()
            .cloned()
            .ok_or_else(|| Error::Invalid("the Keychron mouse was not read first".into()))?
        else {
            return Err(Error::Invalid("not a Keychron 8k mouse".into()));
        };
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            let rate_index =
                POLLING_RATES.iter().position(|rate| *rate == hz).ok_or_else(|| Error::Invalid(format!("{hz} Hz")))?
                    as u8;
            let mut next = state.polling;
            let gear = next.table[..next.count.min(6)].iter().position(|index| *index == rate_index);
            if let Some(gear) = gear {
                next.level = gear as u8;
            } else if state.polling_gears && known_supported(&state).contains(&hz) {
                let level = usize::from(next.level).min(next.count.saturating_sub(1));
                if level < 6 {
                    next.table[level] = rate_index;
                }
            } else {
                return Err(Error::Invalid(format!("{hz} Hz")));
            }
            let mut packet = [0u8; 20];
            if let Some(sets) = &state.polling_sets {
                let mut all = *sets;
                all[state.polling_selected] = next;
                packet[0] = SET_POLLING_SETS;
                for (index, set) in all.iter().enumerate() {
                    packet[1 + index] = set.level;
                    packet[3 + index] = set.count as u8;
                    let start = 5 + index * 6;
                    packet[start..start + 6].copy_from_slice(&set.table);
                }
            } else {
                packet[0] = SET_POLLING;
                packet[1] = next.level;
                packet[2] = next.level;
                let count = next.count.min(6);
                packet[3..3 + count].copy_from_slice(&next.table[..count]);
                packet[9] = count as u8;
            }
            kc8k_write_settings(io, &packet)?;
        }
        if to.dpi_levels != from.dpi_levels {
            if to.dpi_levels.len() != state.settings.stage_count {
                return Err(Error::Invalid("DPI stage count".into()));
            }
            let mut stages = state.settings.stages;
            for (index, dpi) in to.dpi_levels.iter().enumerate() {
                if from.dpi_levels.get(index) == Some(dpi) {
                    continue;
                }
                if !state.dpi_limits.accepts(*dpi) {
                    return Err(Error::Invalid(format!("{dpi} DPI")));
                }
                stages[index] = *dpi;
            }
            let packet = encode_dpi(state.settings.levels, &stages, state.settings.stage_count as u8);
            kc8k_write_settings(io, &packet)?;
        }
        if to.options.get(LIFT_OFF_OPTION) != from.options.get(LIFT_OFF_OPTION) {
            let value =
                to.options.get(LIFT_OFF_OPTION).copied().ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
            let code = check_lift_off(&state.lod_choices, value)?;
            let (lod, lod_level) = if state.lod_level_mode { (0, code) } else { (code, 0) };
            let packet = encode_sensor(&state.settings, lod, Some(state.max_speed), Some(lod_level));
            kc8k_write_settings(io, &packet)?;
        }
        Ok(())
    }
}

fn known_supported(state: &Kc8kState) -> Vec<u16> {
    let mut rates: Vec<u16> = POLLING_RATES.iter().copied().filter(|rate| *rate <= state.model.max_polling).collect();
    rates.sort_unstable();
    rates.dedup();
    rates
}

// ── 1k collection (0x8c): feature reports 0x51 (20 bytes) ───────────────────────────────────────

fn kc1k_send(io: &mut Io, payload: &[u8; 20]) -> Result<()> {
    let mut frame = [0u8; 21];
    frame[0] = 0x51;
    frame[1..].copy_from_slice(payload);
    io.send_numbered(&frame)
}

fn kc1k_read_answer(io: &mut Io, receiver: bool) -> Option<Vec<u8>> {
    let mut buf = [0u8; 21];
    for attempt in 0..5 {
        if attempt > 0 || receiver {
            std::thread::sleep(if attempt > 0 { Duration::from_millis(50) } else { Duration::from_millis(200) });
        }
        if io.read_numbered(0x51, &mut buf).is_ok() && buf[0] == 0x51 {
            return Some(buf[1..].to_vec());
        }
    }
    None
}

fn kc1k_query(io: &mut Io, payload: &[u8; 20], receiver: bool) -> Result<Vec<u8>> {
    kc1k_send(io, payload)?;
    let answer = kc1k_read_answer(io, receiver).ok_or(Error::Timeout)?;
    if answer.first().copied() != Some(payload[0]) {
        return Err(Error::Protocol("the Keychron mouse answered another command".into()));
    }
    Ok(answer)
}

fn kc1k_write(io: &mut Io, payload: &[u8; 20], receiver: bool) -> Result<()> {
    kc1k_send(io, payload)?;
    let _ = kc1k_read_answer(io, receiver);
    Ok(())
}

impl Driver {
    fn read_1k(&mut self, io: &mut Io) -> Result<Reading> {
        let receiver = receiver_pid(self.product_id);
        let identity = {
            let mut payload = [0u8; 20];
            payload[0] = 0x06;
            kc1k_query(io, &payload, receiver).ok()
        };
        let mut firmware = {
            let mut payload = [0u8; 20];
            payload[0] = 0x04;
            kc1k_query(io, &payload, receiver).ok().and_then(|p| launcher_firmware(&p))
        };
        let work_mode = identity.as_ref().filter(|v| v.len() > 9).map_or(u8::from(receiver), |v| v[9] & 0x07);
        if firmware.is_none()
            && let Some(v) = &identity
            && v.len() > 8
        {
            firmware = firmware_nibbles(v[8], v[7]);
        }
        let mut payload = [0u8; 20];
        payload[0] = 0x07;
        let status = kc1k_query(io, &payload, receiver)?;
        let settings = parse_settings(&status).ok_or_else(|| Error::Protocol("short Keychron 1k settings".into()))?;
        let model = model_facts(self.product_id).unwrap_or_else(|| facts(100, 26_000, 1000, LOD_8K));
        let mut reading = Reading { firmware, ..Default::default() };
        if let Some(v) = &identity
            && v.len() > 11
        {
            let percent = v[10];
            let state = v[11] & 0x03;
            if percent <= 100 {
                reading.battery = Some((percent, matches!(state, 1..=2)));
            }
        }
        let active = active_stage(&settings, work_mode);
        reading.active_dpi = Some((active + 1) as u8);
        reading.settings.dpi_levels = settings.stages[..settings.stage_count].to_vec();
        reading.limits.dpi = Some(DpiLimits { min: model.dpi_min, max: model.dpi_max, step: model.dpi_step });
        let gear = active_gear(&settings, work_mode);
        let rate = one_k_rate(gear);
        reading.settings.polling_hz = rate;
        let supported_polling = if rate.is_some() { vec![125, 500, 1000] } else { Vec::new() };
        reading.limits.polling_hz = supported_polling.clone();
        let lod_choices: Vec<(u8, &'static str)> = model.lod.to_vec();
        add_lift_off(&mut reading, &lod_choices, settings.lod);
        self.state = Some(State::OneK(Kc1kState { settings, model, lod_choices, supported_polling }));
        Ok(reading)
    }

    fn apply_1k(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        let State::OneK(state) = self
            .state
            .as_ref()
            .cloned()
            .ok_or_else(|| Error::Invalid("the Keychron mouse was not read first".into()))?
        else {
            return Err(Error::Invalid("not a Keychron 1k mouse".into()));
        };
        let receiver = receiver_pid(self.product_id);
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            let gear = state
                .supported_polling
                .iter()
                .position(|rate| *rate == hz)
                .ok_or_else(|| Error::Invalid(format!("{hz} Hz")))?;
            let mut packet = [0u8; 20];
            packet[0] = SET_POLLING;
            packet[1] = gear as u8;
            packet[2] = gear as u8;
            packet[3] = 0;
            packet[4] = 1;
            packet[5] = 2;
            kc1k_write(io, &packet, receiver)?;
        }
        if to.dpi_levels != from.dpi_levels {
            if to.dpi_levels.len() != state.settings.stage_count {
                return Err(Error::Invalid("DPI stage count".into()));
            }
            let limits = DpiLimits { min: state.model.dpi_min, max: state.model.dpi_max, step: state.model.dpi_step };
            let mut stages = state.settings.stages;
            for (index, dpi) in to.dpi_levels.iter().enumerate() {
                if from.dpi_levels.get(index) == Some(dpi) {
                    continue;
                }
                if !limits.accepts(*dpi) {
                    return Err(Error::Invalid(format!("{dpi} DPI")));
                }
                stages[index] = *dpi;
            }
            let packet = encode_dpi(state.settings.levels, &stages, state.settings.stage_count as u8);
            kc1k_write(io, &packet, receiver)?;
        }
        if to.options.get(LIFT_OFF_OPTION) != from.options.get(LIFT_OFF_OPTION) {
            let value =
                to.options.get(LIFT_OFF_OPTION).copied().ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
            let code = check_lift_off(&state.lod_choices, value)?;
            let packet = encode_sensor(&state.settings, code, None, None);
            kc1k_write(io, &packet, receiver)?;
        }
        Ok(())
    }
}

// ── 4K collection (0xff0a): 64-byte report 0 with checksum 0xa1 - sum ────────────────────────────

fn kc4k_exchange(io: &mut Io, command: [u8; 3], routed: bool, strict: bool) -> Result<[u8; 64]> {
    let mut packet = [0u8; 64];
    finish_packet(&mut packet, routed, command);
    let mut reply = [0u8; 64];
    io.output_exchange(&packet, &mut reply, TIMEOUT_4K, |answer| {
        if strict {
            answer[0] == command[0] && answer[3] == command[2]
        } else {
            (answer[0] & 0xbf) == command[0] && answer[3] == command[2]
        }
    })?;
    Ok(reply)
}

impl Driver {
    fn read_4k(&mut self, io: &mut Io) -> Result<Reading> {
        let receiver = !matches!(self.product_id, 0xd040 | 0xd046 | 0xd03c | 0xd037 | 0xd041 | 0xd045);
        let handshake = kc4k_exchange(io, [0x01, 0x81, 0x01], false, true)?;
        if (handshake[6] == 0x34 && handshake[7] == 0x34) || (handshake[6] == 0x2d && handshake[7] == 0x36) {
            self.state = None;
            return Ok(Reading {
                problem: Some("this Keychron device uses the 8K Nordic protocol".into()),
                ..Default::default()
            });
        }
        let firmware =
            kc4k_exchange(io, [0x00, 0x81, 0x00], receiver, false).ok().and_then(|v| firmware_nibbles(v[9], v[8]));
        let bytes = kc4k_exchange(io, [0x04, 0x81, 0x01], receiver, false)?;
        let power = kc4k_exchange(io, [0x01, 0x81, 0x01], receiver, false)?;
        let flags = bytes[4];
        let raw_polling = bytes[5];
        if raw_polling > 5 {
            return Ok(Reading {
                firmware,
                problem: Some(format!("unexpected Keychron polling code {raw_polling}")),
                ..Default::default()
            });
        }
        let polling_index = raw_polling.saturating_sub(1);
        let mut stage_count = 0usize;
        let mut mask = bytes[6];
        while mask != 0 {
            stage_count += usize::from(mask & 1);
            mask >>= 1;
        }
        let stage_count = if stage_count == 0 { DPI_STAGES } else { stage_count.min(DPI_STAGES) };
        let active = usize::from(bytes[7]).min(stage_count - 1);
        let mut stages = [(0u16, 0u16); DPI_STAGES];
        for (index, stage) in stages.iter_mut().enumerate() {
            *stage = (le16(&bytes, 8 + index * 4), le16(&bytes, 10 + index * 4));
        }
        let lod = bytes[43];
        let sleep_seconds = le16(&bytes, 52);
        let debounce = bytes[54];
        let mut reading = Reading { firmware, ..Default::default() };
        let percentage = power[6];
        let state = power[5];
        if percentage <= 100 {
            reading.battery = Some((percentage, matches!(state, 1..=3)));
        }
        reading.active_dpi = Some((active + 1) as u8);
        reading.settings.dpi_levels = stages[..stage_count].iter().map(|(x, _)| *x).collect();
        reading.limits.dpi = Some(DpiLimits { min: 100, max: 26_000, step: 50 });
        reading.settings.polling_hz = Some(POLLING_RATES[usize::from(polling_index)]);
        reading.limits.polling_hz = vec![125, 500, 1000, 2000, 4000];
        add_lift_off(&mut reading, LOD_1_2, lod);
        self.state = Some(State::FourK(Kc4kState {
            receiver,
            flags,
            polling_index,
            stage_count,
            active_stage: active,
            stages,
            lod,
            sleep_seconds,
            debounce,
        }));
        Ok(reading)
    }

    fn apply_4k(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        let State::FourK(state) = self
            .state
            .as_ref()
            .cloned()
            .ok_or_else(|| Error::Invalid("the Keychron mouse was not read first".into()))?
        else {
            return Err(Error::Invalid("not a Keychron 4K mouse".into()));
        };
        let mut flags = state.flags;
        let polling_index = {
            if to.polling_hz != from.polling_hz {
                let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
                POLLING_RATES
                    .iter()
                    .position(|rate| *rate == hz)
                    .filter(|index| *index <= 4)
                    .ok_or_else(|| Error::Invalid(format!("{hz} Hz")))? as u8
            } else {
                state.polling_index
            }
        };
        let mut stages = state.stages;
        let mut lod = state.lod;
        if to.dpi_levels != from.dpi_levels {
            if to.dpi_levels.len() != state.stage_count {
                return Err(Error::Invalid("DPI stage count".into()));
            }
            if state.stages[..state.stage_count].iter().any(|(x, y)| x != y) {
                return Err(Error::Invalid(
                    "this Keychron mouse has different X and Y DPI values; its DPI stages are not changed".into(),
                ));
            }
            for (index, dpi) in to.dpi_levels.iter().enumerate() {
                if from.dpi_levels.get(index) == Some(dpi) {
                    continue;
                }
                if !(100..=26_000).contains(dpi) || !(*dpi - 100).is_multiple_of(50) {
                    return Err(Error::Invalid(format!("{dpi} DPI")));
                }
                stages[index] = (*dpi, *dpi);
            }
        }
        if to.options.get(LIFT_OFF_OPTION) != from.options.get(LIFT_OFF_OPTION) {
            let value =
                to.options.get(LIFT_OFF_OPTION).copied().ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
            lod = check_lift_off(LOD_1_2, value)?;
        }
        flags &= 0xb1;
        let stage_count = state.stage_count;
        let active_stage = state.active_stage;
        let sleep_seconds = state.sleep_seconds;
        let debounce = state.debounce;
        let mut packet = [0u8; 64];
        finish_packet(&mut packet, state.receiver, [0x04, 0xb5, 0x02]);
        packet[4] = flags;
        packet[5] = if polling_index > 0 { polling_index + 1 } else { 0 };
        packet[6] = (1u8 << stage_count) - 1;
        packet[7] = active_stage as u8;
        for (index, (x, y)) in stages.iter().enumerate() {
            write_le16(&mut packet, 8 + index * 4, *x);
            write_le16(&mut packet, 10 + index * 4, *y);
        }
        packet[43] = lod;
        write_le16(&mut packet, 50, sleep_seconds);
        write_le16(&mut packet, 52, sleep_seconds);
        packet[54] = debounce;
        let sum = packet[..63].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
        packet[63] = 0xa1u8.wrapping_sub(sum);
        let mut reply = [0u8; 64];
        io.output_exchange(&packet, &mut reply, TIMEOUT_4K, |answer| (answer[0] & 0xbf) == 0x04 && answer[3] == 0x02)?;
        kc4k_exchange(io, [0x0a, 0x81, 0x01], state.receiver, false)?;
        Ok(())
    }
}

// ── 8K Nordic collection (0xff0a): Orbital DMS v2 framing ───────────────────────────────────────

fn kc_nordic_request(io: &mut Io, command: [u8; 3], routed: bool, strict: bool) -> Result<[u8; 64]> {
    let mut packet = [0u8; 64];
    finish_packet(&mut packet, routed, command);
    let attempts = if routed { 4 } else { 1 };
    for attempt in 0..attempts {
        let mut reply = [0u8; 64];
        let result = io.output_exchange(&packet, &mut reply, TIMEOUT_NORDIC, |answer| {
            if strict {
                answer[0] == command[0] && answer[3] == command[2]
            } else {
                (answer[0] & 0xbf) == command[0] && answer[3] == command[2]
            }
        });
        match result {
            Ok(()) => return Ok(reply),
            Err(Error::Timeout) if attempt + 1 < attempts => continue,
            Err(error) => return Err(error),
        }
    }
    Err(Error::Timeout)
}

impl Driver {
    fn read_nordic(&mut self, io: &mut Io) -> Result<Reading> {
        let receiver = !matches!(self.product_id, 0xd077 | 0x2801);
        if receiver {
            let handshake = kc_nordic_request(io, [0x01, 0x81, 0x01], false, true)?;
            let vendor = le16(&handshake, 6);
            if vendor != 0x3434 && vendor != 0x362d {
                return Err(Error::Protocol("this Keychron receiver did not report a paired 8K Nordic mouse".into()));
            }
        }
        let has_rate_sets = |major: u8, minor: u8, patch: u8| -> bool {
            let version = [major, minor, patch];
            let first = version.iter().zip([1u8, 6, 0]).position(|(a, b)| *a != b);
            match first {
                None => true,
                Some(index) => version[index] > [1u8, 6, 0][index],
            }
        };
        let version = kc_nordic_request(io, [0x00, 0x81, 0x00], receiver, false)?;
        let major = version[9];
        let minor = version[8] >> 4;
        let patch = version[8] & 0x0f;
        let separate_rates = has_rate_sets(major, minor, patch);
        let firmware = format!("v{major}.{minor}.{patch}");
        let sensor_bytes = kc_nordic_request(io, [0x04, 0x81, 0x01], receiver, false)?;
        let system_bytes = kc_nordic_request(io, [0x04, 0x83, 0x03], receiver, false)?;
        let power = kc_nordic_request(io, [0x01, 0x81, 0x01], receiver, false)?;
        let stage_mask = sensor_bytes[14];
        let count_bits = |value: u8| -> usize { value.count_ones() as usize };
        let stage_count = count_bits(stage_mask);
        let stage_count = if stage_count == 0 { DPI_STAGES } else { stage_count.min(DPI_STAGES) };
        let active = usize::from(sensor_bytes[13]).min(stage_count - 1);
        let mut stages = [(0u16, 0u16); DPI_STAGES];
        for (index, stage) in stages.iter_mut().enumerate() {
            *stage = (le16(&sensor_bytes, 15 + index * 4), le16(&sensor_bytes, 17 + index * 4));
        }
        let mut colors = [0u8; 15];
        colors.copy_from_slice(&sensor_bytes[43..58]);
        let angle = sensor_bytes[12] as i8;
        let sensor = KcNordicSensor {
            angle_snapping: sensor_bytes[4] != 0,
            ripple_control: sensor_bytes[5] != 0,
            motion_sync: sensor_bytes[6] != 0,
            max_speed: sensor_bytes[8] != 0,
            reserved: [sensor_bytes[7], sensor_bytes[9], sensor_bytes[10]],
            lod: sensor_bytes[11],
            angle,
            active_stage: active,
            stage_count,
            stages,
            colors,
        };
        let parse_gears = |level_at: usize, mask_at: usize, table_at: usize| -> KcNordicGears {
            let count = count_bits(system_bytes[mask_at]);
            let count = if count == 0 { 6 } else { count.min(6) };
            let level = system_bytes[level_at].min(count.saturating_sub(1) as u8);
            let mut rates = [0u8; 6];
            for (index, rate) in rates.iter_mut().enumerate() {
                let raw = system_bytes[table_at + index];
                *rate = if raw > 0 { raw - 1 } else { 0 };
            }
            KcNordicGears { level, count, rates }
        };
        let gears = [parse_gears(8, 20, 21), parse_gears(28, 29, 30)];
        let mut reserved = [0u8; 10];
        reserved.copy_from_slice(&system_bytes[10..20]);
        let state = KcNordicState {
            receiver,
            separate_rates,
            gears,
            sleep_seconds: le16(&system_bytes, 4),
            ble_sleep_seconds: le16(&system_bytes, 6),
            debounce: system_bytes[9],
            reserved,
            sensor: sensor.clone(),
        };
        let gear_set = if receiver && separate_rates { 1 } else { 0 };
        let active_gears = state.gears[gear_set];
        let active_rate = nordic_rate(active_gears);
        let mut reading = Reading { firmware: Some(firmware), ..Default::default() };
        let percent = power[11];
        let state_charge = if power[10] == 3 { 0 } else { power[10] };
        if percent <= 100 {
            reading.battery = Some((percent, matches!(state_charge, 1..=2)));
        }
        reading.active_dpi = Some((active + 1) as u8);
        reading.settings.dpi_levels = sensor.stages[..stage_count].iter().map(|(x, _)| *x).collect();
        reading.limits.dpi = Some(DpiLimits { min: 100, max: 30_000, step: 50 });
        reading.settings.polling_hz = active_rate;
        reading.limits.polling_hz = if active_rate.is_some() { POLLING_RATES.to_vec() } else { Vec::new() };
        add_lift_off(&mut reading, LOD_NORDIC, sensor.lod);
        self.state = Some(State::Nordic(state));
        Ok(reading)
    }

    fn apply_nordic(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        let State::Nordic(state) = self
            .state
            .as_ref()
            .cloned()
            .ok_or_else(|| Error::Invalid("the Keychron mouse was not read first".into()))?
        else {
            return Err(Error::Invalid("not a Keychron 8K Nordic mouse".into()));
        };
        let mut sensor = state.sensor.clone();
        let mut sensor_changed = false;
        if to.dpi_levels != from.dpi_levels {
            if to.dpi_levels.len() != sensor.stage_count {
                return Err(Error::Invalid("DPI stage count".into()));
            }
            if sensor.stages[..sensor.stage_count].iter().any(|(x, y)| x != y) {
                return Err(Error::Invalid(
                    "this Keychron mouse has different X and Y DPI values; its DPI stages are not changed".into(),
                ));
            }
            for (index, dpi) in to.dpi_levels.iter().enumerate() {
                if from.dpi_levels.get(index) == Some(dpi) {
                    continue;
                }
                if !(100..=30_000).contains(dpi) || !(*dpi - 100).is_multiple_of(50) {
                    return Err(Error::Invalid(format!("{dpi} DPI")));
                }
                sensor.stages[index] = (*dpi, *dpi);
            }
            sensor_changed = true;
        }
        if to.options.get(LIFT_OFF_OPTION) != from.options.get(LIFT_OFF_OPTION) {
            let value =
                to.options.get(LIFT_OFF_OPTION).copied().ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
            sensor.lod = check_lift_off(LOD_NORDIC, value)?;
            sensor_changed = true;
        }
        if sensor_changed {
            let mut packet = [0u8; 64];
            finish_packet(&mut packet, state.receiver, [0x04, 0xbc, 0x02]);
            packet[4] = u8::from(sensor.angle_snapping);
            packet[5] = u8::from(sensor.ripple_control);
            packet[6] = u8::from(sensor.motion_sync);
            packet[7] = sensor.reserved[0];
            packet[8] = u8::from(sensor.max_speed);
            packet[9] = sensor.reserved[1];
            packet[10] = sensor.reserved[2];
            packet[11] = sensor.lod;
            packet[12] = sensor.angle as u8;
            packet[13] = sensor.active_stage as u8;
            packet[14] = (1u8 << sensor.stage_count) - 1;
            for (index, (x, y)) in sensor.stages.iter().enumerate() {
                write_le16(&mut packet, 15 + index * 4, *x);
                write_le16(&mut packet, 17 + index * 4, *y);
            }
            packet[43..58].copy_from_slice(&sensor.colors);
            let sum = packet[..63].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
            packet[63] = 0xa1u8.wrapping_sub(sum);
            let mut reply = [0u8; 64];
            io.output_exchange(&packet, &mut reply, TIMEOUT_NORDIC, |answer| {
                (answer[0] & 0xbf) == 0x04 && answer[3] == 0x02
            })?;
            kc_nordic_request(io, [0x0a, 0x81, 0x01], state.receiver, false)?;
        }
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            let rate_index =
                POLLING_RATES.iter().position(|rate| *rate == hz).ok_or_else(|| Error::Invalid(format!("{hz} Hz")))?
                    as u8;
            let set_index = if state.receiver && state.separate_rates { 1 } else { 0 };
            let mut next = state.gears[set_index];
            let gear = next.rates[..next.count.min(6)].iter().position(|index| *index == rate_index);
            if let Some(gear) = gear {
                next.level = gear as u8;
            } else {
                let level = usize::from(next.level).min(next.count.saturating_sub(1));
                if level < 6 {
                    next.rates[level] = rate_index;
                }
            }
            let mut gears = state.gears;
            gears[set_index] = next;
            let mut packet = [0u8; 64];
            let command = if state.separate_rates { [0x04, 0xa0, 0x04] } else { [0x04, 0x98, 0x04] };
            finish_packet(&mut packet, state.receiver, command);
            write_le16(&mut packet, 4, state.sleep_seconds);
            write_le16(&mut packet, 6, state.ble_sleep_seconds);
            packet[9] = state.debounce;
            packet[10..20].copy_from_slice(&state.reserved);
            let write_gears =
                |packet: &mut [u8; 64], gears: KcNordicGears, level_at: usize, mask_at: usize, table_at: usize| {
                    packet[level_at] = gears.level;
                    packet[mask_at] = (1u8 << gears.count) - 1;
                    for (index, rate) in gears.rates.iter().enumerate() {
                        packet[table_at + index] = if *rate > 0 { *rate + 1 } else { 0 };
                    }
                };
            write_gears(&mut packet, gears[0], 8, 20, 21);
            if state.separate_rates {
                write_gears(&mut packet, gears[1], 28, 29, 30);
            }
            let sum = packet[..63].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
            packet[63] = 0xa1u8.wrapping_sub(sum);
            let mut reply = [0u8; 64];
            io.output_exchange(&packet, &mut reply, TIMEOUT_NORDIC, |answer| {
                (answer[0] & 0xbf) == 0x04 && answer[3] == 0x04
            })?;
            kc_nordic_request(io, [0x0a, 0x81, 0x01], state.receiver, false)?;
        }
        Ok(())
    }
}

// ── Nape Pro (0xff60): VIA raw HID commands in 32-byte reports ───────────────────────────────────

fn nape_query(io: &mut Io, command: &[u8]) -> Result<[u8; 32]> {
    let mut request = [0u8; 32];
    request[..command.len()].copy_from_slice(command);
    let first = command[0];
    let second = command.get(1).copied();
    let mut reply = [0u8; 32];
    io.output_exchange(&request, &mut reply, TIMEOUT_NAPE, |answer| {
        answer[0] == first && second.is_none_or(|second| answer[1] == second)
    })?;
    Ok(reply)
}

fn nape_write(io: &mut Io, command: &[u8]) -> Result<()> {
    let mut packet = [0u8; 32];
    packet[..command.len()].copy_from_slice(command);
    io.send(&packet, false)?;
    std::thread::sleep(Duration::from_millis(40));
    Ok(())
}

fn nape_dpi_stage(io: &mut Io) -> Result<usize> {
    let reply = nape_query(io, &[0xa7, 0x21])?;
    Ok(usize::from(reply[2]).min(DPI_STAGES - 1))
}

fn nape_dpi_value(io: &mut Io, stage: usize) -> Result<u16> {
    let reply = nape_query(io, &[0xa7, 0x24, stage as u8])?;
    Ok(le16(&reply, 2))
}

fn nape_polling(io: &mut Io) -> Result<(u16, Vec<u16>)> {
    let reply = nape_query(io, &[0xa7, 0x0d])?;
    if reply[2..].iter().all(|byte| *byte == 0) {
        return Ok((1000, vec![125, 500, 1000]));
    }
    let mask = reply[5];
    let mut supported: Vec<u16> = NAPE_POLLING_RATES
        .iter()
        .enumerate()
        .filter(|(index, _)| (mask >> index) & 1 == 1)
        .map(|(_, rate)| *rate)
        .collect();
    supported.sort_unstable();
    supported.dedup();
    let rate = NAPE_POLLING_RATES[usize::from(reply[6]).min(6)];
    if supported.is_empty() {
        supported.push(rate);
    }
    Ok((rate, supported))
}

impl Driver {
    fn read_nape(&mut self, io: &mut Io) -> Result<Reading> {
        let receiver = matches!(self.product_id, 0xd026 | 0xd029);
        if receiver {
            let orientation = nape_query(io, &[0xa7, 0x20])?[2];
            let stage = nape_dpi_stage(io)?;
            let dpi = nape_dpi_value(io, stage)?;
            if orientation >= 8 || !(50..=4000).contains(&dpi) || !dpi.is_multiple_of(50) {
                self.state = Some(State::Nape);
                return Ok(Reading {
                    problem: Some("this Keychron receiver is not paired to a Nape Pro that PeriHub can control".into()),
                    ..Default::default()
                });
            }
        }
        let firmware = nape_query(io, &[0xa1]).ok().and_then(|reply| {
            let end = reply[1..].iter().position(|byte| *byte == 0).map_or(reply.len(), |i| i + 1);
            let text = String::from_utf8_lossy(&reply[1..end]).trim_matches('\0').trim().to_string();
            if text.is_empty() {
                None
            } else if text.starts_with('v') {
                Some(text)
            } else {
                Some(format!("v{text}"))
            }
        });
        let stage = nape_dpi_stage(io)?;
        let mut levels = Vec::with_capacity(DPI_STAGES);
        for index in 0..DPI_STAGES {
            levels.push(nape_dpi_value(io, index)?);
        }
        let polling = nape_polling(io);
        let (rate, supported) = match &polling {
            Ok((rate, supported)) => (Some(*rate), supported.clone()),
            Err(_) => (None, Vec::new()),
        };
        let battery = nape_query(io, &[0xa7, 0x31]).ok().and_then(|reply| {
            let percent = reply[2];
            let state = reply[3];
            (percent <= 100).then_some((percent, matches!(state, 1..=2)))
        });
        let mut reading = Reading {
            firmware,
            battery,
            problem: polling.err().map(|e| format!("Keychron polling rate: {e}")),
            ..Default::default()
        };
        reading.active_dpi = Some((stage + 1) as u8);
        reading.settings.dpi_levels = levels;
        reading.limits.dpi = Some(DpiLimits { min: 50, max: 4000, step: 50 });
        reading.settings.polling_hz = rate;
        reading.limits.polling_hz = supported;
        self.state = Some(State::Nape);
        Ok(reading)
    }

    fn apply_nape(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            let current = nape_polling(io)?;
            if !current.1.contains(&hz) {
                return Err(Error::Invalid(format!("{hz} Hz")));
            }
            let shift = NAPE_POLLING_RATES
                .iter()
                .position(|rate| *rate == hz)
                .ok_or_else(|| Error::Invalid(format!("{hz} Hz")))?;
            nape_write(io, &[0xa7, 0x0e, shift as u8, shift as u8])?;
        }
        if to.dpi_levels != from.dpi_levels {
            if to.dpi_levels.len() != DPI_STAGES || from.dpi_levels.len() != DPI_STAGES {
                return Err(Error::Invalid("DPI stage count".into()));
            }
            let active = nape_dpi_stage(io)?;
            if let Ok(custom) = nape_query(io, &[0xa7, 0x36]) {
                let custom = le16(&custom, 2);
                let stage_value = nape_dpi_value(io, active)?;
                if (50..=4000).contains(&custom) && custom.is_multiple_of(50) && custom != stage_value {
                    return Err(Error::Invalid(
                        "this Nape Pro is using a custom DPI value; its DPI stages are not changed".into(),
                    ));
                }
            }
            for (index, dpi) in to.dpi_levels.iter().enumerate() {
                if from.dpi_levels.get(index) == Some(dpi) {
                    continue;
                }
                if !(50..=4000).contains(dpi) || !dpi.is_multiple_of(50) {
                    return Err(Error::Invalid(format!("{dpi} DPI")));
                }
                let [low, high] = dpi.to_le_bytes();
                nape_write(io, &[0xa7, 0x23, index as u8, low, high])?;
                if active == index {
                    nape_write(io, &[0xa7, 0x22, index as u8])?;
                }
                let confirmed = nape_dpi_value(io, index)?;
                if confirmed != *dpi {
                    if active == index {
                        nape_write(io, &[0xa7, 0x37, low, high])?;
                        let _ = nape_query(io, &[0xa7, 0x36])?;
                    } else {
                        return Err(Error::Protocol(format!("the Nape Pro kept {confirmed} DPI instead of {dpi}")));
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use crate::peripheral::fake::FakeHid;
    use crate::peripheral::find;
    use crate::peripheral::task::start_for_test;

    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("perihub-test-keychron-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn reply_with_id(id: u8, payload: &[u8], len: usize) -> Vec<u8> {
        let mut reply = vec![id];
        reply.extend_from_slice(payload);
        reply.resize(len, 0);
        reply
    }

    #[test]
    fn keychron_8k_reads_and_changes_dpi_polling_and_lift_off() {
        let status = Arc::new(Mutex::new({
            let mut p = vec![0u8; 63];
            p[0] = 0x06;
            p[2] = (2 << 4) | 1;
            p[3] = p[2];
            p[4] = p[2];
            for (index, dpi) in [400u16, 800, 1600, 3200, 6400].iter().enumerate() {
                p[5 + index * 2..7 + index * 2].copy_from_slice(&dpi.to_le_bytes());
            }
            p[15] = 1;
            p[16] = 5;
            p[17] = 8;
            p[18] = 5;
            p[19] = 80;
            p[43..49].copy_from_slice(&[0, 1, 2, 3, 4, 5]);
            p[49] = 6;
            p
        }));
        let state = status.clone();
        let hid = FakeHid::new(move |req| {
            let mut s = state.lock().unwrap();
            match (req[0], req[1]) {
                (0xb3, 0x04) => {
                    let mut p = vec![0u8; 63];
                    p[0] = 0x04;
                    p[1] = 6;
                    p[2..8].copy_from_slice(b"v1.0.3");
                    vec![reply_with_id(0xb4, &p, 64)]
                }
                (0xb3, 0x06) => vec![reply_with_id(0xb4, &s, 64)],
                (0xb5, SET_VERSION) => {
                    let mut v = vec![0u8; 20];
                    v[0] = SET_VERSION;
                    v[1] = 6;
                    v[8] = 1;
                    v[11] = 0x10;
                    vec![reply_with_id(0xb6, &v, 21)]
                }
                (0xb5, SET_DPI) => {
                    let p = &req[1..];
                    for index in 0..DPI_STAGES {
                        s[5 + index * 2..7 + index * 2].copy_from_slice(&p[4 + index * 2..6 + index * 2]);
                    }
                    vec![reply_with_id(0xb6, &[SET_DPI], 21)]
                }
                (0xb5, SET_POLLING) => {
                    let p = &req[1..];
                    let level = p[1];
                    s[2] = (level << 4) | (s[2] & 0x0f);
                    s[3] = s[2];
                    s[4] = s[2];
                    let count = usize::from(p[9]).min(6);
                    s[43..49].fill(0);
                    s[43..43 + count].copy_from_slice(&p[3..3 + count]);
                    s[49] = count as u8;
                    vec![reply_with_id(0xb6, &[SET_POLLING], 21)]
                }
                (0xb5, SET_SENSOR) => {
                    let p = &req[1..];
                    s[15] = (s[15] & !0x03) | (p[1] & 0x03);
                    vec![reply_with_id(0xb6, &[SET_SENSOR], 21)]
                }
                other => panic!("unexpected Keychron 8k request {other:02x?}"),
            }
        });
        hid.0.lock().unwrap().numbered_output = true;
        let model = find(0x3434, 0xd060).expect("Keychron M6");
        let mut task = start_for_test(Box::new(hid), model, 0xd060, true, temp("8k")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.firmware.as_deref(), Some("v1.0.3"));
        assert_eq!(task.info.battery.map(|b| b.level), Some(80));
        assert_eq!(task.info.active_dpi, Some(2));
        assert_eq!(task.info.settings.dpi_levels, vec![400, 800, 1600, 3200, 6400]);
        assert_eq!(task.info.settings.polling_hz, Some(1000));
        assert_eq!(task.info.settings.options.get(LIFT_OFF_OPTION), Some(&1));
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[1] = 1200;
        wanted.polling_hz = Some(500);
        wanted.options.insert(LIFT_OFF_OPTION.into(), 2);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        let _ = std::fs::remove_dir_all(task.backups());
    }

    struct Fake4k {
        flags: u8,
        raw_polling: u8,
        mask: u8,
        active: u8,
        stages: [(u16, u16); DPI_STAGES],
        lod: u8,
        sleep_seconds: u16,
        debounce: u8,
        percent: u8,
        charge: u8,
    }

    #[test]
    fn keychron_4k_reads_and_changes_dpi_polling_and_lift_off() {
        let state = Arc::new(Mutex::new(Fake4k {
            flags: 0x31,
            raw_polling: 3,
            mask: 0x1f,
            active: 1,
            stages: [(400, 400), (800, 800), (1600, 1600), (3200, 3200), (6400, 6400)],
            lod: 1,
            sleep_seconds: 300,
            debounce: 8,
            percent: 75,
            charge: 0,
        }));
        let locked = state.clone();
        let hid = FakeHid::new(move |req| {
            let request: [u8; 64] = req.try_into().expect("64-byte Keychron 4K report");
            let sum = request[..63].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
            assert_eq!(request[63], 0xa1u8.wrapping_sub(sum), "checksum");
            let mut s = locked.lock().unwrap();
            let mut answer = [0u8; 64];
            answer[0] = request[0];
            answer[3] = request[3];
            match (request[0] & 0xbf, request[3]) {
                (0x01, 0x01) => {
                    answer[5] = s.charge;
                    answer[6] = s.percent;
                }
                (0x00, 0x00) => {
                    answer[8] = 0x23;
                    answer[9] = 1;
                }
                (0x04, 0x01) => {
                    answer[4] = s.flags;
                    answer[5] = s.raw_polling;
                    answer[6] = s.mask;
                    answer[7] = s.active;
                    for (index, (x, y)) in s.stages.iter().enumerate() {
                        write_le16(&mut answer, 8 + index * 4, *x);
                        write_le16(&mut answer, 10 + index * 4, *y);
                    }
                    answer[43] = s.lod;
                    write_le16(&mut answer, 52, s.sleep_seconds);
                    answer[54] = s.debounce;
                }
                (0x04, 0x02) => {
                    s.flags = request[4];
                    s.raw_polling = request[5];
                    s.mask = request[6];
                    s.active = request[7];
                    for (index, stage) in s.stages.iter_mut().enumerate() {
                        *stage = (le16(&request, 8 + index * 4), le16(&request, 10 + index * 4));
                    }
                    s.lod = request[43];
                    s.sleep_seconds = le16(&request, 52);
                    s.debounce = request[54];
                }
                (0x0a, 0x01) => {}
                other => panic!("unexpected Keychron 4K request {other:02x?}"),
            }
            let sum = answer[..63].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
            answer[63] = 0xa1u8.wrapping_sub(sum);
            vec![answer.to_vec()]
        });
        let model = find(0x3434, 0xd040).expect("Keychron 4K mouse");
        let mut task = start_for_test(Box::new(hid), model, 0xd040, true, temp("4k")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.firmware.as_deref(), Some("v1.2.3"));
        assert_eq!(task.info.battery.map(|b| (b.level, b.charging)), Some((75, false)));
        assert_eq!(task.info.active_dpi, Some(2));
        assert_eq!(task.info.settings.dpi_levels, vec![400, 800, 1600, 3200, 6400]);
        assert_eq!(task.info.settings.polling_hz, Some(1000));
        assert_eq!(task.info.settings.options.get(LIFT_OFF_OPTION), Some(&1));
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[1] = 1600;
        wanted.polling_hz = Some(2000);
        wanted.options.insert(LIFT_OFF_OPTION.into(), 2);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        let _ = std::fs::remove_dir_all(task.backups());
    }

    struct FakeNape {
        active: u8,
        dpis: [u16; DPI_STAGES],
        poll_index: u8,
    }

    #[test]
    fn keychron_nape_reads_and_changes_dpi_and_polling() {
        let state = Arc::new(Mutex::new(FakeNape { active: 0, dpis: [400, 800, 1600, 3200, 4000], poll_index: 3 }));
        let locked = state.clone();
        let hid = FakeHid::new(move |req| {
            let request: [u8; 32] = req.try_into().expect("32-byte Nape report");
            let mut s = locked.lock().unwrap();
            let mut answer = [0u8; 32];
            match (request[0], request[1]) {
                (0xa1, _) => {
                    answer[0] = 0xa1;
                    answer[1..8].copy_from_slice(b"v1.2.6\0");
                    vec![answer.to_vec()]
                }
                (0xa7, 0x0d) => {
                    answer[0] = 0xa7;
                    answer[1] = 0x0d;
                    answer[5] = (1 << 3) | (1 << 4) | (1 << 6);
                    answer[6] = s.poll_index;
                    vec![answer.to_vec()]
                }
                (0xa7, 0x20) => {
                    answer[0] = 0xa7;
                    answer[1] = 0x20;
                    vec![answer.to_vec()]
                }
                (0xa7, 0x21) => {
                    answer[0] = 0xa7;
                    answer[1] = 0x21;
                    answer[2] = s.active;
                    vec![answer.to_vec()]
                }
                (0xa7, 0x24) => {
                    let stage = usize::from(request[2]);
                    answer[0] = 0xa7;
                    answer[1] = 0x24;
                    answer[2..4].copy_from_slice(&s.dpis[stage].to_le_bytes());
                    vec![answer.to_vec()]
                }
                (0xa7, 0x31) => {
                    answer[0] = 0xa7;
                    answer[1] = 0x31;
                    answer[2] = 88;
                    answer[3] = 0;
                    vec![answer.to_vec()]
                }
                (0xa7, 0x36) => {
                    answer[0] = 0xa7;
                    answer[1] = 0x36;
                    answer[2..4].copy_from_slice(&s.dpis[usize::from(s.active)].to_le_bytes());
                    vec![answer.to_vec()]
                }
                (0xa7, 0x0e) => {
                    s.poll_index = request[2];
                    Vec::new()
                }
                (0xa7, 0x22) => {
                    s.active = request[2];
                    Vec::new()
                }
                (0xa7, 0x23) => {
                    let stage = usize::from(request[2]);
                    s.dpis[stage] = u16::from_le_bytes([request[3], request[4]]);
                    Vec::new()
                }
                (0xa7, 0x37) => {
                    let active = usize::from(s.active);
                    s.dpis[active] = u16::from_le_bytes([request[2], request[3]]);
                    Vec::new()
                }
                other => panic!("unexpected Nape request {other:02x?}"),
            }
        });
        let model = find(0x3434, 0x0440).expect("Keychron Nape Pro");
        let mut task = start_for_test(Box::new(hid), model, 0x0440, true, temp("nape")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.firmware.as_deref(), Some("v1.2.6"));
        assert_eq!(task.info.battery.map(|b| b.level), Some(88));
        assert_eq!(task.info.active_dpi, Some(1));
        assert_eq!(task.info.settings.dpi_levels, vec![400, 800, 1600, 3200, 4000]);
        assert_eq!(task.info.settings.polling_hz, Some(1000));
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[1] = 1600;
        wanted.polling_hz = Some(500);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn unknown_keychron_polling_rate_is_left_unknown() {
        assert_eq!(eight_k_rate(&Kc8kPollingSet { level: 2, count: 6, table: [0, 1, 2, 3, 4, 5] }), Some(1000));
        assert_eq!(eight_k_rate(&Kc8kPollingSet { level: 2, count: 3, table: [0, 1, 9, 3, 4, 5] }), None);
        assert_eq!(one_k_rate(2), Some(1000));
        assert_eq!(one_k_rate(3), None);
        let known = KcNordicGears { level: 0, count: 6, rates: [0, 1, 2, 5, 3, 4] };
        assert_eq!(nordic_rate(known), Some(125));
        let unknown = KcNordicGears { level: 1, count: 6, rates: [0, 9, 2, 5, 3, 4] };
        assert_eq!(nordic_rate(unknown), None);
    }

    #[test]
    fn fuzz_keychron_settings_and_firmware_parsers() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..5000 {
            let len = (next() % 32) as usize;
            let payload: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            if let Some(settings) = parse_settings(&payload) {
                assert!((1..=DPI_STAGES).contains(&settings.stage_count));
                assert!(settings.lod <= 3);
                let mode = next() as u8;
                assert!(active_stage(&settings, mode) < settings.stage_count);
                let _ = active_gear(&settings, mode);
                let encoded = encode_dpi(settings.levels, &settings.stages, settings.stage_count as u8);
                assert_eq!(encoded.len(), 20);
                let _ = encode_sensor(&settings, settings.lod, Some(true), Some(1));
            }
            if let Some(text) = launcher_firmware(&payload) {
                assert!(text.starts_with('v') && !text.trim().is_empty(), "{text:?}");
            }
            let major = next() as u8;
            let nibbles = next() as u8;
            let _ = firmware_nibbles(major, nibbles);
        }
    }
}
