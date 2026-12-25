//! Logitech Litra Glow and Beam lights (USB ids `046d:c900` and `046d:c901`).
//!
//! The driver speaks HID++ feature `0x1990` (Illumination) when the light answers it, reading power, brightness and
//! colour temperature back after every change. A light that does not answer falls back to the fixed 20-byte report
//! its own software sends, which reads nothing back.
//!
//! Portions of the fixed report, range and state handling are adapted from OpenLogi's Litra driver
//! (`crates/openlogi-device/src/write/litra.rs`, MIT OR Apache-2.0, used under MIT; Copyright (c) 2026 AprilNEA;
//! see THIRD-PARTY-NOTICES.md). The `0x1990` feature layout was re-created from published protocol facts (see
//! docs/protocols/litra.md); nothing was copied from OpenLogi's 0BSD `openlogi-hidpp` or Apache-2.0
//! `openlogi-device-registry` crates.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::peripheral::Hid;
use crate::worker::DeviceTask;

/// Logitech's USB vendor id.
pub const VENDOR_ID: u16 = 0x046D;
/// The vendor collection the light accepts commands on.
pub const USAGE_PAGE: u16 = 0xFF43;
pub const USAGE_ID: u16 = 0x0202;

/// Litra Glow and Beam.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Model {
    Glow,
    Beam,
}

impl Model {
    pub fn product_id(self) -> u16 {
        match self {
            Self::Glow => 0xC900,
            Self::Beam => 0xC901,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Glow => "Litra Glow",
            Self::Beam => "Litra Beam",
        }
    }

    /// Native brightness range in lumens, as litra-rs bounds each model (MIT, no code copied).
    pub fn brightness_range(self) -> (u16, u16) {
        match self {
            Self::Glow => (20, 250),
            Self::Beam => (30, 400),
        }
    }

    pub const TEMPERATURE_MIN: u16 = 2700;
    pub const TEMPERATURE_MAX: u16 = 6500;
    pub const TEMPERATURE_STEP: u16 = 100;
}

/// The Litra light with `product_id`, if PeriHub knows it.
pub fn find(product_id: u16) -> Option<Model> {
    match product_id {
        0xC900 => Some(Model::Glow),
        0xC901 => Some(Model::Beam),
        _ => None,
    }
}

/// A light's state as read back, or as last sent to a light without readback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LightState {
    pub on: bool,
    pub brightness_lumens: u16,
    pub temperature_kelvin: u16,
}

impl LightState {
    pub fn default_for(model: Model) -> Self {
        let (min, max) = model.brightness_range();
        Self { on: false, brightness_lumens: min + (max - min) / 2, temperature_kelvin: 4600 }
    }
}

/// A change the page asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    Power { on: bool },
    Brightness { lumens: u16 },
    Temperature { kelvin: u16 },
}

/// What the page and status show about one light.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LitraInfo {
    pub key: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub model: String,
    pub name: String,
    pub state: LightState,
    pub brightness_min: u16,
    pub brightness_max: u16,
    pub brightness_step: u16,
    pub temperature_min: u16,
    pub temperature_max: u16,
    pub temperature_step: u16,
    /// The light answers HID++ 0x1990 and its state is read back.
    pub readable: bool,
    /// The fixed raw report only: nothing is read back.
    pub raw_only: bool,
    pub editable: bool,
    pub problem: Option<String>,
}

impl LitraInfo {
    pub fn default_for(key: String, model: Model, name: String, saved: Option<LightState>) -> Self {
        let (min, max) = model.brightness_range();
        Self {
            key,
            vendor_id: VENDOR_ID,
            product_id: model.product_id(),
            model: model.name().to_string(),
            name,
            state: saved.unwrap_or_else(|| LightState::default_for(model)),
            brightness_min: min,
            brightness_max: max,
            brightness_step: 1,
            temperature_min: Model::TEMPERATURE_MIN,
            temperature_max: Model::TEMPERATURE_MAX,
            temperature_step: Model::TEMPERATURE_STEP,
            readable: false,
            raw_only: true,
            editable: true,
            problem: None,
        }
    }
}

