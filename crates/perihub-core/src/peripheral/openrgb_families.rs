//! OpenRGB mouse and keyboard protocol families that PeriHub did not drive before.
//!
//! The device ids, names and controller family names come from the clean-room table in
//! `crates/perihub-core/data/openrgb-mice-keyboards.tsv` (facts from OpenRGB's detector list, GPL-2.0-or-later,
//! no code copied). The protocol families are described in `docs/protocols/openrgb-families.md`.
//!
//! A family PeriHub does not change is listed with the reason on its page instead of blind writes: every
//! OpenRGB change PeriHub sends goes through the standard backup, read-back and timed undo, so a controller
//! that cannot read its lighting back is left read-only rather than written without verification. The QMK
//! Keychron keyboards are driven by PeriHub's existing QMK/VIA driver on the QMK keyboards page.

use std::collections::HashSet;
use std::sync::OnceLock;

use super::openrgb_roccat;
use super::task::Driver;
use super::{Command, Effect, Io, Kind, Model, Protocol, Reading};
use crate::error::{Error, Result};

/// Facts table written from OpenRGB's detector list (names, kinds, USB ids, controller family).
const TABLE: &str = include_str!("../../data/openrgb-mice-keyboards.tsv");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// A controller whose protocol sends writes without reading the lighting back (or whose verified driver is
    /// not part of this clean-room set). The page states the reason.
    ReadOnly,
    /// QMK Keychron keyboards: PeriHub's existing QMK/VIA page drives them; the catalogue entry carries the
    /// OpenRGB ids so the model is no longer only "recognized".
    QmkKeychron,
    /// Roccat mice whose lighting can be read back and changed by `peripheral/openrgb_roccat.rs`.
    RoccatKoneXp,
    RoccatBurst {
        leds: u8,
    },
    RoccatKonePro {
        leds: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Params {
    pub family: Family,
    /// The controller family name OpenRGB's detector list gives this device.
    pub controller: &'static str,
    /// Whether the Linux udev rule and the peripheral thread may open this device.
    pub linux: bool,
}

pub struct OpenRgbFamily {
    p: Params,
}

impl OpenRgbFamily {
    pub fn new(p: Params) -> Self {
        Self { p }
    }
}

fn reason(controller: &str) -> &'static str {
    match controller {
        "QMK Keychron" => {
            "OpenRGB drives these keyboards with QMK's VIA protocol. PeriHub's QMK/VIA page already finds, reads and changes them when VIA is enabled; this catalogue entry carries the OpenRGB ids and does not open the keyboard a second time."
        }
        "Corsair Peripheral" => {
            "OpenRGB's older Corsair peripheral controller writes zone colours without reading them back. PeriHub changes the K55 RGB, SCIMITAR RGB and HARPOON RGB through its own verified drivers and leaves the other models of this family read-only until a capture confirms their zone layout."
        }
        "Corsair Peripherals V2 Hardware" => {
            "PeriHub's Corsair Bragi driver does not list this model id yet. OpenRGB's V2 controller reads and writes it, but PeriHub does not send a packet that no capture has verified."
        }
        "Razer" => {
            "PeriHub's OpenRazer keyboard table does not list this model id yet. OpenRGB's Razer controller uses the same class and command protocol; the keyboard is recognised read-only until the model's facts are added."
        }
        "Steel Series APEX" | "Steel Series APEX; Steel Series Apex (Old)" => {
            "OpenRGB's SteelSeries Apex controllers have no read-back of the per-key lighting. PeriHub's Apex driver covers the models it lists, and leaves these additional Apex models read-only."
        }
        "EVGA USB Keyboard" => {
            "OpenRGB's EVGA keyboard controller defines a checksummed mode write and a mode-status read, but its own controller never calls the read, and the direct per-key colour report has no read-back. PeriHub lists the Z15 and Z20 read-only until a capture confirms the mode-status answer."
        }
        "Roccat Kone XP Mouse" => {
            "PeriHub drives this mouse's lighting through its own clean-room Roccat driver, reading and writing the 0xAE-byte mode block."
        }
        "Roccat Burst Mouse" | "Roccat Kone Pro Mouse" => {
            "PeriHub drives this mouse's stored lighting through its own clean-room Roccat driver, reading and writing the checksummed flash block."
        }
        "Roccat Kone Pro Air Mouse" => {
            "OpenRGB reads a 42-byte settings packet from this mouse before writing, but that packet holds other settings: the lighting mode, brightness and colours go out in a separate 16-byte report that OpenRGB never reads back. PeriHub lists it read-only rather than change lighting it cannot verify."
        }
        "Coolermaster Master Mouse" => {
            "PeriHub's Cooler Master driver covers the MM530, MM711, MM720 and MM730. OpenRGB's controller for this model uses another USB interface; it is listed read-only until that family is verified."
        }
        "Alienware" | "Alienware AW410 Keyboard" | "Alienware AW510 Keyboard" => {
            "OpenRGB's Alienware controller reads the platform id and firmware version, but not the current lighting. PeriHub lists the device read-only rather than changing lighting it cannot verify."
        }
        "Coolermaster Masterkeys Keyboards" => {
            "OpenRGB's Cooler Master MasterKeys controllers write effect and colour registers without reading the current lighting back. PeriHub lists the keyboards read-only instead of writing blind."
        }
        "Lenovo 4 Zone USB" | "Lenovo USB" | "Lenovo Legion K510" | "Lenovo Legion M300" => {
            "OpenRGB's Lenovo controllers send a full lighting state packet and do not read the current lighting back. PeriHub lists the device read-only rather than writing blind."
        }
        "Sinowealth Keyboard; Sinowealth Keyboard 16" => {
            "OpenRGB's Sinowealth keyboard controllers are write-only: the 010C controller sends 520-byte direct-colour reports and needs a keepalive stream, and OpenRGB has disabled its 0016 controller because the id is shared with Redragon keyboards. PeriHub lists this 258a:010c keyboard read-only rather than write its lighting blind or risk another model."
        }
        "HyperX Pulsefire Dart" | "HyperX Pulsefire Haste" => {
            "OpenRGB detects this HyperX mouse on more than one interface or firmware variant. PeriHub lists it read-only until the interface is fixed by a test report."
        }
        _ => {
            "OpenRGB's controller for this family sends lighting as write-only reports and has no command that reads the current colours, effects or brightness back. PeriHub therefore leaves the device read-only rather than changing something it cannot verify or undo."
        }
    }
}

