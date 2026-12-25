//! Deep fuzz tests: random bytes, random records and random JSON through every parser that reads
//! what a device, a capture, a transcript or the settings file gives. A parser may return an error or
//! nothing; it may never panic, hang or allocate without bound.
//!
//! Every test is deterministic: a fixed seed per test with SplitMix64, so a failure is reproducible.
//! `PERIHUB_FUZZ_ITERATIONS` sets the number of cases of each test; the defaults keep `cargo test`
//! quick, and a deep run raises it (for example to 100).

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use perihub_core::color::Rgb;
use perihub_core::config::AppConfig;
use perihub_core::effects::{KeyboardLighting, NO_PRESSES};
use perihub_core::feature_reports;
use perihub_core::game_lighting::state;
use perihub_core::hid_descriptor;
use perihub_core::hidpp::controls::parse_pointer;
use perihub_core::hidpp::macros;
use perihub_core::hidpp::pairing::{self, Family as PairingFamily};
use perihub_core::hidpp::profile::{self, ButtonAction, ExtendedProfile, LedEffect, ProfileSettings};
use perihub_core::kblayout;
use perihub_core::ledmap::LedMap;
use perihub_core::peripheral::task::Driver;
use perihub_core::peripheral::{self, Command, Effect, Hid, Io, Settings};
use perihub_core::quick::QuickAction;
use perihub_core::replay::{
    self, Access, Classifier, Device, Event, FORMAT, Family, Op, Private, Recording, Transcript, VERSION,
};
use perihub_core::usbcap::descriptors::{self, Interface};
use perihub_core::usbcap::packet;
use perihub_core::usbcap::pcap::{self, Frame, Link, PcapStream, UsbmonStream};
use perihub_core::usbcap::serial;
use perihub_core::usbcap::summary::{self, Step, Target};
use perihub_core::usbcap::Other;
use perihub_core::Error;
use serde_json::{Value, json};

/// A small deterministic PRNG (SplitMix64): the same seed gives the same cases on every run.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn u32(&mut self) -> u32 {
        self.next() as u32
    }

    fn bool(&mut self) -> bool {
        self.next() & 1 == 0
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }

    fn byte(&mut self) -> u8 {
        self.next() as u8
    }

    fn bytes(&mut self, max: usize) -> Vec<u8> {
        let len = self.below(max.saturating_add(1));
        (0..len).map(|_| self.byte()).collect()
    }

    fn string(&mut self, max: usize) -> String {
        const CHARS: &[char] = &[
            'a', 'Z', '0', '9', ' ', '#', ':', '/', '\\', '"', '{', '}', '[', ']', '(', ')', ',', '.', '-', '_', '+',
            '=', '\t', '\n', '\0', 'é', '😀',
        ];
        let len = self.below(max.saturating_add(1));
        (0..len).map(|_| CHARS[self.below(CHARS.len())]).collect()
    }
}

fn iterations(default: usize) -> usize {
    std::env::var("PERIHUB_FUZZ_ITERATIONS").ok().and_then(|v| v.parse().ok()).unwrap_or(default).max(1)
}

/// Runs `case` on the cases of one test, and names the case that panicked so it can be reproduced.
fn fuzz(name: &str, seed: u64, default_iterations: usize, mut case: impl FnMut(&mut Rng)) {
    let total = iterations(default_iterations);
    for i in 0..total {
        let mut rng = Rng::new(seed.wrapping_add((i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)));
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| case(&mut rng))) {
            eprintln!("fuzz {name}: case {i} panicked (seed {seed:#x})");
            resume_unwind(payload);
        }
    }
}

fn fuzz_commands() -> Vec<Command> {
    vec![
        Command { prefix: &[0x01], at: 0, effect: Effect::Read, name: "read" },
        Command { prefix: &[0x02], at: 0, effect: Effect::Change, name: "change" },
        Command { prefix: &[0x03, 0x04], at: 1, effect: Effect::Save, name: "save" },
    ]
}

fn check_descriptor(descriptor: &[u8]) {
    let _ = peripheral::descriptor_carries_typing(descriptor);
    let plan = feature_reports::plan(descriptor);
    assert!(plan.len() <= feature_reports::MAX_REPORTS, "{} requests", plan.len());
    let total: u32 = plan.iter().map(|r| r.length).sum();
    assert!(total <= feature_reports::MAX_BYTES, "{total} bytes planned");
    assert!(
        plan.iter().all(|r| r.length > 0 && r.length <= feature_reports::MAX_REPORT_LENGTH),
        "a request outside the limits: {plan:?}"
    );
    if let Some(top) = hid_descriptor::summarize(descriptor) {
        assert!(!top.is_empty(), "an empty summary is not some");
        for collection in &top {
            for report in &collection.reports {
                assert!(report.input + report.output + report.feature > 0, "empty report listed: {report:?}");
            }
        }
    }
}

