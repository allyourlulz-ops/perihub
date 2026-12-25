//! Microsoft Classic and Pro IntelliMouse (`045e:0823`, `045e:082a`): feature report `0x24` for
//! requests and input report `0x27` for their answers, read by control transfer. Facts only,
//! written in PeriHub's own words in `docs/protocols/openmouse-drivers.md` (from OpenMouse
//! mouse-protocol, AGPL-3.0, clean-room: no code copied). No pairing commands.

use std::time::{Duration, Instant};

use super::super::{Choice, Command, DpiLimits, Effect, Io, Reading, Settings};
use crate::error::{Error, Result};

const REPORT_WRITE: u8 = 0x24;
const REPORT_READ: u8 = 0x27;
const PROP_DPI_WRITE: u8 = 0x96;
const PROP_DPI_READ: u8 = 0x97;
const PROP_POLLING_WRITE: u8 = 0x83;
const PROP_POLLING_READ: u8 = 0x84;
const PROP_DISTANCE_WRITE: u8 = 0xb8;
const PROP_DISTANCE_READ: u8 = 0xb6;
const LIFT_OFF_OPTION: &str = "lift_off";
const RESPONSE_LEN: usize = 73;
const WAIT_FIRST: Duration = Duration::from_millis(50);
const WAIT_RETRY: Duration = Duration::from_millis(10);
const READ_TIMEOUT: Duration = Duration::from_millis(1000);
const WRITE_WAIT_CLASSIC: Duration = Duration::from_millis(50);
const WRITE_WAIT_PRO: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Classic,
    Pro,
}

pub(super) struct Driver {
    kind: Kind,
    read: bool,
}

const fn command(prefix: &'static [u8], effect: Effect, name: &'static str) -> Command {
    Command { prefix, at: 0, effect, name }
}

fn polling_rate(code: u8) -> u16 {
    match code {
        0x02 => 125,
        0x01 => 500,
        _ => 1000,
    }
}

fn polling_code(hz: u16) -> Option<u8> {
    Some(match hz {
        125 => 0x02,
        500 => 0x01,
        1000 => 0x00,
        _ => return None,
    })
}

impl Kind {
    fn report_len(self) -> usize {
        match self {
            Kind::Classic => 32,
            Kind::Pro => 73,
        }
    }

    fn write_wait(self) -> Duration {
        match self {
            Kind::Classic => WRITE_WAIT_CLASSIC,
            Kind::Pro => WRITE_WAIT_PRO,
        }
    }

    fn dpi_limits(self) -> DpiLimits {
        match self {
            Kind::Classic => DpiLimits { min: 400, max: 3200, step: 200 },
            Kind::Pro => DpiLimits { min: 200, max: 16_000, step: 50 },
        }
    }

    /// Offset of the property value in the report buffer, its report number first.
    fn read_offset(self) -> usize {
        match self {
            Kind::Classic => 5,
            Kind::Pro => 4,
        }
    }
}

impl Driver {
    pub(super) fn new(kind: Kind) -> Self {
        Self { kind, read: false }
    }

    pub(super) fn commands(&self) -> Vec<Command> {
        match self.kind {
            Kind::Classic => vec![
                command(&[REPORT_WRITE, PROP_DPI_READ, 0x01], Effect::Read, "read DPI"),
                command(&[REPORT_WRITE, PROP_DPI_WRITE], Effect::Change, "set DPI"),
            ],
            Kind::Pro => vec![
                command(&[REPORT_WRITE, PROP_DPI_READ, 0x01], Effect::Read, "read DPI"),
                command(&[REPORT_WRITE, PROP_POLLING_READ, 0x01], Effect::Read, "read polling rate"),
                command(&[REPORT_WRITE, PROP_DISTANCE_READ, 0x01], Effect::Read, "read lift-off distance"),
                command(&[REPORT_WRITE, PROP_DPI_WRITE], Effect::Change, "set DPI"),
                command(&[REPORT_WRITE, PROP_POLLING_WRITE], Effect::Change, "set polling rate"),
                command(&[REPORT_WRITE, PROP_DISTANCE_WRITE], Effect::Change, "set lift-off distance"),
            ],
        }
    }