/// The driver of a generated OpenRGB model: the Roccat lighting driver for the mice whose lighting can be read
/// back, the QMK placeholder or the read-only page for the rest.
pub fn driver(params: Params) -> Box<dyn Driver> {
    match params.family {
        Family::RoccatKoneXp => Box::new(openrgb_roccat::RoccatLighting::new(openrgb_roccat::Params::KoneXp)),
        Family::RoccatBurst { leds } => {
            Box::new(openrgb_roccat::RoccatLighting::new(openrgb_roccat::Params::Burst { leds }))
        }
        Family::RoccatKonePro { leds } => {
            Box::new(openrgb_roccat::RoccatLighting::new(openrgb_roccat::Params::KonePro { leds }))
        }
        Family::ReadOnly | Family::QmkKeychron => Box::new(OpenRgbFamily::new(params)),
    }
}

impl Driver for OpenRgbFamily {
    fn commands(&self) -> Vec<Command> {
        match self.p.family {
            // The QMK entry is not opened here: the QMK keyboards page uses its own driver. This one keeps the
            // catalogue at experimental instead of read-only for those models.
            Family::QmkKeychron => {
                vec![Command { prefix: &[0x07], at: 0, effect: Effect::Change, name: "QMK VIA lighting" }]
            }
            _ => Vec::new(),
        }
    }

    fn read(&mut self, io: &mut Io) -> Result<Reading> {
        io.forbid_changes();
        let mut reading = Reading::default();
        reading.details.push(("OpenRGB controller family".into(), self.p.controller.into()));
        reading.details.push(("Read-only reason".into(), reason(self.p.controller).into()));
        Ok(reading)
    }