#[test]
fn fuzz_hid_descriptors_and_feature_report_plans() {
    fuzz("hid descriptors", 0x5eed_4849, 3000, |rng| {
        check_descriptor(&rng.bytes(300));
        // Item-shaped bytes: a prefix and as many data bytes as the prefix says.
        let mut crafted = Vec::new();
        while crafted.len() < 200 {
            let prefix = rng.byte();
            crafted.push(prefix);
            let size = match prefix & 0x03 {
                3 => 4,
                n => usize::from(n),
            };
            for _ in 0..size {
                crafted.push(rng.byte());
            }
        }
        check_descriptor(&crafted);
        // A valid boot mouse with a few bytes corrupted.
        let mut valid = vec![
            0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15,
            0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01, 0x05, 0x01,
            0x09, 0x30, 0x09, 0x31, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x02, 0x81, 0x06, 0xc0, 0xc0,
        ];
        for _ in 0..rng.below(4) {
            let at = rng.below(valid.len());
            valid[at] = rng.byte();
        }
        check_descriptor(&valid);
    });
}

#[test]
fn fuzz_pcap_and_usbmon_streams() {
    fuzz("pcap streams", 0x5eed_5043, 1500, |rng| {
        let bytes = rng.bytes(512);
        let _ = pcap::read(&bytes);
        let mut whole = PcapStream::default();
        let frames = whole.push(&bytes);
        let mut piecewise = PcapStream::default();
        let mut pieces = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let end = (at + 1 + rng.below(23)).min(bytes.len());
            pieces.extend(piecewise.push(&bytes[at..end]));
            at = end;
        }
        assert_eq!(frames, pieces, "feeding a pcap in pieces changed its frames");
        assert_eq!(whole.error.is_some(), piecewise.error.is_some(), "feeding a pcap in pieces changed its error");
    });
    fuzz("pcap round trip", 0x5eed_5044, 800, |rng| {
        for link in [Link::UsbPcap, Link::UsbLinux, Link::UsbLinuxMmapped] {
            let frames: Vec<Frame> = (0..rng.below(6))
                .map(|_| Frame { time_us: (rng.next() % 4_000_000_000_000_000) as i64, data: rng.bytes(64) })
                .collect();
            let bytes = pcap::write(link, &frames);
            let (got_link, got_frames) = pcap::read(&bytes).expect("a written pcap reads");
            assert_eq!(got_link, link);
            assert_eq!(got_frames, frames);
            let mut stream = PcapStream::default();
            let mut pieces = Vec::new();
            let mut at = 0;
            while at < bytes.len() {
                let end = (at + 1 + rng.below(23)).min(bytes.len());
                pieces.extend(stream.push(&bytes[at..end]));
                at = end;
            }
            assert_eq!(pieces, frames, "a written pcap fed in pieces reads the same frames");
        }
    });
    fuzz("usbmon streams", 0x5eed_5554, 1500, |rng| {
        let bytes = rng.bytes(512);
        let mut whole = UsbmonStream::default();
        let frames = whole.push(&bytes);
        let mut piecewise = UsbmonStream::default();
        let mut pieces = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let end = (at + 1 + rng.below(15)).min(bytes.len());
            pieces.extend(piecewise.push(&bytes[at..end]));
            at = end;
        }
        assert_eq!(frames, pieces, "feeding usbmon in pieces changed its frames");
        // One complete event with arbitrary header bytes, huge times included.
        let len = rng.below(32);
        let mut event = vec![0u8; 48];
        for byte in &mut event {
            *byte = rng.byte();
        }
        event[36..40].copy_from_slice(&(len as u32).to_le_bytes());
        let secs = i64::from_le_bytes(event[16..24].try_into().unwrap());
        let micros = i32::from_le_bytes(event[24..28].try_into().unwrap());
        event.extend((0..len).map(|_| rng.byte()));
        let mut stream = UsbmonStream::default();
        let one = stream.push(&event);
        assert_eq!(one.len(), 1, "a complete usbmon event is one frame");
        assert_eq!(one[0].data.len(), 48 + len);
        assert_eq!(one[0].time_us, secs.saturating_mul(1_000_000).saturating_add(i64::from(micros)));
    });
}