/// A stable key for a light from its model and hashed serial (see `manager::unit_serial`).
pub fn device_key(product_id: u16, serial_hash: Option<&str>) -> String {
    match serial_hash {
        Some(hash) => format!("litra-{product_id:04x}-{hash}"),
        None => format!("litra-{product_id:04x}"),
    }
}

fn temperature_accepted(kelvin: u16) -> bool {
    (Model::TEMPERATURE_MIN..=Model::TEMPERATURE_MAX).contains(&kelvin)
        && (kelvin - Model::TEMPERATURE_MIN).is_multiple_of(Model::TEMPERATURE_STEP)
}

/// The fixed 20-byte report a Litra takes when it does not answer HID++ 0x1990. The header is the same layout as a
/// HID++ long report to device index 0xff, feature index 4, software id 0x0c.
pub fn raw_report(model: Model, change: Change) -> Result<[u8; 20]> {
    let mut report = [0u8; 20];
    report[0] = 0x11;
    report[1..3].copy_from_slice(&[0xFF, 0x04]);
    match change {
        Change::Power { on } => {
            report[3] = 0x1C;
            report[4] = u8::from(on);
        }
        Change::Brightness { lumens } => {
            let (min, max) = model.brightness_range();
            if !(min..=max).contains(&lumens) {
                return Err(Error::Invalid(format!("the light takes {min} to {max} lumens")));
            }
            report[3] = 0x4C;
            report[4..6].copy_from_slice(&lumens.to_be_bytes());
        }
        Change::Temperature { kelvin } => {
            if !temperature_accepted(kelvin) {
                return Err(Error::Invalid(format!(
                    "the light takes {} to {} K in steps of {}",
                    Model::TEMPERATURE_MIN,
                    Model::TEMPERATURE_MAX,
                    Model::TEMPERATURE_STEP
                )));
            }
            report[3] = 0x9C;
            report[4..6].copy_from_slice(&kelvin.to_be_bytes());
        }
    }
    Ok(report)
}

/// The brightness a percent of the model's native range maps to, rounded to the nearest lumen.
pub fn percent_to_lumens(model: Model, percent: u8) -> Result<u16> {
    if percent > 100 {
        return Err(Error::Invalid("brightness percent goes from 0 to 100".into()));
    }
    let (min, max) = model.brightness_range();
    let span = u32::from(max) - u32::from(min);
    let value = u32::from(min) + (span * u32::from(percent) + 50) / 100;
    u16::try_from(value).map_err(|_| Error::Protocol("brightness out of range".into()))
}

/// The percent of the model's native range a brightness is at.
pub fn lumens_to_percent(model: Model, lumens: u16) -> u8 {
    let (min, max) = model.brightness_range();
    if max <= min || lumens <= min {
        return 0;
    }
    if lumens >= max {
        return 100;
    }
    let span = u32::from(max) - u32::from(min);
    let percent = ((u32::from(lumens) - u32::from(min)) * 100 + span / 2) / span;
    u8::try_from(percent).unwrap_or(100)
}

/// The HID++ Illumination feature.
const ILLUMINATION: u16 = 0x1990;
const REPORT_LONG: u8 = 0x11;
const DEVICE_INDEX: u8 = 0xFF;
const SOFTWARE_ID: u8 = 0x0B;
const PROBE_TIMEOUT: Duration = Duration::from_millis(800);
const TIMEOUT: Duration = Duration::from_millis(800);

/// A range the light reports for brightness (lumens) or colour temperature (kelvin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range {
    min: u16,
    max: u16,
    step: u16,
}

impl Range {
    fn of(min: u16, max: u16, resolution: u16) -> Option<Self> {
        if min >= max {
            return None;
        }
        let step = resolution.max(1);
        let max = max - (max - min) % step;
        (max > min).then_some(Self { min, max, step })
    }

    fn accepts(self, value: u16) -> bool {
        (self.min..=self.max).contains(&value) && (value - self.min).is_multiple_of(self.step)
    }
}