    fn send_property(&self, io: &mut Io, property: u8, data: &[u8]) -> Result<()> {
        let length = self.kind.report_len();
        if data.len() + 3 > length {
            return Err(Error::Invalid("the Microsoft property is too long".into()));
        }
        let mut report = vec![0u8; length];
        report[0] = REPORT_WRITE;
        report[1] = property;
        report[2] = data.len() as u8;
        report[3..3 + data.len()].copy_from_slice(data);
        io.send_numbered(&report)
    }

    fn read_property(&self, io: &mut Io, property: u8, min_len: usize) -> Result<Vec<u8>> {
        self.send_property(io, property, &[0])?;
        let start = Instant::now();
        let mut wait = WAIT_FIRST;
        while start.elapsed() < READ_TIMEOUT {
            std::thread::sleep(wait);
            wait = WAIT_RETRY;
            let mut reply = vec![0u8; RESPONSE_LEN];
            if let Ok(n) = io.read_input_numbered(REPORT_READ, &mut reply)
                && n >= min_len
                && reply[0] == REPORT_READ
                && reply[1] == property
            {
                return Ok(reply);
            }
        }
        Err(Error::Timeout)
    }

    fn write_property(&self, io: &mut Io, property: u8, data: &[u8]) -> Result<()> {
        self.send_property(io, property, data)?;
        std::thread::sleep(self.kind.write_wait());
        Ok(())
    }

    fn read_dpi(&self, io: &mut Io) -> Result<u16> {
        let offset = self.kind.read_offset();
        let reply = self.read_property(io, PROP_DPI_READ, offset + 2)?;
        Ok(u16::from_le_bytes([reply[offset], reply[offset + 1]]))
    }

    fn read_value(&self, io: &mut Io, property: u8) -> Result<u8> {
        let offset = self.kind.read_offset();
        let reply = self.read_property(io, property, offset + 1)?;
        Ok(reply[offset])
    }

    fn write_dpi(&self, io: &mut Io, dpi: u16) -> Result<()> {
        let [low, high] = dpi.to_le_bytes();
        match self.kind {
            Kind::Classic => self.write_property(io, PROP_DPI_WRITE, &[0x00, low, high]),
            Kind::Pro => self.write_property(io, PROP_DPI_WRITE, &[low, high]),
        }
    }

    pub(super) fn read(&mut self, io: &mut Io) -> Result<Reading> {
        let dpi = self.read_dpi(io)?;
        let mut reading = Reading { active_dpi: Some(1), ..Default::default() };
        reading.settings.dpi_levels = vec![dpi];
        reading.limits.dpi = Some(self.kind.dpi_limits());
        match self.kind {
            Kind::Classic => {
                reading.settings.polling_hz = Some(1000);
            }
            Kind::Pro => {
                let polling_hz = polling_rate(self.read_value(io, PROP_POLLING_READ)?);
                let lod = if self.read_value(io, PROP_DISTANCE_READ)? == 0x00 { 0 } else { 1 };
                reading.settings.polling_hz = Some(polling_hz);
                reading.limits.polling_hz = vec![125, 500, 1000];
                reading.settings.options.insert(LIFT_OFF_OPTION.into(), lod);
                reading.limits.options.push(Choice {
                    id: LIFT_OFF_OPTION,
                    label: "Lift-off distance",
                    values: vec![(0, "Low".into()), (1, "High".into())],
                });
            }
        }
        self.read = true;
        Ok(reading)
    }