fn shaped_frame(rng: &mut Rng, bus: u16, address: u16) -> Vec<u8> {
    if rng.bool() {
        // USBPcap's header (27 bytes, 28 with the control stage), then the data.
        let stage = rng.bool();
        let header: u16 = if stage { 28 } else { 27 };
        let data = rng.bytes(64);
        let mut d = Vec::new();
        d.extend_from_slice(&header.to_le_bytes());
        d.extend_from_slice(&rng.next().to_le_bytes());
        d.extend_from_slice(&rng.u32().to_le_bytes());
        d.extend_from_slice(&0u16.to_le_bytes());
        d.push(rng.byte());
        d.extend_from_slice(&bus.to_le_bytes());
        d.extend_from_slice(&address.to_le_bytes());
        d.push(rng.byte());
        d.push(rng.byte() % 4);
        d.extend_from_slice(&(data.len() as u32).to_le_bytes());
        if stage {
            d.push(rng.byte() % 4);
        }
        d.extend_from_slice(&data);
        d
    } else {
        // usbmon's 48-byte header, then the data.
        let data = rng.bytes(64);
        let mut d = vec![0u8; 48];
        for byte in &mut d {
            *byte = rng.byte();
        }
        d[8] = b"SCEx"[rng.below(4)];
        d[9] = rng.byte() % 4;
        d[11] = address as u8;
        d[12..14].copy_from_slice(&bus.to_le_bytes());
        let data_flag = rng.byte() % 2;
        d[15] = data_flag;
        let captured: u32 = if data_flag == 0 { data.len() as u32 } else { 0 };
        d[36..40].copy_from_slice(&captured.to_le_bytes());
        d.extend_from_slice(&data);
        d
    }
}

fn device_descriptors(rng: &mut Rng, vendor: u16, product: u16) -> Vec<u8> {
    let mut d = vec![0u8; 18];
    d[0] = 18;
    d[1] = 1;
    d[8..10].copy_from_slice(&vendor.to_le_bytes());
    d[10..12].copy_from_slice(&product.to_le_bytes());
    d[14] = rng.byte();
    d[15] = rng.byte();
    d[16] = rng.byte();
    d.extend(rng.bytes(64));
    d
}

#[test]
fn fuzz_usb_capture_packets_transfers_and_summaries() {
    fuzz("usb captures", 0x5eed_5553, 600, |rng| {
        let (vendor, product) = (rng.next() as u16, rng.next() as u16);
        let (bus, address) = (rng.next() as u16, rng.next() as u16);
        let mut frames = Vec::new();
        for _ in 0..rng.below(10) {
            let data = if rng.bool() { shaped_frame(rng, bus, address) } else { rng.bytes(120) };
            frames.push(Frame { time_us: rng.next() as i64, data });
        }
        for link in [Link::UsbPcap, Link::UsbLinux, Link::UsbLinuxMmapped] {
            let packets: Vec<_> = frames.iter().filter_map(|frame| packet::parse(link, frame)).collect();
            let transfers = packet::transfers(packets);
            assert!(transfers.len() <= frames.len(), "{} transfers from {} frames", transfers.len(), frames.len());
            let target = Target {
                vendor_id: if rng.bool() { vendor } else { 0 },
                product_id: if rng.bool() { product } else { 0 },
                addresses: if rng.bool() { vec![(bus, address)] } else { Vec::new() },
                usb_descriptors: rng.bool().then(|| device_descriptors(rng, vendor, product)),
                report_descriptors: vec![(rng.byte(), rng.bytes(64))],
                others: Some(
                    (0..rng.below(3))
                        .map(|_| Other {
                            bus: rng.next() as u16,
                            address: rng.next() as u16,
                            ids: rng.bool().then(|| (rng.next() as u16, rng.next() as u16)),
                            seconds: BTreeMap::from([(rng.next() as i64, rng.u32())]),
                        })
                        .collect(),
                ),
                serial: Some(format!("AB12CD{:02X}", rng.byte())),
            };
            let steps: Vec<Step> =
                (0..rng.below(4)).map(|_| Step { at_ms: rng.next() as i64, name: rng.string(8) }).collect();
            let summary = summary::summarize(link, &frames, &target, &steps, "fuzz");
            assert!(summary.transfers <= frames.len(), "more transfers than frames");
            assert!(summary.text.len() <= summary::MAX_TEXT + 400, "summary is {} chars", summary.text.len());
            if !summary.found {
                assert_eq!(summary.transfers, 0, "nothing found but transfers counted");
            }
        }
    });
}

#[test]
fn fuzz_usb_descriptors_and_serial_hiding() {
    fuzz("usb descriptors", 0x5eed_4445, 2500, |rng| {
        let data = rng.bytes(160);
        let _ = descriptors::device_descriptor(&data);
        for interface in &descriptors::interfaces(&data) {
            let report = rng.bytes(64);
            let _ = descriptors::inputs(interface, Some(report.as_slice()));
            let _ = descriptors::inputs(interface, None);
        }
        let interface = Interface {
            number: rng.byte(),
            class: rng.byte(),
            subclass: rng.byte(),
            protocol: rng.byte(),
            endpoints: BTreeSet::new(),
        };
        let _ = descriptors::inputs(&interface, Some(data.as_slice()));
        let _ = descriptors::inputs(&interface, None);
        if let Some(text) = serial::from_string_descriptor(&data) {
            assert!(serial::tells_units_apart(&text), "{text:?} does not tell units apart");
        }
        let wanted = rng.string(14);
        let ranges = serial::find(&data, &wanted);
        let mut last = 0;
        for range in &ranges {
            assert!(range.start < range.end && range.end <= data.len(), "{range:?} outside {}", data.len());
            assert!(range.start >= last, "ranges overlap or are out of order");
            last = range.end;
        }
        let found = serial::find_any(&data, &[wanted, "AB12CD34".into()]);
        let hidden = serial::hex_hiding(&data, &found);
        assert_eq!(hidden.len(), data.len() * 2, "one two-digit word per byte");
        let short = summary::hex_short_hiding(&data, &found);
        assert!(short.len() <= data.len() * 2 + 16);
        assert!(!short.contains("zz"));
    });
}