/// One Litra light and the connection to it.
pub struct Litra {
    model: Model,
    hid: Box<dyn Hid>,
    /// Feature index of 0x1990 when the light answered HID++; `None`: raw reports only.
    feature: Option<u8>,
    feature_version: u8,
    brightness: Option<Range>,
    temperature: Option<Range>,
    state: LightState,
    label: String,
}

impl Litra {
    fn new(hid: Box<dyn Hid>, model: Model, state: LightState, label: String) -> Self {
        let (min, max) = model.brightness_range();
        Self {
            model,
            hid,
            feature: None,
            feature_version: 0,
            brightness: Some(Range { min, max, step: 1 }),
            temperature: Some(Range {
                min: Model::TEMPERATURE_MIN,
                max: Model::TEMPERATURE_MAX,
                step: Model::TEMPERATURE_STEP,
            }),
            state,
            label,
        }
    }

    /// Resolves 0x1990 and reads the light's state. Falls back to the raw report (leaving `feature` `None`) when
    /// the light does not answer, or lists 0x1990 but cannot be read.
    fn connect(&mut self, info: &mut LitraInfo) {
        match self.probe() {
            Ok((index, version)) => {
                self.feature = Some(index);
                self.feature_version = version;
                match self.read_state_and_ranges() {
                    Ok(()) => {
                        info.readable = true;
                        info.raw_only = false;
                        info.problem = None;
                    }
                    Err(error) => {
                        self.feature = None;
                        info.raw_only = true;
                        info.readable = false;
                        info.problem = Some(format!("HID++ 0x1990 did not answer ({error}); using the raw report"));
                    }
                }
            }
            Err(error) => {
                info.raw_only = true;
                info.readable = false;
                info.problem = Some(format!("HID++ 0x1990 not answered ({error}); using the raw report"));
            }
        }
    }

    /// Writes `report` through the device, keeping the write log and read-only mode.
    fn write_report(&mut self, report: &[u8], kind: &str) -> Result<()> {
        let label = self.label.clone();
        let hid = &self.hid;
        crate::writes::send(&label, kind, report, || {
            let written = hid.write(report)?;
            if written == 0 {
                return Err(Error::Protocol("the light accepted no bytes".into()));
            }
            Ok(())
        })
    }