    fn apply(&mut self, _io: &mut Io, _from: &super::Settings, _to: &super::Settings) -> Result<()> {
        Err(Error::Invalid("this device is read-only in PeriHub".into()))
    }

    fn save(&mut self, _io: &mut Io) -> Result<()> {
        Err(Error::Invalid("this device is read-only in PeriHub".into()))
    }

    fn can_save(&self) -> bool {
        false
    }

    fn source(&self) -> &'static str {
        "clean-room OpenRGB protocol facts (docs/protocols/openrgb-families.md; no OpenRGB code copied)"
    }

    fn profiles(&self) -> u8 {
        0
    }
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Whether the controller belongs to a mouse (opened on interface 0, never a keyboard typing interface) or a
/// keyboard (closed on Linux where its configuration node may share an interface with typed keys; on Windows
/// every HID collection has its own path).
fn transport(kind: Kind, controller: &str, vendor_id: u16, product_id: u16) -> (Option<i32>, Option<u16>, bool) {
    if controller == "QMK Keychron" {
        // Never opened by the peripheral thread: the QMK/VIA page owns the raw HID collection.
        return (None, None, false);
    }
    if matches!(controller, "Roccat Burst Mouse" | "Roccat Kone Pro Mouse" | "Roccat Kone XP Mouse") {
        // The vendor collection on interface 3 (usage page FF01, usage 1), not the mouse's interface 0.
        return (Some(3), Some(0xFF01), true);
    }
    if controller == "Roccat Kone Pro Air Mouse" {
        return match product_id {
            0x2C92 => (Some(1), Some(0xFF13), true),
            _ => (Some(2), Some(0xFF00), true),
        };
    }
    if vendor_id == 0x1B1C {
        // Corsair's control collection is interface 1 for both the legacy and the V2 protocol.
        return (Some(1), (controller == "Corsair Peripheral").then_some(0xFFC2), true);
    }
    let keyboard = match controller {
        "AOC Keyboard" => (Some(1), Some(0xFF19), true),
        "Alienware AW410 Keyboard" | "Alienware AW510 Keyboard" => (Some(2), Some(0xFF00), true),
        "Alienware" => (Some(1), None, true),
        "Anne Pro 2" => (Some(1), None, true),
        "Asus AURA Core" => (Some(1), None, true),
        "Asus Aura Keyboard" | "Asus Aura TUF Keyboard" => {
            let interface = if matches!(product_id, 0x1945 | 0x1899) { 2 } else { 1 };
            (Some(interface), Some(0xFF00), true)
        }
        "Asus Cerberus Mech Keyboard" => (Some(1), Some(0xFF01), true),
        "Asus Sagaris Keyboard" => (Some(1), Some(0xFF02), true),
        "CLEVO Keyboard" => (Some(1), None, true),
        "Cherry Keyboard" => (Some(1), Some(0xFF1C), true),
        "Coolermaster Masterkeys Keyboards" => (Some(1), Some(0xFF00), true),
        "Cougar 700K Evo Keyboard" => (Some(3), Some(0xFF00), true),
        "Dark Project Keyboard" => (Some(2), Some(0xFFC2), true),
        "Das Keyboard" => (Some(1), None, true),
        "Ducky Keyboard" => (Some(1), None, true),
        "EVGA USB Keyboard" => (Some(1), Some(0x0008), true),
        "Epomaker TH80 Pro" => (Some(2), None, true),
        "Fnatic Streak" | "Genesis Thor 300" | "SayoDevice E1" => (Some(1), None, true),
        "HyperX Alloy Elite 2; HyperX Alloy Elite"
        | "HyperX Alloy Origins"
        | "HyperX Alloy Origins 60 and 65; HyperX Alloy Origins"
        | "HyperX Origins 2 65" => (Some(3), None, true),
        "HyperX Alloy Elite"
        | "HyperX Alloy FPS"
        | "HyperX Alloy Origins; HyperX Alloy Origins Core"
        | "HyperX Eve 1800" => (Some(2), None, true),
        "Ionico-II 17" => (Some(1), Some(0xFF12), true),
        "Keychron Keyboard" => (Some(0), Some(0x0001), false),
        "Logitech G815" | "Logitech HID++ 2.0" => (Some(1), None, false),
        "Keyrox" => (Some(3), Some(0xFF00), true),
        "Lenovo 4 Zone USB" | "Lenovo USB" | "Lenovo Legion K510" => (Some(1), None, true),
        "MNT Pocket Reform Keyboard; MNT Reform Keyboard" => (Some(0), Some(0x0001), false),
        "MSI 3 Zone Keyboard" => (Some(1), None, true),
        "MSI GL66 Mystic Light Keyboard (64 Byte)" | "MSI MS-1565 Mystic Light Keyboard (64 Byte)" => {
            (Some(1), Some(0x00FF), true)
        }
        "MSI Laptop SteelSeries RGB" => (Some(0), None, false),
        "MSI Vigor GK30" => (Some(1), Some(0xFF01), true),
        "Mintaka Keyboard" => (Some(0), Some(0x0001), false),
        "Mountain Keyboard" => (Some(3), Some(0xFF00), true),
        "Razer" => (Some(0), None, false),
        "Roccat Horde Aimo" => (Some(1), Some(0x0B), true),
        "Roccat Vulcan Keyboard" => (Some(1), None, true),
        "Sinowealth Keyboard; Sinowealth Keyboard 16" => (Some(1), Some(0xFF00), true),
        "Steel Series APEX" | "Steel Series APEX; Steel Series Apex (Old)" => match product_id {
            0x1202 | 0x1206 => (Some(0), None, false),
            0x0616 => (Some(2), None, true),
            0x1630 | 0x1632 | 0x1644 | 0x1646 => (Some(3), Some(0xFFC0), true),
            _ => (Some(1), None, true),
        },
        "Thermaltake PoseidonZ" => (Some(1), None, true),
        "Valkyrie" => (Some(2), None, true),
        "Winbond Gaming Keyboard" => (Some(1), Some(0xFF1B), true),
        "XPG Summoner Keyboard" => (Some(2), Some(0xFF01), true),
        _ => (Some(1), None, true),
    };
    match kind {
        Kind::Mouse => (Some(0), None, true),
        Kind::Keyboard => keyboard,
    }
}