fn random_event(rng: &mut Rng) -> Event {
    let ops = [Op::Write, Op::Read, Op::FeatureSet, Op::FeatureGet, Op::InputGet, Op::Descriptor, Op::Mark];
    let op = ops[rng.below(ops.len())];
    if op == Op::Mark {
        return Event::mark(&rng.string(12));
    }
    let report_id = if matches!(op, Op::FeatureGet | Op::InputGet) || rng.bool() { Some(rng.byte()) } else { None };
    let collection = ["main", "short", "other"][rng.below(3)];
    Event::new(op, collection, report_id, &rng.bytes(48))
}

fn random_transcript(rng: &mut Rng) -> Transcript {
    Transcript {
        format: FORMAT.into(),
        version: VERSION,
        device: Device {
            vendor_id: format!("{:04x}", rng.next() as u16),
            product_id: format!("{:04x}", rng.next() as u16),
            name: rng.string(12),
        },
        family: [Family::Peripheral, Family::HidppReceiver, Family::HidppMouse, Family::CorsairBragi][rng.below(4)],
        access: if rng.bool() { Access::ReadOnly } else { Access::ReadWrite },
        slot: rng.bool().then(|| rng.byte()),
        recorded_by: rng.bool().then(|| rng.string(10)),
        source: rng.bool().then(|| rng.string(10)),
        notes: (0..rng.below(3)).map(|_| rng.string(12)).collect(),
        expect: rng.bool().then(|| json!({ "value": rng.u32() })),
        events: (0..rng.below(8)).map(|_| random_event(rng)).collect(),
    }
}

#[test]
fn fuzz_transcripts_and_events() {
    // A length no machine could hold is refused, not allocated.
    let huge_len = r#"{"format":"perihub-transcript","version":1,"device":{"vendor_id":"045e","product_id":"0823","name":"x"},"family":"peripheral","access":"read-only","events":[{"op":"write","data":"01","len":18446744073709551615}]}"#;
    assert!(Transcript::from_json(huge_len).is_err(), "a huge length must be refused");
    fuzz("transcripts", 0x5eed_5250, 1000, |rng| {
        let text = rng.string(80);
        let _ = Transcript::from_json(&text);
        let transcript = random_transcript(rng);
        let json = transcript.to_json();
        let parsed = Transcript::from_json(&json).unwrap_or_else(|e| panic!("{e}\n{json}"));
        assert_eq!(parsed, transcript, "a transcript must survive its own JSON");
        // JSON changed at random characters is parsed or refused, never a panic.
        let mut chars: Vec<char> = json.chars().collect();
        for _ in 0..rng.below(4) {
            if chars.is_empty() {
                break;
            }
            let at = rng.below(chars.len());
            let replacement = rng.string(1).chars().next().unwrap_or(' ');
            match rng.below(3) {
                0 => chars[at] = replacement,
                1 => {
                    chars.remove(at);
                }
                _ => chars.insert(at, replacement),
            }
        }
        let _ = Transcript::from_json(&chars.into_iter().collect::<String>());
        // Whatever a valid transcript holds, classification and replay construction do not panic.
        for classifier in [Classifier::Commands(fuzz_commands()), Classifier::Hidpp, Classifier::Bragi] {
            let _ = replay::access_of(&parsed.events, &classifier);
            if let Ok(simulation) = replay::Replay::new(&parsed, classifier) {
                let _ = simulation.sent();
                let _ = simulation.unused();
                let _ = simulation.has_collection("main");
            }
        }
        let mut events = parsed.events.clone();
        replay::anonymize(&mut events, &[Private { request: &[0x05, 0x82], at: 0, answer: 2..6 }]);
        replay::anonymize_hidpp(&mut events, &[(4, 0x0003)]);
        replay::cut_to_fit(&mut events, rng.below(200));
        let _ = replay::json_size(&events);
    });
    fuzz("event patterns", 0x5eed_4556, 2000, |rng| {
        let words: Vec<String> = (0..rng.below(6))
            .map(|_| match rng.below(4) {
                0 => "xx".to_string(),
                1 => format!("{:02x}", rng.byte()),
                2 => format!("{:02X}", rng.byte()),
                _ => rng.string(4),
            })
            .collect();
        let event = Event {
            op: Op::Write,
            collection: "main".into(),
            report_id: None,
            data: words.join(" "),
            len: rng.bool().then(|| rng.below(100_000)),
            text: String::new(),
        };
        if let Ok(pattern) = event.pattern() {
            let bytes = event.bytes().expect("bytes after a pattern");
            assert_eq!(bytes.len(), pattern.len());
            if let Some(len) = event.len {
                assert_eq!(bytes.len(), len);
            }
        }
        let huge = Event { len: Some(usize::MAX), ..event.clone() };
        assert!(huge.pattern().is_err(), "a huge length is refused instead of allocated");
        let signed = Event { data: "+a".into(), len: None, ..event.clone() };
        assert!(signed.pattern().is_err(), "\"+a\" is not a two-digit hex byte");
    });
}