    fn exchange(
        &mut self,
        index: u8,
        function: u8,
        params: &[u8],
        timeout: Duration,
        write_kind: Option<&str>,
    ) -> Result<[u8; 16]> {
        let mut report = [0u8; 20];
        report[0] = REPORT_LONG;
        report[1] = DEVICE_INDEX;
        report[2] = index;
        report[3] = (function << 4) | SOFTWARE_ID;
        let take = params.len().min(16);
        report[4..4 + take].copy_from_slice(&params[..take]);
        if let Some(kind) = write_kind {
            let label = self.label.clone();
            let hid = &self.hid;
            crate::writes::send(&label, kind, &report, || {
                let written = hid.write(&report)?;
                if written == 0 {
                    return Err(Error::Protocol("the light accepted no bytes".into()));
                }
                Ok(())
            })?;
        } else {
            self.hid.write(&report)?;
        }
        let address = report[3];
        let deadline = Instant::now() + timeout;
        let mut buf = [0u8; 64];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            let n = self.hid.read_timeout(&mut buf, left.as_millis().clamp(1, 1000) as i32)?;
            if n < 7 || buf[0] != REPORT_LONG || buf[1] != DEVICE_INDEX {
                continue;
            }
            if buf[2] == 0xFF && buf[3] == index && buf[4] == address {
                return Err(Error::Hidpp(crate::error::HidppErrorCode(buf[5])));
            }
            if buf[2] == index && buf[3] == address {
                let mut out = [0u8; 16];
                let len = (n - 4).min(16);
                out[..len].copy_from_slice(&buf[4..4 + len]);
                return Ok(out);
            }
        }
    }

    fn probe(&mut self) -> Result<(u8, u8)> {
        let ping = self.exchange(0, 1, &[0, 0, 0x5A], PROBE_TIMEOUT, None)?;
        if ping[0] < 2 {
            return Err(Error::Protocol(format!("HID++ {}.x", ping[0])));
        }
        let lookup = self.exchange(0, 0, &ILLUMINATION.to_be_bytes(), PROBE_TIMEOUT, None)?;
        let index = lookup[0];
        if index == 0 {
            return Err(Error::FeatureMissing(ILLUMINATION));
        }
        Ok((index, lookup[2]))
    }

    fn illumination_call(&mut self, function: u8, params: &[u8], kind: &str) -> Result<[u8; 16]> {
        let index = self.feature.ok_or(Error::FeatureMissing(ILLUMINATION))?;
        let write_kind = matches!(function, 1 | 4 | 9).then_some(kind);
        self.exchange(index, function, params, TIMEOUT, write_kind)
    }

    fn read_control_info(&mut self, function: u8, unit: &str) -> Result<Range> {
        let info = self.illumination_call(function, &[], "read light range")?;
        let flags = info[0];
        let min = u16::from_be_bytes([info[1], info[2]]);
        let max = u16::from_be_bytes([info[3], info[4]]);
        let resolution = u16::from_be_bytes([info[5], info[6]]);
        let mut range = Range::of(min, max, resolution)
            .ok_or_else(|| Error::Protocol(format!("the light reports a single {unit} setting")))?;
        if function == 2
            && self.feature_version >= 1
            && flags & 0x08 != 0
            && let Ok(limit) = self.illumination_call(12, &[], "read brightness limit")
        {
            let limit = u16::from_be_bytes([limit[0], limit[1]]);
            if limit > 0 && limit >= range.min && limit < range.max {
                range.max = limit - (limit - range.min) % range.step;
            }
        }
        Ok(range)
    }

    fn read_state_and_ranges(&mut self) -> Result<()> {
        let brightness = self.read_control_info(2, "brightness")?;
        let temperature = self.read_control_info(7, "colour temperature")?;
        let on = self.illumination_call(0, &[], "read light power")?[0] & 1 != 0;
        let lumens = {
            let value = self.illumination_call(3, &[], "read light brightness")?;
            u16::from_be_bytes([value[0], value[1]])
        };
        let kelvin = {
            let value = self.illumination_call(8, &[], "read light colour temperature")?;
            u16::from_be_bytes([value[0], value[1]])
        };
        self.brightness = Some(brightness);
        self.temperature = Some(temperature);
        self.state = LightState { on, brightness_lumens: lumens, temperature_kelvin: kelvin };
        Ok(())
    }

    fn read_state(&mut self) -> Result<()> {
        if self.feature.is_none() {
            return Ok(());
        }
        let on = self.illumination_call(0, &[], "read light power")?[0] & 1 != 0;
        let lumens = {
            let value = self.illumination_call(3, &[], "read light brightness")?;
            u16::from_be_bytes([value[0], value[1]])
        };
        let kelvin = {
            let value = self.illumination_call(8, &[], "read light colour temperature")?;
            u16::from_be_bytes([value[0], value[1]])
        };
        self.state = LightState { on, brightness_lumens: lumens, temperature_kelvin: kelvin };
        Ok(())
    }

    fn apply(&mut self, change: Change) -> Result<()> {
        let brightness =
            self.brightness.ok_or_else(|| Error::Invalid("this light has no brightness control".into()))?;
        let temperature =
            self.temperature.ok_or_else(|| Error::Invalid("this light has no colour temperature control".into()))?;
        if self.feature.is_some() {
            self.read_state()?;
        }
        match change {
            Change::Power { on } => {
                if self.feature.is_some() {
                    if self.state.on != on {
                        self.illumination_call(1, &[u8::from(on), 0, 0], "set light power")?;
                        self.state.on = self.illumination_call(0, &[], "read light power")?[0] & 1 != 0;
                        if self.state.on != on {
                            return Err(Error::Protocol(format!(
                                "the light answered {} instead of the requested power state",
                                if self.state.on { "on" } else { "off" }
                            )));
                        }
                    }
                } else {
                    let report = raw_report(self.model, change)?;
                    self.write_report(&report, "set light power")?;
                    self.state.on = on;
                }
            }
            Change::Brightness { lumens } => {
                if !brightness.accepts(lumens) {
                    return Err(Error::Invalid(format!(
                        "the light takes {} to {} lumens in steps of {}",
                        brightness.min, brightness.max, brightness.step
                    )));
                }
                if self.feature.is_some() {
                    if self.state.brightness_lumens != lumens {
                        let [hi, lo] = lumens.to_be_bytes();
                        self.illumination_call(4, &[hi, lo, 0], "set light brightness")?;
                        let read = self.illumination_call(3, &[], "read light brightness")?;
                        self.state.brightness_lumens = u16::from_be_bytes([read[0], read[1]]);
                        if self.state.brightness_lumens != lumens {
                            return Err(Error::Protocol(format!(
                                "the light answered {} lumens instead of {lumens}",
                                self.state.brightness_lumens
                            )));
                        }
                    }
                } else {
                    let report = raw_report(self.model, change)?;
                    self.write_report(&report, "set light brightness")?;
                    self.state.brightness_lumens = lumens;
                }
            }
            Change::Temperature { kelvin } => {
                if !temperature.accepts(kelvin) {
                    return Err(Error::Invalid(format!(
                        "the light takes {} to {} K in steps of {}",
                        temperature.min, temperature.max, temperature.step
                    )));
                }
                if self.feature.is_some() {
                    if self.state.temperature_kelvin != kelvin {
                        let [hi, lo] = kelvin.to_be_bytes();
                        self.illumination_call(9, &[hi, lo, 0], "set light colour temperature")?;
                        let read = self.illumination_call(8, &[], "read light colour temperature")?;
                        self.state.temperature_kelvin = u16::from_be_bytes([read[0], read[1]]);
                        if self.state.temperature_kelvin != kelvin {
                            return Err(Error::Protocol(format!(
                                "the light answered {} K instead of {kelvin}",
                                self.state.temperature_kelvin
                            )));
                        }
                    }
                } else {
                    let report = raw_report(self.model, change)?;
                    self.write_report(&report, "set light colour temperature")?;
                    self.state.temperature_kelvin = kelvin;
                }
            }
        }
        Ok(())
    }

    fn info(&self, base: &LitraInfo) -> LitraInfo {
        LitraInfo {
            state: self.state,
            brightness_min: self.brightness.map_or(0, |r| r.min),
            brightness_max: self.brightness.map_or(0, |r| r.max),
            brightness_step: self.brightness.map_or(1, |r| r.step),
            temperature_min: self.temperature.map_or(0, |r| r.min),
            temperature_max: self.temperature.map_or(0, |r| r.max),
            temperature_step: self.temperature.map_or(0, |r| r.step),
            readable: self.feature.is_some(),
            raw_only: self.feature.is_none(),
            ..base.clone()
        }
    }
}