type UsbIds = HashSet<(u16, u16)>;
type ModelNames = HashSet<(String, String)>;

/// The ids and names already listed by the driver tables outside `peripheral::models()`: Corsair,
/// Logitech HID++, the receivers, the G300 and the Apex keyboards.
fn known_elsewhere() -> (UsbIds, ModelNames) {
    let mut ids: UsbIds = HashSet::new();
    let mut names: ModelNames = HashSet::new();
    for m in crate::corsair::models::MODELS {
        ids.insert((0x1B1C, m.product_id));
        names.insert(("corsair".into(), m.name.to_lowercase()));
    }
    for &(id, name) in crate::corsair::models::RECEIVERS {
        ids.insert((0x1B1C, id));
        names.insert(("corsair".into(), name.to_lowercase()));
    }
    for m in crate::hidpp::models::MODELS {
        ids.insert((0x046D, m.product_id));
        if let Some(id) = m.wireless_id {
            ids.insert((0x046D, id));
        }
        if let Some(id) = m.bluetooth_id {
            ids.insert((0x046D, id));
        }
        names.insert(("logitech".into(), m.name.to_lowercase()));
    }
    for m in crate::hidpp::direct::DIRECT {
        ids.insert((0x046D, m.product_id));
        names.insert(("logitech".into(), m.name.to_lowercase()));
    }
    for &id in crate::hidpp::receiver::RECEIVERS {
        ids.insert((0x046D, id));
    }
    ids.insert((0x046D, crate::g300::PRODUCT_ID));
    for (id, name) in [(crate::manager::APEX_3_TKL, "Apex 3 TKL"), (crate::manager::APEX_3, "Apex 3")] {
        ids.insert((0x1038, id));
        names.insert(("steelseries".into(), name.to_lowercase()));
    }
    (ids, names)
}