#[derive(Default)]
struct ToyHid {
    input_reports: Mutex<Vec<Vec<u8>>>,
    sent: Mutex<Vec<Vec<u8>>>,
}

impl Hid for ToyHid {
    fn write(&self, data: &[u8]) -> perihub_core::Result<usize> {
        self.sent.lock().unwrap().push(data.to_vec());
        Ok(data.len())
    }
    fn read_timeout(&self, _buf: &mut [u8], _timeout_ms: i32) -> perihub_core::Result<usize> {
        Ok(0)
    }
    fn send_feature(&self, data: &[u8]) -> perihub_core::Result<()> {
        self.sent.lock().unwrap().push(data.to_vec());
        Ok(())
    }
    fn get_feature(&self, _buf: &mut [u8]) -> perihub_core::Result<usize> {
        Ok(0)
    }
    fn get_input_report(&self, buf: &mut [u8]) -> perihub_core::Result<usize> {
        let Some(answer) = self.input_reports.lock().unwrap().pop() else {
            return Err(Error::Timeout);
        };
        let n = answer.len().min(buf.len());
        buf[..n].copy_from_slice(&answer[..n]);
        Ok(answer.len())
    }
}

#[test]
fn fuzz_recording_and_replaying_input_reports() {
    fuzz("input report recording", 0x5eed_4947, 200, |rng| {
        let id = rng.byte();
        let len = 1 + rng.below(64);
        let mut answer: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        answer[0] = id;
        let hid = ToyHid::default();
        hid.input_reports.lock().unwrap().push(answer.clone());
        let recording = Recording::default();
        let wrapped = recording.wrap(Box::new(hid), replay::MAIN);
        let mut buf = vec![0xa5u8; len + rng.below(4)];
        buf[0] = id;
        let n = wrapped.get_input_report(&mut buf).expect("a recorded input report");
        assert_eq!(n, answer.len());
        assert_eq!(&buf[..answer.len()], &answer[..]);
        let events = recording.take();
        assert_eq!(events.len(), 1, "one recorded call is one event");
        assert_eq!(events[0].op, Op::InputGet);
        assert_eq!(events[0].report_id, Some(id));
        assert_eq!(events[0].bytes().unwrap(), answer);
        let mut transcript = Transcript::new(
            Device { vendor_id: "045e".into(), product_id: "0823".into(), name: "fuzz".into() },
            Family::Peripheral,
            events,
        );
        transcript.access = Access::ReadOnly;
        let json = transcript.to_json();
        let back = Transcript::from_json(&json).expect("the recorded transcript reads back");
        let simulation = replay::Replay::new(&back, Classifier::Commands(Vec::new())).expect("replay");
        assert!(simulation.has_collection(replay::MAIN));
        let mut read = vec![0u8; answer.len()];
        read[0] = id;
        let got = simulation.collection(replay::MAIN).get_input_report(&mut read).expect("a replayed input report");
        assert_eq!(got, answer.len());
        assert_eq!(read, answer);
    });
    // A replay refuses an input report event without its report id.
    let event = Event {
        op: Op::InputGet,
        collection: replay::MAIN.into(),
        report_id: None,
        data: "27".into(),
        len: None,
        text: String::new(),
    };
    let transcript = Transcript::new(
        Device { vendor_id: "045e".into(), product_id: "0823".into(), name: "fuzz".into() },
        Family::Peripheral,
        vec![event],
    );
    assert!(replay::Replay::new(&transcript, Classifier::Commands(Vec::new())).is_err());
}

struct MicrosoftState {
    classic: bool,
    dpi: u16,
    polling: u8,
    lod: u8,
    last_property: u8,
    sent: Vec<Vec<u8>>,
}

#[derive(Clone)]
struct MicrosoftFake(Arc<Mutex<MicrosoftState>>);

impl MicrosoftFake {
    fn new(classic: bool, dpi: u16, polling: u8, lod: u8) -> Self {
        Self(Arc::new(Mutex::new(MicrosoftState { classic, dpi, polling, lod, last_property: 0, sent: Vec::new() })))
    }