/// The task running one Litra light on its thread.
pub struct LitraTask {
    base: LitraInfo,
    light: Litra,
}

impl LitraTask {
    pub fn open(hid: Box<dyn Hid>, key: String, model: Model, name: Option<String>, saved: Option<LightState>) -> Self {
        Self::open_with_identity(hid, key, model, name, saved, false)
    }

    /// `ambiguous`: two lights share this identity (no usable serial), so changes and saved state are refused.
    pub fn open_with_identity(
        hid: Box<dyn Hid>,
        key: String,
        model: Model,
        name: Option<String>,
        saved: Option<LightState>,
        ambiguous: bool,
    ) -> Self {
        let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("Logitech {}", model.name()));
        let mut info = LitraInfo::default_for(key, model, name, saved);
        if ambiguous {
            info.editable = false;
            info.problem = Some(
                "two identical Logitech Litra lights have no usable serial number: PeriHub cannot tell them apart, so changes and saved state are disabled"
                    .into(),
            );
        }
        let state = info.state;
        let label = format!("Logitech {}", model.name());
        let mut light = Litra::new(hid, model, state, label);
        light.connect(&mut info);
        if ambiguous {
            info.editable = false;
            let why = "two identical Logitech Litra lights have no usable serial number: PeriHub cannot tell them apart, so changes and saved state are disabled";
            info.problem = Some(match info.problem.take() {
                Some(problem) => format!("{why} ({problem})"),
                None => why.into(),
            });
        }
        let base = light.info(&info);
        Self { base, light }
    }

    pub fn info(&self) -> &LitraInfo {
        &self.base
    }

    pub fn live(&mut self) -> Result<LitraInfo> {
        if self.light.feature.is_some()
            && let Err(error) = self.light.read_state()
        {
            log::debug!("{}: reading its state: {error}", self.base.model);
        }
        Ok(self.light.info(&self.base))
    }

    pub fn set(&mut self, change: Change) -> Result<LitraInfo> {
        crate::writes::refuse_if_read_only()?;
        if !self.base.editable {
            return Err(Error::Invalid(
                self.base.problem.clone().unwrap_or_else(|| "this light can only be read".into()),
            ));
        }
        self.light.apply(change)?;
        let info = self.light.info(&self.base);
        self.base.state = info.state;
        log::info!("{}: {change:?}", self.base.model);
        Ok(info)
    }
}