    pub(super) fn apply(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        if !self.read {
            return Err(Error::Invalid("the Microsoft mouse was not read first".into()));
        }
        let dpi = if to.dpi_levels != from.dpi_levels {
            if to.dpi_levels.len() != 1 {
                return Err(Error::Invalid("DPI stage count".into()));
            }
            let dpi = to.dpi_levels[0];
            let limits = self.kind.dpi_limits();
            if !limits.accepts(dpi) {
                return Err(Error::Invalid(format!(
                    "{dpi} DPI: this device takes {} to {} DPI in steps of {}",
                    limits.min, limits.max, limits.step
                )));
            }
            Some(dpi)
        } else {
            None
        };
        let polling = if to.polling_hz != from.polling_hz {
            if self.kind != Kind::Pro {
                return Err(Error::Invalid("the polling rate of this device is not changed".into()));
            }
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            Some(polling_code(hz).ok_or_else(|| Error::Invalid(format!("{hz} Hz")))?)
        } else {
            None
        };
        let lift_off = if to.options.get(LIFT_OFF_OPTION) != from.options.get(LIFT_OFF_OPTION) {
            if self.kind != Kind::Pro {
                return Err(Error::Invalid("the lift-off distance of this device is not changed".into()));
            }
            let value =
                to.options.get(LIFT_OFF_OPTION).copied().ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
            Some(match value {
                0 => 0x00,
                1 => 0x01,
                _ => return Err(Error::Invalid("lift-off distance".into())),
            })
        } else {
            None
        };
        if let Some(dpi) = dpi {
            self.write_dpi(io, dpi)?;
        }
        if let Some(code) = polling {
            self.write_property(io, PROP_POLLING_WRITE, &[code])?;
        }
        if let Some(code) = lift_off {
            self.write_property(io, PROP_DISTANCE_WRITE, &[code])?;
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
        let root = std::env::temp_dir().join(format!("perihub-test-microsoft-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    struct FakeMouse {
        kind: Kind,
        dpi: u16,
        polling_code: u8,
        lod_code: u8,
        last_property: u8,
    }

    fn fake_hid(fake: Arc<Mutex<FakeMouse>>) -> FakeHid {
        let hid = FakeHid::new(|_| Vec::new());
        let set_state = fake.clone();
        let get_state = fake;
        hid.0.lock().unwrap().numbered = Some((
            Box::new(move |data: &[u8]| {
                let mut state = set_state.lock().unwrap();
                assert_eq!(data[0], REPORT_WRITE);
                assert_eq!(data.len(), state.kind.report_len());
                let (property, length) = (data[1], data[2]);
                state.last_property = property;
                match property {
                    PROP_DPI_WRITE => match state.kind {
                        Kind::Classic => {
                            assert_eq!(length, 3);
                            assert_eq!(data[3], 0);
                            state.dpi = u16::from_le_bytes([data[4], data[5]]);
                        }
                        Kind::Pro => {
                            assert_eq!(length, 2);
                            state.dpi = u16::from_le_bytes([data[3], data[4]]);
                        }
                    },
                    PROP_POLLING_WRITE => {
                        assert_eq!(state.kind, Kind::Pro);
                        assert_eq!(length, 1);
                        state.polling_code = data[3];
                    }
                    PROP_DISTANCE_WRITE => {
                        assert_eq!(state.kind, Kind::Pro);
                        assert_eq!(length, 1);
                        state.lod_code = data[3];
                    }
                    PROP_DPI_READ | PROP_POLLING_READ | PROP_DISTANCE_READ => {
                        assert_eq!(length, 1);
                        assert_eq!(data[3], 0);
                    }
                    other => panic!("unexpected property {other:#04x}"),
                }
                true
            }),
            Box::new(move |id| {
                assert_eq!(id, REPORT_READ);
                let state = get_state.lock().unwrap();
                let mut reply = vec![0u8; RESPONSE_LEN];
                reply[0] = REPORT_READ;
                reply[1] = state.last_property;
                match state.last_property {
                    PROP_DPI_READ => {
                        let offset = state.kind.read_offset();
                        let [low, high] = state.dpi.to_le_bytes();
                        reply[offset] = low;
                        reply[offset + 1] = high;
                    }
                    PROP_POLLING_READ => reply[4] = state.polling_code,
                    PROP_DISTANCE_READ => reply[4] = state.lod_code,
                    other => panic!("unexpected read property {other:#04x}"),
                }
                Some(reply)
            }),
        ));
        hid
    }

    #[test]
    fn classic_microsoft_mouse_reads_and_changes_dpi_only() {
        let fake = Arc::new(Mutex::new(FakeMouse {
            kind: Kind::Classic,
            dpi: 1600,
            polling_code: 0,
            lod_code: 0,
            last_property: 0,
        }));
        let hid = fake_hid(fake.clone());
        let sent = hid.clone();
        let model = find(0x045e, 0x0823).expect("Microsoft Classic mouse");
        let mut task = start_for_test(Box::new(hid), model, 0x0823, true, temp("classic")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.active_dpi, Some(1));
        assert_eq!(task.info.settings.dpi_levels, vec![1600]);
        assert_eq!(task.info.settings.polling_hz, Some(1000));
        assert_eq!(task.info.limits.dpi.map(|l| (l.min, l.max, l.step)), Some((400, 3200, 200)));
        assert!(task.info.limits.polling_hz.is_empty(), "Classic polling rate is fixed");
        assert!(task.info.limits.options.is_empty(), "Classic has no lift-off distance");
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[0] = 3200;
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        assert_eq!(fake.lock().unwrap().dpi, 3200);
        let sent = sent.sent();
        let dpi_write = sent.iter().find(|r| r[1] == PROP_DPI_WRITE).expect("DPI write sent");
        assert_eq!(dpi_write.len(), 32);
        assert_eq!(&dpi_write[..6], &[0x24, 0x96, 3, 0, 0x80, 0x0c], "3200 DPI in the Classic layout");
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn pro_microsoft_mouse_reads_and_changes_dpi_polling_and_lift_off() {
        let fake = Arc::new(Mutex::new(FakeMouse {
            kind: Kind::Pro,
            dpi: 800,
            polling_code: 0x01,
            lod_code: 0x04,
            last_property: 0,
        }));
        let hid = fake_hid(fake.clone());
        let sent = hid.clone();
        let model = find(0x045e, 0x082a).expect("Microsoft Pro mouse");
        let mut task = start_for_test(Box::new(hid), model, 0x082a, true, temp("pro")).unwrap();
        assert_eq!(task.info.problem, None);
        assert_eq!(task.info.active_dpi, Some(1));
        assert_eq!(task.info.settings.dpi_levels, vec![800]);
        assert_eq!(task.info.settings.polling_hz, Some(500));
        assert_eq!(task.info.settings.options.get(LIFT_OFF_OPTION), Some(&1), "calibrated values read as High");
        assert_eq!(task.info.limits.dpi.map(|l| (l.min, l.max, l.step)), Some((200, 16_000, 50)));
        assert_eq!(task.info.limits.polling_hz, vec![125, 500, 1000]);
        let lod = task.info.limits.options.iter().find(|choice| choice.id == LIFT_OFF_OPTION).unwrap();
        assert_eq!(lod.values.iter().map(|(code, _)| *code).collect::<Vec<_>>(), vec![0, 1]);
        let mut wanted = task.info.settings.clone();
        wanted.dpi_levels[0] = 1600;
        wanted.polling_hz = Some(125);
        wanted.options.insert(LIFT_OFF_OPTION.into(), 0);
        task.change(&wanted, false, None).unwrap();
        assert_eq!(task.info.settings, wanted);
        {
            let state = fake.lock().unwrap();
            assert_eq!(state.dpi, 1600);
            assert_eq!(state.polling_code, 0x02);
            assert_eq!(state.lod_code, 0x00);
        }
        let sent = sent.sent();
        let write = |property: u8| sent.iter().find(|r| r[1] == property).expect("write sent");
        let dpi_write = write(PROP_DPI_WRITE);
        assert_eq!(dpi_write.len(), 73);
        assert_eq!(&dpi_write[..5], &[0x24, 0x96, 2, 0x40, 0x06], "1600 DPI in the Pro layout");
        assert_eq!(&write(PROP_POLLING_WRITE)[..4], &[0x24, 0x83, 1, 0x02], "125 Hz code");
        assert_eq!(&write(PROP_DISTANCE_WRITE)[..4], &[0x24, 0xb8, 1, 0x00], "Low lift-off code");
        let _ = std::fs::remove_dir_all(task.backups());
    }

    #[test]
    fn microsoft_rate_and_dpi_tables_hold_for_every_value() {
        for code in 0..=u8::MAX {
            let hz = polling_rate(code);
            assert!(matches!(hz, 125 | 500 | 1000), "{code:#04x} -> {hz}");
            assert_eq!(polling_rate(polling_code(hz).expect("a known rate")), hz);
        }
        for hz in 0..=u16::MAX {
            if let Some(code) = polling_code(hz) {
                assert_eq!(polling_rate(code), hz);
            }
        }
        for kind in [Kind::Classic, Kind::Pro] {
            let limits = kind.dpi_limits();
            assert!(limits.accepts(limits.min), "{kind:?}");
            assert!(limits.accepts(limits.max), "{kind:?}");
            assert!(kind.read_offset() + 2 <= RESPONSE_LEN, "{kind:?}");
            assert!(kind.report_len() >= 3 + 3, "{kind:?}");
            for dpi in 0..=u16::MAX {
                if limits.accepts(dpi) {
                    assert!((limits.min..=limits.max).contains(&dpi));
                    assert!((dpi - limits.min).is_multiple_of(limits.step));
                }
            }
        }
    }
}