    fn sent(&self) -> Vec<Vec<u8>> {
        self.0.lock().unwrap().sent.clone()
    }

    fn state(&self) -> (u16, u8, u8) {
        let state = self.0.lock().unwrap();
        (state.dpi, state.polling, state.lod)
    }
}

impl Hid for MicrosoftFake {
    fn write(&self, _data: &[u8]) -> perihub_core::Result<usize> {
        Err(Error::Invalid("the Microsoft mouse takes feature reports only".into()))
    }
    fn read_timeout(&self, _buf: &mut [u8], _timeout_ms: i32) -> perihub_core::Result<usize> {
        Ok(0)
    }
    fn send_feature(&self, data: &[u8]) -> perihub_core::Result<()> {
        let mut state = self.0.lock().unwrap();
        assert_eq!(data[0], 0x24, "request report id");
        assert_eq!(data.len(), if state.classic { 32 } else { 73 }, "request report length");
        let (property, length) = (data[1], usize::from(data[2]));
        match property {
            0x96 => {
                let (low, high) = if state.classic {
                    assert_eq!(length, 3);
                    assert_eq!(data[3], 0);
                    (data[4], data[5])
                } else {
                    assert_eq!(length, 2);
                    (data[3], data[4])
                };
                state.dpi = u16::from_le_bytes([low, high]);
            }
            0x83 => {
                assert!(!state.classic, "only the Pro changes its polling rate");
                assert_eq!(length, 1);
                state.polling = data[3];
            }
            0xb8 => {
                assert!(!state.classic, "only the Pro changes its lift-off distance");
                assert_eq!(length, 1);
                state.lod = data[3];
            }
            0x97 | 0x84 | 0xb6 => {
                assert_eq!(length, 1);
                assert_eq!(data[3], 0);
                assert!(property == 0x97 || !state.classic, "only the Pro reads property {property:#04x}");
            }
            other => panic!("unexpected property {other:#04x}"),
        }
        state.last_property = property;
        state.sent.push(data.to_vec());
        Ok(())
    }
    fn get_feature(&self, _buf: &mut [u8]) -> perihub_core::Result<usize> {
        Ok(0)
    }
    fn get_input_report(&self, buf: &mut [u8]) -> perihub_core::Result<usize> {
        let state = self.0.lock().unwrap();
        let mut reply = [0u8; 73];
        reply[0] = 0x27;
        reply[1] = state.last_property;
        let offset = if state.classic { 5 } else { 4 };
        match state.last_property {
            0x97 => {
                let [low, high] = state.dpi.to_le_bytes();
                reply[offset] = low;
                reply[offset + 1] = high;
            }
            0x84 => reply[4] = state.polling,
            0xb6 => reply[4] = state.lod,
            other => panic!("read of unexpected property {other:#04x}"),
        }
        let n = reply.len().min(buf.len());
        buf[..n].copy_from_slice(&reply[..n]);
        Ok(reply.len())
    }
}