impl DeviceTask for LitraTask {
    fn tick(&mut self) -> Result<Duration> {
        Ok(Duration::from_secs(30))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use super::*;

    /// The synthetic light's answers to each write, returned as zero or more reports to read next.
    type Replies = Box<dyn FnMut(&[u8]) -> Vec<Vec<u8>> + Send>;

    struct Fake {
        written: Arc<Mutex<Vec<Vec<u8>>>>,
        replies: Arc<Mutex<Replies>>,
        pending: Arc<Mutex<VecDeque<Vec<u8>>>>,
    }

    impl Fake {
        fn new(respond: impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static) -> Self {
            Self { written: Arc::default(), replies: Arc::new(Mutex::new(Box::new(respond))), pending: Arc::default() }
        }
    }

    impl Hid for Fake {
        fn write(&self, data: &[u8]) -> Result<usize> {
            self.written.lock().unwrap().push(data.to_vec());
            let replies = (self.replies.lock().unwrap())(data);
            self.pending.lock().unwrap().extend(replies);
            Ok(data.len())
        }

        fn read_timeout(&self, buf: &mut [u8], _: i32) -> Result<usize> {
            match self.pending.lock().unwrap().pop_front() {
                Some(report) => {
                    buf[..report.len()].copy_from_slice(&report);
                    Ok(report.len())
                }
                None => Err(Error::Timeout),
            }
        }

        fn send_feature(&self, _: &[u8]) -> Result<()> {
            Ok(())
        }

        fn get_feature(&self, _: &mut [u8]) -> Result<usize> {
            Ok(0)
        }
    }

    fn reply(request: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut report = vec![0u8; 20];
        report[0] = 0x11;
        report[1] = request[1];
        report[2..4].copy_from_slice(&request[2..4]);
        report[4..4 + payload.len()].copy_from_slice(payload);
        report
    }

    fn error(request: &[u8], code: u8) -> Vec<u8> {
        let mut report = vec![0u8; 20];
        report[0] = 0x11;
        report[1] = 0xFF;
        report[2] = 0xFF;
        report[3] = request[2];
        report[4] = request[3];
        report[5] = code;
        report
    }

    #[test]
    fn the_fixed_report_has_the_documented_bytes() {
        let on = raw_report(Model::Glow, Change::Power { on: true }).unwrap();
        assert_eq!(&on[..5], &[0x11, 0xFF, 0x04, 0x1C, 1]);
        assert_eq!(raw_report(Model::Glow, Change::Power { on: false }).unwrap()[4], 0);
        let lumens = percent_to_lumens(Model::Glow, 50).unwrap();
        let bright = raw_report(Model::Glow, Change::Brightness { lumens }).unwrap();
        assert_eq!(&bright[3..6], &[0x4C, 0, 0x87], "50% of 20..250 lm is 135 lm");
        let temp = raw_report(Model::Beam, Change::Temperature { kelvin: 4600 }).unwrap();
        assert_eq!(&temp[3..6], &[0x9C, 0x11, 0xF8]);
        assert!(raw_report(Model::Glow, Change::Brightness { lumens: 10 }).is_err());
        assert!(raw_report(Model::Beam, Change::Brightness { lumens: 251 }).is_ok(), "Beam goes to 400 lm");
        assert_eq!(lumens_to_percent(Model::Glow, 250), 100);
        assert_eq!(percent_to_lumens(Model::Beam, 100).unwrap(), 400);
    }

    #[test]
    fn a_light_that_answers_hidpp_is_read_and_written_back() {
        let state = Arc::new(Mutex::new(LightState { on: true, brightness_lumens: 100, temperature_kelvin: 4000 }));
        let sim = state.clone();
        let fake = Fake::new(move |request| {
            let index = request[2];
            let function = request[3] >> 4;
            let p = &request[4..];
            if index == 0 && function == 1 {
                return vec![reply(request, &[4, 5, 0x5A])];
            }
            if index == 0 && function == 0 {
                return vec![reply(request, &[6, 0, 1])];
            }
            let mut s = sim.lock().unwrap();
            let payload: Vec<u8> = match function {
                0 => vec![u8::from(s.on)],
                1 => {
                    s.on = p[0] & 1 != 0;
                    vec![]
                }
                2 => vec![0x02, 0, 20, 0, 250, 0, 1],
                3 => s.brightness_lumens.to_be_bytes().to_vec(),
                4 => {
                    s.brightness_lumens = u16::from_be_bytes([p[0], p[1]]);
                    vec![]
                }
                7 => vec![0x02, 0x0A, 0x8C, 0x19, 0x64, 0, 100],
                8 => s.temperature_kelvin.to_be_bytes().to_vec(),
                9 => {
                    s.temperature_kelvin = u16::from_be_bytes([p[0], p[1]]);
                    vec![]
                }
                _ => return vec![error(request, 0x07)],
            };
            vec![reply(request, &payload)]
        });
        let written = fake.written.clone();
        let mut task = LitraTask::open(Box::new(fake), "k".into(), Model::Glow, Some("Litra Glow".into()), None);
        assert!(task.base.readable && !task.base.raw_only);
        assert_eq!(task.base.state, LightState { on: true, brightness_lumens: 100, temperature_kelvin: 4000 });
        let info = task.set(Change::Power { on: false }).unwrap();
        assert!(!info.state.on);
        let info = task.set(Change::Brightness { lumens: 150 }).unwrap();
        assert_eq!(info.state.brightness_lumens, 150);
        let info = task.set(Change::Temperature { kelvin: 5000 }).unwrap();
        assert_eq!(info.state.temperature_kelvin, 5000);
        assert!(written.lock().unwrap().iter().any(|r| r[2] == 6 && r[3] >> 4 == 4 && r[4] == 0 && r[5] == 150));
    }

    #[test]
    fn a_light_without_hidpp_falls_back_to_the_fixed_report() {
        let fake = Fake::new(|request| {
            if request[2] == 0 {
                return vec![error(request, 0x07)];
            }
            vec![]
        });
        let written = fake.written.clone();
        let mut task = LitraTask::open(Box::new(fake), "k".into(), Model::Glow, None, None);
        assert!(task.base.raw_only && !task.base.readable);
        let info = task.set(Change::Power { on: true }).unwrap();
        assert!(info.state.on);
        let info = task.set(Change::Temperature { kelvin: 4000 }).unwrap();
        assert_eq!(info.state.temperature_kelvin, 4000);
        let packets = written.lock().unwrap();
        assert!(packets.iter().any(|r| r[..5] == [0x11, 0xFF, 0x04, 0x1C, 1]));
        assert!(packets.iter().any(|r| r[3] == 0x9C && r[4..6] == [0x0F, 0xA0]));
    }
}