fn build(base: &[&'static Model]) -> Vec<&'static Model> {
    let (mut known_ids, mut known_names) = known_elsewhere();
    for m in base {
        for &id in m.product_ids {
            known_ids.insert((m.vendor_id, id));
        }
        known_names.insert((m.brand.to_lowercase(), m.name.to_lowercase()));
    }
    // The other tables of the catalogue that are not in `peripheral::models()` already list these models: skip
    // them too so a page is never shared by two entries.
    let mut generated_ids: HashSet<(u16, u16)> = HashSet::new();
    let mut out: Vec<&'static Model> = Vec::new();
    for line in TABLE.lines() {
        if line.is_empty() || line.starts_with("kind\t") {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 7 {
            continue;
        }
        let (kind_text, brand, name, usb, controller) = (fields[0], fields[1], fields[2], fields[3], fields[5]);
        let kind = match kind_text {
            "mouse" => Kind::Mouse,
            "keyboard" => Kind::Keyboard,
            _ => continue,
        };
        if brand.is_empty() || name.is_empty() || controller.is_empty() {
            continue;
        }
        let key = (brand.to_lowercase(), name.to_lowercase());
        if known_names.contains(&key) {
            continue;
        }
        // A row can list one model under more than one USB vendor id (e.g. Anne Pro 2 and HyperX Pulsefire
        // Dart): keep each complete vendor/product pair in its own model so a lookup never invents a VID.
        let mut pairs: Vec<(u16, u16)> = Vec::new();
        for token in usb.split(',') {
            let token = token.trim().to_ascii_lowercase();
            let Some((v, p)) = token.split_once(':') else { continue };
            let (Ok(v), Ok(p)) = (u16::from_str_radix(v, 16), u16::from_str_radix(p, 16)) else { continue };
            if v == 0 || pairs.contains(&(v, p)) {
                continue;
            }
            pairs.push((v, p));
        }
        let mut vendors: Vec<u16> = pairs.iter().map(|(v, _)| *v).collect();
        vendors.sort_unstable();
        vendors.dedup();
        for vendor_id in vendors {
            let mut ids: Vec<u16> = pairs
                .iter()
                .filter(|(v, p)| {
                    *v == vendor_id && !known_ids.contains(&(*v, *p)) && !generated_ids.contains(&(*v, *p))
                })
                .map(|(_, p)| *p)
                .collect();
            ids.sort_unstable();
            ids.dedup();
            if ids.is_empty() {
                continue;
            }
            let controller_static = leak(controller.to_string());
            let family = match (controller, kind) {
                ("QMK Keychron", _) => Family::QmkKeychron,
                ("Roccat Kone XP Mouse", _) => Family::RoccatKoneXp,
                ("Roccat Burst Mouse", _) => Family::RoccatBurst { leds: if ids.contains(&0x2DE1) { 2 } else { 1 } },
                ("Roccat Kone Pro Mouse", _) => Family::RoccatKonePro { leds: 2 },
                _ => Family::ReadOnly,
            };
            let (interface, usage_page, linux) = transport(kind, controller_static, vendor_id, ids[0]);
            let product_ids: &'static [u16] = Box::leak(ids.into_boxed_slice());
            let model = Model {
                vendor_id,
                product_ids,
                brand: leak(brand.to_string()),
                name: leak(name.to_string()),
                kind,
                interface,
                usage_page,
                protocol: Protocol::OpenRgbFamily(Params { family, controller: controller_static, linux }),
            };
            for &id in product_ids {
                generated_ids.insert((vendor_id, id));
            }
            out.push(Box::leak(Box::new(model)));
        }
    }
    out
}

/// The OpenRGB models not already in `base`, created once from the clean-room facts table.
pub fn models(base: &[&'static Model]) -> Vec<&'static Model> {
    static CACHE: OnceLock<Vec<&'static Model>> = OnceLock::new();
    CACHE.get_or_init(|| build(base)).clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peripheral::models;

    #[test]
    fn every_family_in_the_facts_table_has_a_reason_and_a_model() {
        let all: Vec<&'static Model> = models().collect();
        // Tables outside `peripheral::models()` (Corsair, Logitech HID++, receivers, G300, Apex) already cover
        // their own ids, as build() knows.
        let (known, _) = known_elsewhere();
        let mut families = HashSet::new();
        for line in TABLE.lines().skip(1) {
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.len() != 7 {
                continue;
            }
            let controller = fields[5];
            families.insert(controller);
            let usb = fields[3].trim().to_ascii_lowercase();
            for token in usb.split(',') {
                let Some((v, p)) = token.trim().split_once(':') else { continue };
                let (Ok(v), Ok(p)) = (u16::from_str_radix(v, 16), u16::from_str_radix(p, 16)) else { continue };
                if v == 0 || p == 0 {
                    continue;
                }
                let covered =
                    all.iter().any(|m| m.vendor_id == v && m.product_ids.contains(&p)) || known.contains(&(v, p));
                assert!(covered, "no model for {v:04x}:{p:04x} ({controller})");
            }
        }
        for controller in families {
            assert!(!reason(controller).is_empty(), "{controller}");
        }
    }

    #[test]
    fn generated_models_are_unique_and_never_open_a_keyboard_on_linux() {
        let all: Vec<&'static Model> = models().collect();
        let mut seen = HashSet::new();
        for m in &all {
            for &id in m.product_ids {
                assert!(seen.insert((m.vendor_id, id)), "{} has a duplicate id {id:04x}", m.name);
            }
        }
        for m in all.iter().filter(|m| matches!(m.protocol, Protocol::OpenRgbFamily(_))) {
            if m.kind == Kind::Keyboard && m.interface == Some(0) {
                assert!(!super::super::opened_on_linux(m), "{}", m.name);
            }
        }
    }

    #[test]
    fn qmk_keychron_is_not_claimed_as_a_peripheral_and_others_are_read_only() {
        let kh = crate::peripheral::find(0x3434, 0x0521).expect("a QMK Keychron model");
        let Protocol::OpenRgbFamily(p) = kh.protocol else { panic!("not an OpenRGB family") };
        assert_eq!(p.family, Family::QmkKeychron);
        let other = super::super::openrgb::find(0x09DA, 0xFA60).expect("a Bloody model");
        assert!(matches!(other.protocol, Protocol::OpenRgb(_)));
    }

    #[test]
    fn roccat_mice_are_driven_on_their_vendor_collection_and_the_rest_stay_on_their_interfaces() {
        for (id, leds) in [(0x2C8Bu16, None), (0x2DE6, Some(1u8)), (0x2DE1, Some(2u8))] {
            let model = crate::peripheral::find(0x1E7D, id).expect("a Roccat model");
            assert_eq!((model.interface, model.usage_page), (Some(3), Some(0xFF01)), "{id:04x}");
            let Protocol::OpenRgbFamily(p) = model.protocol else { panic!("not an OpenRGB family") };
            match (p.family, leds) {
                (Family::RoccatKoneXp, None) => {}
                (Family::RoccatBurst { leds: got }, Some(want)) => assert_eq!(got, want),
                (family, _) => panic!("{id:04x}: {family:?}"),
            }
        }
        let kone_pro = crate::peripheral::find(0x1E7D, 0x2C88).unwrap();
        let Protocol::OpenRgbFamily(p) = kone_pro.protocol else { panic!("not an OpenRGB family") };
        assert_eq!(p.family, Family::RoccatKonePro { leds: 2 });
        assert_eq!((kone_pro.interface, kone_pro.usage_page), (Some(3), Some(0xFF01)));
        let air = crate::peripheral::find(0x1E7D, 0x2C8E).unwrap();
        assert_eq!((air.interface, air.usage_page), (Some(2), Some(0xFF00)));
        let wired = crate::peripheral::find(0x1E7D, 0x2C92).unwrap();
        assert_eq!((wired.interface, wired.usage_page), (Some(1), Some(0xFF13)));
    }
}