#[test]
fn fuzz_microsoft_mouse_driver() {
    // Without a reading first, no change is sent.
    let pro = peripheral::find(0x045e, 0x082a).expect("Microsoft Pro mouse");
    let untouched = MicrosoftFake::new(false, 800, 0x01, 0x01);
    let mut fresh: Box<dyn Driver> = peripheral::task::driver(pro);
    let mut fresh_io = Io::new(Box::new(untouched.clone()), fresh.commands(), true);
    assert!(fresh.apply(&mut fresh_io, &Settings::default(), &Settings::default()).is_err());
    assert!(untouched.sent().is_empty(), "nothing is written before a reading");

    for (product_id, classic) in [(0x0823u16, true), (0x082au16, false)] {
        let model = peripheral::find(0x045e, product_id).expect("Microsoft model");
        fuzz("microsoft read", 0x5eed_4d52 ^ u64::from(product_id), 3, |rng| {
            let dpi = rng.next() as u16;
            let polling = rng.byte();
            let lod = rng.byte();
            let fake = MicrosoftFake::new(classic, dpi, polling, lod);
            let mut driver: Box<dyn Driver> = peripheral::task::driver(model);
            let mut io = Io::new(Box::new(fake.clone()), driver.commands(), true);
            let reading = driver.read(&mut io).unwrap_or_else(|e| panic!("read: {e}"));
            assert_eq!(reading.problem, None);
            assert_eq!(reading.active_dpi, Some(1));
            assert_eq!(reading.settings.dpi_levels, vec![dpi]);
            if classic {
                assert_eq!(reading.settings.polling_hz, Some(1000));
                assert!(reading.limits.polling_hz.is_empty());
                assert!(reading.settings.options.is_empty());
                assert!(reading.limits.options.is_empty());
                assert_eq!(reading.limits.dpi.map(|l| (l.min, l.max, l.step)), Some((400, 3200, 200)));
            } else {
                let hz = match polling {
                    0x02 => 125,
                    0x01 => 500,
                    _ => 1000,
                };
                assert_eq!(reading.settings.polling_hz, Some(hz));
                assert_eq!(reading.settings.options.get("lift_off"), Some(&u16::from(lod != 0)));
                assert_eq!(reading.limits.polling_hz, vec![125, 500, 1000]);
                assert_eq!(reading.limits.dpi.map(|l| (l.min, l.max, l.step)), Some((200, 16_000, 50)));
                let choice = reading.limits.options.iter().find(|c| c.id == "lift_off").expect("lift-off choice");
                assert_eq!(choice.values, vec![(0, "Low".to_string()), (1, "High".to_string())]);
            }
            let reports = fake.sent();
            assert_eq!(reports.len(), if classic { 1 } else { 3 }, "one request per property read");
            for report in &reports {
                assert_eq!(report.len(), if classic { 32 } else { 73 });
                assert_eq!(report[0], 0x24);
            }
        });
        fuzz("microsoft apply", 0x5eed_4d41 ^ u64::from(product_id), 2, |rng| {
            let fake = MicrosoftFake::new(classic, 800, 0x01, 0x01);
            let mut driver: Box<dyn Driver> = peripheral::task::driver(model);
            let mut io = Io::new(Box::new(fake.clone()), driver.commands(), true);
            let reading = driver.read(&mut io).unwrap_or_else(|e| panic!("read: {e}"));
            let from = reading.settings.clone();
            let mut to = from.clone();
            match rng.below(4) {
                0 => to.dpi_levels[0] = rng.next() as u16,
                1 => to.polling_hz = if rng.bool() { None } else { Some(rng.next() as u16) },
                2 => {
                    to.options.insert("lift_off".into(), rng.next() as u16);
                }
                _ => to.dpi_levels.push(800),
            }
            let before = fake.state();
            let written = fake.sent().len();
            let result = driver.apply(&mut io, &from, &to);
            let after = fake.state();
            match result {
                Ok(()) => {
                    if to.dpi_levels != from.dpi_levels && to.dpi_levels.len() == 1 {
                        let dpi = to.dpi_levels[0];
                        let (min, max, step) = if classic { (400u16, 3200u16, 200u16) } else { (200, 16_000, 50) };
                        assert!((min..=max).contains(&dpi) && (dpi - min).is_multiple_of(step));
                        assert_eq!(after.0, dpi);
                    }
                    if to.polling_hz != from.polling_hz {
                        assert!(!classic);
                        let hz = to.polling_hz.expect("a polling rate");
                        let code = match hz {
                            125 => 0x02,
                            500 => 0x01,
                            1000 => 0x00,
                            other => panic!("accepted {other} Hz"),
                        };
                        assert_eq!(after.1, code);
                    }
                    if to.options.get("lift_off") != from.options.get("lift_off") {
                        assert!(!classic);
                        let value = to.options["lift_off"];
                        assert!(value <= 1);
                        assert_eq!(after.2, value as u8);
                    }
                    let sent = fake.sent();
                    for report in &sent[written..] {
                        assert_eq!(report.len(), if classic { 32 } else { 73 });
                        assert_eq!(report[0], 0x24);
                        let used = 3 + usize::from(report[2]);
                        assert!(report[used..].iter().all(|b| *b == 0), "trailing bytes must be zero");
                    }
                }
                Err(_) => {
                    // Every change is validated before the first write: a refused setting writes nothing.
                    assert_eq!(after, before, "nothing is written for a refused change");
                    assert_eq!(fake.sent().len(), written);
                }
            }
        });
    }
}

#[test]
fn fuzz_hidpp_parsers() {
    fuzz("hidpp profiles", 0x5eed_4850, 1500, |rng| {
        let sector = rng.bytes(300);
        let buttons = rng.below(20);
        let _ = ProfileSettings::parse(&sector, buttons);
        let _ = ExtendedProfile::parse(&sector, buttons, [6u8, 7, 0, 255][rng.below(4)]);
        let _ = profile::parse_directory(&sector, buttons);
        let _ = profile::parse_factory_directory(&sector, buttons, rng.below(8));
        let _ = profile::directory_sectors(&sector, buttons);
        let _ = profile::is_blank_directory(&sector);
        let _ = profile::crc_is_valid(&sector);
        let mut copy = sector.clone();
        if copy.len() >= 2 {
            profile::write_crc(&mut copy);
            assert!(profile::crc_is_valid(&copy), "a sector's own CRC must be valid");
        }
        if let Ok(parsed) = ProfileSettings::parse(&sector, buttons) {
            let _ = parsed.validate(buttons, 0, u16::MAX, &[0, 1, 2, 4, 8]);
        }
        let raw = [rng.byte(), rng.byte(), rng.byte(), rng.byte()];
        let action = ButtonAction::decode(raw);
        if let Ok(encoded) = action.encode() {
            assert_eq!(ButtonAction::decode(encoded), action, "a decoded button action must encode back to itself");
        }
        let led_bytes: [u8; 11] = std::array::from_fn(|_| rng.byte());
        let led = LedEffect::decode(&led_bytes);
        let _ = serde_json::to_string(&led);
        let _ = led.encode();
    });
    fuzz("hidpp macros", 0x5eed_484d, 800, |rng| {
        let sectors: BTreeMap<u16, Vec<u8>> = (0..3).map(|_| (rng.below(300) as u16, rng.bytes(80))).collect();
        let sector = rng.byte();
        let offset = rng.next() as u16;
        let _ = macros::parse(
            |sector: u16| -> perihub_core::Result<Vec<u8>> {
                Ok(sectors.get(&sector).cloned().unwrap_or_default())
            },
            sector,
            offset,
        );
        let _ = macros::sectors_used(
            |sector: u16| -> perihub_core::Result<Vec<u8>> {
                Ok(sectors.get(&sector).cloned().unwrap_or_default())
            },
            sector,
            offset,
        );
    });
    fuzz("hidpp pairing", 0x5eed_4851, 2000, |rng| {
        let report = rng.bytes(24);
        if let Some((index, sub, payload)) = pairing::decode(&report) {
            assert_eq!((index, sub), (report[1], report[2]));
            let _ = pairing::parse_notification(sub, index, payload);
            let _ = pairing::parse_pairing_info(PairingFamily::Bolt, &payload);
            let _ = pairing::parse_pairing_info(PairingFamily::Unifying, &payload);
            let _ = pairing::parse_name(&payload);
        }
        let _ = pairing::match_reply(rng.byte(), rng.byte(), &report);
        let _ = pairing::parse_pairing_info(PairingFamily::Nano, &report);
        if let Some(pairing_info) = pairing::parse_pairing_info(PairingFamily::Unifying, &report) {
            assert!(pairing_info.0 != 0 && pairing_info.0 != 0xFFFF);
        }
        let name = pairing::parse_name(&report);
        assert!(name.is_none_or(|n| !n.is_empty() && !n.ends_with('\0')));
    });
    fuzz("hidpp pointer", 0x5eed_4852, 1000, |rng| {
        let bytes = rng.bytes(16);
        if bytes.len() >= 3 {
            let pointer = parse_pointer(&bytes);
            assert!(pointer.acceleration <= 3);
        }
    });
}

#[test]
fn fuzz_text_json_and_color_parsers() {
    fuzz("config and lighting json", 0x5eed_4a53, 800, |rng| {
        let text = rng.string(120);
        let _ = serde_json::from_str::<AppConfig>(&text);
        let _ = serde_json::from_str::<KeyboardLighting>(&text);
        let _ = LedMap::parse(&text);
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let _ = state::parse(&value);
        let appid = [730u64, 570, 0][rng.below(3)];
        let (version, hidden, brightness) = (rng.u32(), rng.bool(), rng.byte());
        let (period, reverse) = (rng.u32(), rng.bool());
        let (health, flashed) = (rng.u32(), rng.u32());
        let object = json!({
            "version": version,
            "start_hidden": hidden,
            "keyboard": {
                "lighting": { "type": "wave", "period_ms": period, "reverse": reverse },
                "brightness": brightness,
            },
            "provider": { "appid": appid },
            "player": { "state": { "health": health, "flashed": flashed }, "activity": "playing" },
        });
        let _ = serde_json::from_value::<AppConfig>(object.clone());
        let _ = state::parse(&object);
        let lighting: KeyboardLighting =
            serde_json::from_value(object["keyboard"]["lighting"].clone()).unwrap_or_default();
        let elapsed = Duration::from_millis(u64::from(rng.u32()));
        let _ = lighting.frame(elapsed, &NO_PRESSES);
    });
    fuzz("colors and layouts", 0x5eed_434f, 2000, |rng| {
        let text = rng.string(20);
        if let Some(color) = Rgb::from_hex(&text) {
            assert_eq!(Rgb::from_hex(&color.to_hex()), Some(color), "a colour must survive its hex");
        }
        let _ = Rgb::from_hsv(rng.u32() as f32 / 7.0, rng.u32() as f32 / 11.0, rng.u32() as f32 / 13.0);
        let _ = kblayout::from_gsettings(&text);
        let _ = kblayout::from_kxkbrc(&text);
        let _ = kblayout::from_setxkbmap(&text);
        let _ = kblayout::from_localectl(&text);
        let _ = kblayout::legends_for_xkb(&text, &text);
        let _ = kblayout::legends_for_langid(rng.next() as u16);
        let value = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
        let _ = kblayout::from_hyprland(&value);
        let _ = kblayout::from_sway(&value);
        let args: Vec<String> = (0..rng.below(4)).map(|_| rng.string(8)).collect();
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let _ = QuickAction::from_args(&refs);
    });
}
