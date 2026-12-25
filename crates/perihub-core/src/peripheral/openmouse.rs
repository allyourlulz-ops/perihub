//! Clean-room drivers for the brands OpenMouse Bridge covers, from published protocol facts
//! (`docs/protocols/openmouse-drivers.md`, credits in `THIRD-PARTY-NOTICES.md`). None has been
//! tried with PeriHub: every device is read first and changed only as an experimental feature,
//! through the same backup, read-back and undo as every other driver here.

use std::time::Duration;

use super::task::Driver;
use super::{Choice, Command, DpiLimits, Effect, Io, Kind, Model, Protocol, Reading, Settings};
use crate::error::{Error, Result};

mod keychron;
mod microsoft;
mod ninjutso;
mod orbital;

const TIMEOUT: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Zaunkoenig(ZaunParams),
    Finalmouse(FinalParams),
    Endgame,
    Compx(CompxParams),
    Moddo,
    Fantech,
    WallhackMouse,
    X11,
    Wooting,
    Keychron8K,
    Keychron1K,
    Keychron4K,
    Keychron8KNordic,
    KeychronNape,
    NinjutsoLegacy,
    NinjutsoCurrent,
    OrbitalDmsV1,
    OrbitalDmsV2,
    MicrosoftClassic,
    MicrosoftPro,
    Placeholder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Params {
    family: Family,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZaunParams {
    dpi_step: u16,
    dpi_max: u16,
    /// M2K stores the lift-off code as is; M3K stores it one lower.
    lod_offset: u8,
    name: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FinalParams {
    out_id: u8,
    in_id: u8,
    slx: bool,
    dpi_max: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompxParams {
    dpi_max: u16,
}

const fn params(family: Family) -> Params {
    Params { family }
}

#[allow(clippy::too_many_arguments)]
const fn openmouse(
    vendor_id: u16,
    product_ids: &'static [u16],
    brand: &'static str,
    name: &'static str,
    kind: Kind,
    interface: Option<i32>,
    usage_page: Option<u16>,
    family: Family,
) -> Model {
    Model {
        vendor_id,
        product_ids,
        brand,
        name,
        kind,
        interface,
        usage_page,
        protocol: Protocol::OpenMouse(params(family)),
    }
}

const ZAUN_M3K: ZaunParams = ZaunParams { dpi_step: 50, dpi_max: 20_000, lod_offset: 1, name: "M3K" };
const ZAUN_M2K: ZaunParams = ZaunParams { dpi_step: 100, dpi_max: 12_000, lod_offset: 0, name: "M2K" };

const fn zaunkoenig(pid: &'static [u16], name: &'static str, p: ZaunParams) -> Model {
    openmouse(0x0483, pid, "Zaunkoenig", name, Kind::Mouse, None, Some(0xff00), Family::Zaunkoenig(p))
}

const FIN_ULX_DONGLE: FinalParams = FinalParams { out_id: 0x02, in_id: 0x03, slx: false, dpi_max: 32_000 };
const FIN_ULX_MOUSE: FinalParams = FinalParams { out_id: 0x04, in_id: 0x05, slx: false, dpi_max: 32_000 };
const FIN_SLX: FinalParams = FinalParams { out_id: 0x01, in_id: 0x02, slx: true, dpi_max: 32_000 };

const fn finalmouse(pid: &'static [u16], name: &'static str, p: FinalParams) -> Model {
    openmouse(0x361d, pid, "Finalmouse", name, Kind::Mouse, None, Some(0xff00), Family::Finalmouse(p))
}

const fn endgame(pid: &'static [u16], name: &'static str) -> Model {
    openmouse(0x3367, pid, "Endgame Gear", name, Kind::Mouse, None, Some(0xff02), Family::Endgame)
}

const COMPX_DPI_MAX: u16 = 42_000;

const fn compx(vendor_id: u16, pid: &'static [u16], brand: &'static str, name: &'static str) -> Model {
    openmouse(
        vendor_id,
        pid,
        brand,
        name,
        Kind::Mouse,
        None,
        Some(0xff02),
        Family::Compx(CompxParams { dpi_max: COMPX_DPI_MAX }),
    )
}

const fn placeholder(
    vendor_id: u16,
    pid: &'static [u16],
    brand: &'static str,
    name: &'static str,
    kind: Kind,
    usage_page: Option<u16>,
    interface: Option<i32>,
) -> Model {
    openmouse(vendor_id, pid, brand, name, kind, interface, usage_page, Family::Placeholder)
}

/// Every model the clean-room OpenMouse drivers know.
pub const MODELS: &[Model] = &[
    zaunkoenig(&[0xa462], "M3K", ZAUN_M3K),
    zaunkoenig(&[0xa3cf], "M2K", ZAUN_M2K),
    finalmouse(&[0x0100], "Ultralight X (wireless)", FIN_ULX_MOUSE),
    finalmouse(&[0x0102], "Ultralight X (wired)", FIN_ULX_DONGLE),
    finalmouse(&[0x0300, 0x0301], "Starlight X (wireless)", FIN_SLX),
    finalmouse(&[0x0310, 0x0311], "Starlight X (wired)", FIN_SLX),
    endgame(&[0x1962, 0x1972], "OP1we"),
    endgame(&[0x1961, 0x1970], "OP1we receiver"),
    endgame(&[0x1960, 0x1968, 0x1982], "XM2we receiver"),
    endgame(&[0x1964, 0x1966, 0x1976, 0x1978, 0x1980], "OP1 8K"),
    // Teevolution on CompX's shared vendor id.
    compx(0x3554, &[0xf520, 0xf522], "Teevolution", "Terra Pro"),
    compx(0x3554, &[0xf523], "Teevolution", "Terra Pro receiver"),
    compx(0x3554, &[0xf5bb], "Teevolution", "Terra Pro 8K"),
    // VGN.
    compx(0x3554, &[0xfb56], "VGN", "Dragonfly F2 Master+ receiver"),
    compx(0x3554, &[0xfb57], "VGN", "Dragonfly F2 Master+"),
    // Scyrox.
    compx(0x3554, &[0xf515], "Scyrox", "V8S"),
    compx(0x3554, &[0xf517], "Scyrox", "V8S (Turbo 8K receiver)"),
    compx(0x3554, &[0xf5f6], "Scyrox", "V8"),
    compx(0x3554, &[0xf5f7], "Scyrox", "V8 (8K receiver)"),
    // Pulsar 4K receiver on CompX's vendor id.
    compx(0x3554, &[0xf509], "Pulsar", "4K Wireless Receiver"),
    // WLMouse.
    compx(0x36a7, &[0xa856, 0xa857], "WLMouse", "Beast X V2"),
    compx(0x36a7, &[0xa860, 0xa861], "WLMouse", "Beast G"),
    compx(0x36a7, &[0xa863, 0xa864], "WLMouse", "Huan"),
    compx(0x36a7, &[0xa866, 0xa867], "WLMouse", "Beast Miao"),
    compx(0x36a7, &[0xa868, 0xa869], "WLMouse", "Beast Mini Pro"),
    compx(0x36a7, &[0xa870, 0xa871], "WLMouse", "Beast X Pro"),
    compx(0x36a7, &[0xa872, 0xa873], "WLMouse", "Strider"),
    compx(0x36a7, &[0xa874, 0xa875], "WLMouse", "Ying"),
    compx(0x36a7, &[0xa878, 0xa879], "WLMouse", "Sword X"),
    compx(0x36a7, &[0xa880, 0xa881], "WLMouse", "Beast Max"),
    compx(0x36a7, &[0xa882], "WLMouse", "1K receiver"),
    compx(0x36a7, &[0xa883, 0xa884], "WLMouse", "Beast X"),
    compx(0x36a7, &[0xa885, 0xa886], "WLMouse", "Beast Mini"),
    // Lamzu and the brands on its CompX family.
    compx(0x373e, &[0x0016], "Lamzu", "Maya X V2"),
    compx(0x373e, &[0x001c, 0x001d, 0x001e], "Lamzu", "Maya X"),
    compx(0x373e, &[0x006a, 0x006b], "CRDRAKO", "KO-ONE"),
    compx(0x373e, &[0x0032, 0x0033], "LunaFury", "LUNA33"),
    compx(0x373e, &[0x0054, 0x0084], "LunaFury", "TYPE33"),
    compx(0x373e, &[0x0046, 0x0047], "Attack Shark", "R5 Ultra"),
    compx(0x373e, &[0x0021, 0x0022], "Attack Shark", "R6"),
    compx(0x373e, &[0x003a, 0x003b], "Attack Shark", "R8"),
    compx(0x373e, &[0x0066, 0x0067], "Vancer", "Akitsu Medium 3950"),
    compx(0x373e, &[0x0009, 0x000a], "Vancer", "Akitsu 3395"),
    compx(0x373e, &[0x0098, 0x0099], "RAWM", "Leviathan V4 GT"),
    compx(0x37b0, &[0x0009, 0x000f, 0x0010], "Lamzu", "Inca 8K"),
    compx(0x37b0, &[0x0007, 0x000d, 0x000e], "Lamzu", "Paro Aurora"),
    compx(0x37b0, &[0x0005, 0x000b, 0x000c], "Lamzu", "Tachi"),
    compx(0x37b0, &[0x0011, 0x0013, 0x0015], "Lamzu", "Maya"),
    compx(0x37b0, &[0x0017, 0x0019, 0x001b], "Lamzu", "Thorn"),
    compx(0x37b0, &[0x0025, 0x0027], "Lamzu", "Atlantis OG Champion"),
    compx(0x37b0, &[0x0028, 0x002a, 0x002b], "Lamzu", "Atlantis Mini"),
    // moddoMOUSE (no documented product id: any product on its vendor id).
    openmouse(0x2fe3, &[], "moddoMOUSE", "moddoMOUSE", Kind::Mouse, None, Some(0xff), Family::Moddo),
    // Delux / Attack Shark on the 0x1d57 family, and Delux's 0x248a M800 Pro.
    openmouse(0x1d57, &[0xfa55, 0xfa60, 0xfa61], "Attack Shark", "X11", Kind::Mouse, Some(2), None, Family::X11),
    openmouse(0x1d57, &[0xfa71], "Delux", "M600 Pro", Kind::Mouse, Some(2), None, Family::X11),
    placeholder(0x248a, &[0x5b2e, 0x5b2f], "Delux", "M800 Pro", Kind::Mouse, Some(0xff00), None),
    // Ninjutso.
    openmouse(
        0x1915,
        &[0xae11, 0xae12, 0xae13, 0xae14, 0xae15, 0xae16],
        "Ninjutso",
        "Sora V2",
        Kind::Mouse,
        None,
        Some(0xff00),
        Family::NinjutsoLegacy,
    ),
    openmouse(
        0x1915,
        &[0xae1c, 0xae8c, 0xae8a],
        "Ninjutso",
        "Sora V2 receiver",
        Kind::Mouse,
        None,
        Some(0xff00),
        Family::NinjutsoLegacy,
    ),
    openmouse(0x093a, &[0xe010], "Ninjutso", "Sora V3", Kind::Mouse, None, Some(0xff00), Family::NinjutsoCurrent),
    openmouse(
        0x093a,
        &[0xeb02],
        "Ninjutso",
        "Sora V3 receiver",
        Kind::Mouse,
        None,
        Some(0xff00),
        Family::NinjutsoCurrent,
    ),
    openmouse(
        0x093a,
        &[0xe020, 0xea01],
        "Ninjutso",
        "TEN / TEN AIR",
        Kind::Mouse,
        None,
        Some(0xff00),
        Family::NinjutsoCurrent,
    ),
    openmouse(
        0x093a,
        &[0xeb01],
        "Ninjutso",
        "TEN / TEN AIR receiver",
        Kind::Mouse,
        None,
        Some(0xff00),
        Family::NinjutsoCurrent,
    ),
    // Orbital.
    openmouse(
        0x1915,
        &[0x080c],
        "Orbital",
        "Ghost / Pathfinder V2",
        Kind::Mouse,
        None,
        Some(0xff0a),
        Family::OrbitalDmsV2,
    ),
    openmouse(
        0x1915,
        &[0x080b],
        "Orbital",
        "Ghost / Pathfinder V2 receiver",
        Kind::Mouse,
        None,
        Some(0xff0a),
        Family::OrbitalDmsV2,
    ),
    openmouse(0x1915, &[0x0747], "Orbital", "Pathfinder V1", Kind::Mouse, None, Some(0xff0a), Family::OrbitalDmsV1),
    openmouse(
        0x1915,
        &[0x0746],
        "Orbital",
        "Pathfinder V1 receiver",
        Kind::Mouse,
        None,
        Some(0xff0a),
        Family::OrbitalDmsV1,
    ),
    // ATK / VXE.
    compx(0x373b, &[0x1014], "ATK", "F1 PRO"),
    compx(0x373b, &[0x1015], "ATK", "F1 PRO MAX"),
    compx(0x373b, &[0x1016], "ATK", "X1 PRO"),
    compx(0x373b, &[0x1017], "ATK", "X1 PRO MAX"),
    compx(0x373b, &[0x102e, 0x103c], "ATK", "F1 Ultra"),
    compx(0x373b, &[0x11e4, 0x129c], "ATK", "F1 Ultimate 2.0"),
    compx(0x373b, &[0x1154, 0x124e], "ATK", "ZERO"),
    compx(0x373b, &[0x1296, 0x12ce, 0x12f5], "ATK", "PHANTOM ULTIMATE"),
    compx(0x373b, &[0x1117], "ATK", "A9 Pro Max"),
    compx(0x373b, &[0x1119], "ATK", "A9 Ultra"),
    compx(0x373b, &[0x1271], "VXE", "R1"),
    compx(0x373b, &[0x1272], "VXE", "R1 PRO"),
    compx(0x373b, &[0x1273], "VXE", "R1 PRO MAX"),
    compx(0x373b, &[0x11a6], "ATK", "Duckbill Ultra"),
    // Attack Shark's GearHub family (product ids change between firmware revisions).
    placeholder(0x25a7, &[], "Attack Shark", "GearHub mouse", Kind::Mouse, Some(0xffff), None),
    // Keychron Launcher mice.
    openmouse(0x3434, &[0xd033], "Keychron", "M3", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd035, 0xd059], "Keychron", "M1", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd036, 0xd04f], "Keychron", "M3 Mini", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd03b], "Keychron", "M2", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd03d, 0xd04d], "Keychron", "M2 Mini", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(
        0x3434,
        &[0xd03f, 0xd060, 0xd064, 0xd067],
        "Keychron",
        "M6",
        Kind::Mouse,
        None,
        Some(0xffc1),
        Family::Keychron8K,
    ),
    openmouse(0x3434, &[0xd043], "Keychron", "M4", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd044, 0xd056], "Keychron", "M7", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd048], "Keychron", "M5 8K", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd049], "Keychron", "M6 8K", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd050, 0xd076], "Keychron", "M3 8K", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd051], "Keychron", "M3 Mini 8K", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd052], "Keychron", "M2 8K", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd053], "Keychron", "M4 8K", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd054], "Keychron", "M1 8K", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(0x3434, &[0xd055], "Keychron", "M2 Mini 8K", Kind::Mouse, None, Some(0xffc1), Family::Keychron8K),
    openmouse(
        0x3434,
        &[0xd040, 0xd046, 0xd03c, 0xd037, 0xd041, 0xd045],
        "Keychron",
        "4K mouse",
        Kind::Mouse,
        None,
        Some(0xff0a),
        Family::Keychron4K,
    ),
    openmouse(
        0x3434,
        &[0xd077, 0x2801, 0xd05b, 0xd078],
        "Keychron",
        "8K Nordic mouse",
        Kind::Mouse,
        None,
        Some(0xff0a),
        Family::Keychron8KNordic,
    ),
    openmouse(
        0x3434,
        &[0x0440, 0xd026, 0xd029],
        "Keychron",
        "Nape Pro",
        Kind::Mouse,
        None,
        Some(0xff60),
        Family::KeychronNape,
    ),
    openmouse(0x3434, &[0xd030], "Keychron", "Link 1K receiver", Kind::Mouse, None, Some(0x8c), Family::Keychron1K),
    openmouse(0x3434, &[0xd038], "Keychron", "4K Link receiver", Kind::Mouse, None, Some(0xff0a), Family::Keychron4K),
    // Fantech.
    openmouse(
        0x3151,
        &[0x503d],
        "Fantech",
        "WG14P Yari Pro Wireless 8K",
        Kind::Mouse,
        None,
        Some(0xffff),
        Family::Fantech,
    ),
    // Wooting keyboards.
    openmouse(
        0x31e3,
        &[
            0x1100, 0x1200, 0x1210, 0x1220, 0x1230, 0x1300, 0x1310, 0x1320, 0x1322, 0x1340, 0x1400, 0x1410, 0x1500,
            0x1510,
        ],
        "Wooting",
        "Analog keyboard",
        Kind::Keyboard,
        None,
        Some(0xff55),
        Family::Wooting,
    ),
    // Microsoft.
    openmouse(
        0x045e,
        &[0x0823],
        "Microsoft",
        "Classic mouse",
        Kind::Mouse,
        None,
        Some(0x000c),
        Family::MicrosoftClassic,
    ),
    openmouse(0x045e, &[0x082a], "Microsoft", "Pro mouse", Kind::Mouse, None, Some(0xff07), Family::MicrosoftPro),
    // WALLHACK.
    openmouse(0x3879, &[0x1110], "WALLHACK", "M-001", Kind::Mouse, None, Some(0xff1c), Family::WallhackMouse),
    placeholder(0x3879, &[0x0806], "WALLHACK", "K-001", Kind::Keyboard, Some(0xffa0), None),
    placeholder(0x1caa, &[0x0806], "WALLHACK", "K-001 (1caa)", Kind::Keyboard, Some(0xffa0), None),
];

fn finish(family: &Family) -> &'static str {
    match family {
        Family::Zaunkoenig(_) => "OpenMouse protocol facts (AGPL-3.0, clean-room)",
        Family::Finalmouse(_) => "OpenMouse protocol facts (AGPL-3.0, clean-room)",
        Family::Endgame => "OpenMouse protocol facts (AGPL-3.0, clean-room)",
        Family::Compx(_) => "OpenMouse protocol facts (AGPL-3.0, clean-room)",
        Family::Moddo => "OpenMouse protocol facts (AGPL-3.0, clean-room)",
        Family::Fantech => "OpenMouse protocol facts (AGPL-3.0, clean-room)",
        Family::WallhackMouse => "OpenMouse protocol facts (AGPL-3.0, clean-room)",
        Family::X11 => "OpenMouse Bridge / mouse-protocol facts (clean-room)",
        Family::Wooting => "OpenMouse keyboard-protocol facts (AGPL-3.0, clean-room)",
        Family::Keychron8K
        | Family::Keychron1K
        | Family::Keychron4K
        | Family::Keychron8KNordic
        | Family::KeychronNape => "OpenMouse / Keychron Launcher protocol facts (AGPL-3.0, clean-room)",
        Family::NinjutsoLegacy | Family::NinjutsoCurrent => {
            "OpenMouse / Ninjutso protocol facts (AGPL-3.0, clean-room)"
        }
        Family::OrbitalDmsV1 | Family::OrbitalDmsV2 => "OpenMouse / Orbital protocol facts (AGPL-3.0, clean-room)",
        Family::MicrosoftClassic | Family::MicrosoftPro => {
            "OpenMouse / Microsoft protocol facts (AGPL-3.0, clean-room)"
        }
        Family::Placeholder => "OpenMouse protocol catalogue (clean-room)",
    }
}

const fn command_at(prefix: &'static [u8], at: usize, effect: Effect, name: &'static str) -> Command {
    Command { prefix, at, effect, name }
}

pub struct OpenMouse {
    params: Params,
    zaun: Option<ZaunConfig>,
    finalmouse: Option<FinalmouseState>,
    compx_profile: Vec<u8>,
    wallhack_stage: Option<u8>,
    fantech_slot: Option<u8>,
    keychron: Option<keychron::Driver>,
    ninjutso: Option<ninjutso::Driver>,
    orbital: Option<orbital::Driver>,
    microsoft: Option<microsoft::Driver>,
    source: &'static str,
}

impl OpenMouse {
    pub fn new(params: Params) -> Self {
        let keychron = match params.family {
            Family::Keychron8K => Some(keychron::Driver::new(keychron::Kind::EightK)),
            Family::Keychron1K => Some(keychron::Driver::new(keychron::Kind::OneK)),
            Family::Keychron4K => Some(keychron::Driver::new(keychron::Kind::FourK)),
            Family::Keychron8KNordic => Some(keychron::Driver::new(keychron::Kind::EightKNordic)),
            Family::KeychronNape => Some(keychron::Driver::new(keychron::Kind::Nape)),
            _ => None,
        };
        let ninjutso = match params.family {
            Family::NinjutsoLegacy => Some(ninjutso::Driver::new(ninjutso::Kind::Legacy)),
            Family::NinjutsoCurrent => Some(ninjutso::Driver::new(ninjutso::Kind::Current)),
            _ => None,
        };
        let orbital = match params.family {
            Family::OrbitalDmsV1 => Some(orbital::Driver::new(orbital::Kind::DmsV1)),
            Family::OrbitalDmsV2 => Some(orbital::Driver::new(orbital::Kind::DmsV2)),
            _ => None,
        };
        let microsoft = match params.family {
            Family::MicrosoftClassic => Some(microsoft::Driver::new(microsoft::Kind::Classic)),
            Family::MicrosoftPro => Some(microsoft::Driver::new(microsoft::Kind::Pro)),
            _ => None,
        };
        Self {
            params,
            zaun: None,
            finalmouse: None,
            compx_profile: Vec::new(),
            wallhack_stage: None,
            fantech_slot: None,
            keychron,
            ninjutso,
            orbital,
            microsoft,
            source: finish(&params.family),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ZaunConfig {
    usb_high: bool,
    polling_code: u8,
    lift_off_mm: u8,
    angle_snapping: bool,
    primary_right: bool,
    dpi: u16,
}

const ZAUN_POLLING: [u16; 4] = [8000, 4000, 2000, 1000];

fn zaun_decode(word: u16, p: ZaunParams) -> Result<ZaunConfig> {
    let polling_code = ((word >> 11) & 0b11) as u8;
    let raw_lod = ((word >> 9) & 0b11) as u8;
    let lift_off_mm = raw_lod + p.lod_offset;
    if !(1..=3).contains(&lift_off_mm) || (p.name == "M2K" && lift_off_mm == 1) {
        return Err(Error::Protocol(format!("Zaunkoenig lift-off code {raw_lod}")));
    }
    let usb_high = word & 0x2000 != 0;
    let dpi = (word & 0x01ff)
        .checked_add(1)
        .and_then(|n| n.checked_mul(p.dpi_step))
        .ok_or_else(|| Error::Protocol("Zaunkoenig DPI".into()))?;
    if dpi > p.dpi_max || dpi < p.dpi_step {
        return Err(Error::Protocol(format!("Zaunkoenig DPI {dpi}")));
    }
    Ok(ZaunConfig {
        usb_high,
        polling_code,
        lift_off_mm,
        angle_snapping: word & 0x4000 != 0,
        primary_right: word & 0x8000 != 0,
        dpi,
    })
}

fn zaun_encode(config: ZaunConfig, p: ZaunParams) -> Result<u16> {
    if config.dpi < p.dpi_step || config.dpi > p.dpi_max || !(config.dpi - p.dpi_step).is_multiple_of(p.dpi_step) {
        return Err(Error::Invalid(format!("{} DPI", config.dpi)));
    }
    let raw_lod =
        config.lift_off_mm.checked_sub(p.lod_offset).ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
    if raw_lod > 3 || (p.name == "M2K" && config.lift_off_mm == 1) {
        return Err(Error::Invalid("lift-off distance".into()));
    }
    if !config.usb_high && ZAUN_POLLING[config.polling_code as usize % 4] != 1000 {
        return Err(Error::Invalid("USB Full-speed supports only 1000 Hz".into()));
    }
    let mut word = (config.dpi / p.dpi_step - 1) & 0x01ff;
    word |= u16::from(raw_lod & 0b11) << 9;
    word |= u16::from(config.polling_code & 0b11) << 11;
    if config.usb_high {
        word |= 0x2000;
    }
    if config.angle_snapping {
        word |= 0x4000;
    }
    if config.primary_right {
        word |= 0x8000;
    }
    Ok(word)
}

fn zaun_settings(c: ZaunConfig, _p: ZaunParams) -> Settings {
    let mut settings = Settings {
        dpi_levels: vec![c.dpi],
        polling_hz: Some(if c.usb_high { ZAUN_POLLING[c.polling_code as usize % 4] } else { 1000 }),
        ..Default::default()
    };
    settings.options.insert("angle_snapping".into(), u16::from(c.angle_snapping));
    settings.options.insert("lift_off".into(), u16::from(c.lift_off_mm));
    settings.options.insert("usb_speed".into(), u16::from(c.usb_high));
    settings.options.insert("primary_button".into(), u16::from(c.primary_right));
    settings
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FinalmouseState {
    dpi: u16,
    polling_hz: u16,
}

fn finalmouse_battery_percent(millivolts: u16) -> u8 {
    if millivolts == 0 {
        return 0;
    }
    let voltage = f32::from(millivolts) / 1000.0;
    const VOLTAGES: [f32; 7] = [3.0, 3.62, 3.66, 3.74, 3.88, 4.17, 4.38];
    const PERCENTS: [f32; 7] = [0.2, 5.0, 10.0, 25.0, 50.0, 75.0, 100.0];
    if voltage >= VOLTAGES[6] {
        return 100;
    }
    if voltage <= VOLTAGES[0] {
        return 0;
    }
    for index in 0..VOLTAGES.len() - 1 {
        if voltage >= VOLTAGES[index] && voltage <= VOLTAGES[index + 1] {
            let fraction = (voltage - VOLTAGES[index]) / (VOLTAGES[index + 1] - VOLTAGES[index]);
            let percent = PERCENTS[index] + (PERCENTS[index + 1] - PERCENTS[index]) * fraction;
            return percent.round().clamp(0.0, 100.0) as u8;
        }
    }
    0
}

// CompX shared report-8 codec.
fn compx_checksum(payload: &[u8; 16]) -> u8 {
    let sum = payload[..15].iter().fold(8u32, |s, &b| s + u32::from(b));
    (0x55u32.wrapping_sub(sum & 0xff) & 0xff) as u8
}

fn compx_checksum_ok(payload: &[u8]) -> bool {
    payload.len() == 16 && payload[15] == compx_checksum(payload.try_into().expect("16 bytes"))
}

fn compx_simple(command: u8) -> [u8; 16] {
    let mut p = [0u8; 16];
    p[0] = command;
    p[15] = compx_checksum(&p);
    p
}

fn compx_read_payload(address: u16, length: u8) -> [u8; 16] {
    let mut p = [0u8; 16];
    p[0] = 0x08;
    p[2] = (address >> 8) as u8;
    p[3] = address as u8;
    p[4] = length;
    p[15] = compx_checksum(&p);
    p
}

fn compx_write_payload(address: u16, data: &[u8]) -> [u8; 16] {
    let mut p = [0u8; 16];
    p[0] = 0x07;
    p[2] = (address >> 8) as u8;
    p[3] = address as u8;
    p[4] = data.len() as u8;
    p[5..5 + data.len().min(10)].copy_from_slice(&data[..data.len().min(10)]);
    p[15] = compx_checksum(&p);
    p
}

fn compx_exchange(io: &mut Io, payload: [u8; 16]) -> Result<[u8; 16]> {
    let mut frame = [0u8; 17];
    frame[0] = 0x08;
    frame[1..].copy_from_slice(&payload);
    let mut reply = [0u8; 17];
    io.numbered_output_exchange(&frame, &mut reply, TIMEOUT, |a| {
        a.len() == 17 && a[0] == 0x08 && a[1] == payload[0] && compx_checksum_ok(&a[1..17])
    })?;
    let mut response = [0u8; 16];
    response.copy_from_slice(&reply[1..17]);
    if response[1] != 0 {
        return Err(Error::Protocol(format!(
            "the device rejected command {:02x} (status {})",
            payload[0], response[1]
        )));
    }
    Ok(response)
}

fn compx_read_flash(io: &mut Io, address: u16, length: usize) -> Result<Vec<u8>> {
    let mut out = vec![0u8; length];
    let mut offset = 0usize;
    while offset < length {
        let count = (length - offset).min(10);
        let response = compx_exchange(io, compx_read_payload(address + offset as u16, count as u8))?;
        if response[4] as usize != count {
            return Err(Error::Protocol(format!("flash read at {address:#x} answered {} bytes", response[4])));
        }
        out[offset..offset + count].copy_from_slice(&response[5..5 + count]);
        offset += count;
    }
    Ok(out)
}

fn compx_write_flash(io: &mut Io, address: u16, data: &[u8]) -> Result<()> {
    let mut offset = 0usize;
    while offset < data.len() {
        let count = (data.len() - offset).min(10);
        compx_exchange(io, compx_write_payload(address + offset as u16, &data[offset..offset + count]))?;
        offset += count;
    }
    Ok(())
}

fn compx_write_scalar(io: &mut Io, address: u16, value: u8) -> Result<()> {
    compx_write_flash(io, address, &[value, 0x55u8.wrapping_sub(value)])
}

fn compx_scalar(profile: &[u8], address: usize) -> Option<u8> {
    let value = *profile.get(address)?;
    let parity = *profile.get(address + 1)?;
    (value.wrapping_add(parity) == 0x55).then_some(value)
}

fn compx_decode_polling(code: u8) -> Option<u16> {
    Some(match code {
        0x08 => 125,
        0x04 => 250,
        0x02 => 500,
        0x01 => 1000,
        0x10 => 2000,
        0x20 => 4000,
        0x40 => 8000,
        _ => return None,
    })
}

fn compx_encode_polling(hz: u16) -> Option<u8> {
    Some(match hz {
        125 => 0x08,
        250 => 0x04,
        500 => 0x02,
        1000 => 0x01,
        2000 => 0x10,
        4000 => 0x20,
        8000 => 0x40,
        _ => return None,
    })
}

fn compx_decode_dpi(stage: &[u8]) -> Option<u16> {
    if stage.len() < 4 || stage[0] != stage[1] {
        return None;
    }
    let flags = stage[2];
    if stage[0].wrapping_add(stage[1]).wrapping_add(flags).wrapping_add(stage[3]) != 0x55 {
        return None;
    }
    let raw = u32::from(stage[0]) + (u32::from((flags & 0x0c) >> 2) << 8);
    let mut dpi = (raw + 1) * 50;
    if flags & 0x01 != 0 {
        dpi *= 2;
    }
    if flags & 0x02 != 0 {
        dpi *= 2;
    }
    u16::try_from(dpi).ok()
}

fn compx_encode_dpi(dpi: u16) -> Option<[u8; 4]> {
    let dpi_u32 = u32::from(dpi);
    if !(50..=42_000).contains(&dpi_u32) || !dpi_u32.is_multiple_of(50) {
        return None;
    }
    let (mut dpi_ex, mut scaled) = (0u8, dpi_u32);
    if dpi_u32 >= 30_100 {
        dpi_ex = 0x11;
        if !dpi_u32.is_multiple_of(100) {
            return None;
        }
        scaled /= 2;
    }
    let raw = scaled / 50 - 1;
    let high = (raw >> 8) as u8;
    let low = (raw & 0xff) as u8;
    let flags = (high << 2) | (high << 6) | dpi_ex | (dpi_ex << 4);
    let checksum = 0x55u8.wrapping_sub(low.wrapping_add(low).wrapping_add(flags));
    Some([low, low, flags, checksum])
}

// WALLHACK codec.
const WALLHACK_POLLING: [u16; 18] =
    [125, 250, 500, 1000, 1500, 2000, 2500, 3000, 3500, 4000, 4500, 5000, 5500, 6000, 6500, 7000, 7500, 8000];

fn wallhack_frame(body: [u8; 63]) -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[0] = 4;
    frame[1..].copy_from_slice(&body);
    frame
}

fn wallhack_exchange(io: &mut Io, body: [u8; 63], command: u8) -> Result<[u8; 63]> {
    let frame = wallhack_frame(body);
    let mut reply = [0u8; 64];
    io.numbered_output_exchange(&frame, &mut reply, TIMEOUT, |a| a.len() == 64 && a[0] == 4 && a[3] == command)?;
    let mut out = [0u8; 63];
    out.copy_from_slice(&reply[1..64]);
    Ok(out)
}

fn wallhack_read(io: &mut Io, address: u16, count: u8) -> Result<[u8; 63]> {
    let mut body = [0u8; 63];
    body[0] = 0;
    body[1] = 0;
    body[2] = 0xa4;
    body[3] = count;
    body[4] = address as u8;
    body[5] = (address >> 8) as u8;
    wallhack_exchange(io, body, 0xa4)
}

fn wallhack_write(io: &mut Io, address: u16, payload: &[u8]) -> Result<[u8; 63]> {
    let mut body = [0u8; 63];
    body[0] = 0;
    body[1] = 0;
    body[2] = 0xa5;
    body[3] = payload.len() as u8;
    body[4] = address as u8;
    body[5] = (address >> 8) as u8;
    body[7..7 + payload.len().min(50)].copy_from_slice(&payload[..payload.len().min(50)]);
    wallhack_exchange(io, body, 0xa5)
}

impl Driver for OpenMouse {
    fn commands(&self) -> Vec<Command> {
        if let Some(keychron) = &self.keychron {
            return keychron.commands();
        }
        if let Some(ninjutso) = &self.ninjutso {
            return ninjutso.commands();
        }
        if let Some(orbital) = &self.orbital {
            return orbital.commands();
        }
        if let Some(microsoft) = &self.microsoft {
            return microsoft.commands();
        }
        match self.params.family {
            Family::Zaunkoenig(_) => vec![command_at(&[0x03], 0, Effect::Change, "write configuration")],
            Family::Finalmouse(_) => vec![
                command_at(&[0x80 | 3, 0], 2, Effect::Read, "read DPI"),
                command_at(&[0x80 | 4, 0], 2, Effect::Read, "read polling rate"),
                command_at(&[0x80 | 5, 0], 2, Effect::Read, "read battery voltage"),
                command_at(&[0x80 | 38, 0], 2, Effect::Read, "read battery charge"),
                command_at(&[0x80 | 16, 0], 2, Effect::Read, "read DPI (Starlight X)"),
                command_at(&[0x80 | 17, 0], 2, Effect::Read, "read polling rate (Starlight X)"),
                command_at(&[0x80 | 16, 2], 2, Effect::Change, "set DPI"),
                command_at(&[0x80 | 17, 2], 2, Effect::Change, "set polling rate"),
            ],
            Family::Endgame => vec![command_at(&[0x08, 0x04], 0, Effect::Read, "read power")],
            Family::Compx(_) => vec![
                command_at(&[0x08, 0x04], 0, Effect::Read, "read battery"),
                command_at(&[0x08, 0x08], 0, Effect::Read, "read flash"),
                command_at(&[0x08, 0x12], 0, Effect::Read, "read firmware"),
                command_at(&[0x08, 0x07], 0, Effect::Change, "write flash"),
            ],
            Family::Moddo => vec![command_at(&[0x02], 0, Effect::Change, "write configuration")],
            Family::Fantech => vec![
                command_at(&[0x90], 0, Effect::Read, "read DPI"),
                command_at(&[0x83], 0, Effect::Read, "read polling rate"),
                command_at(&[0x10], 0, Effect::Change, "set DPI"),
                command_at(&[0x08], 0, Effect::Change, "set polling rate"),
            ],
            Family::WallhackMouse => vec![
                command_at(&[0xba], 3, Effect::Read, "read battery"),
                command_at(&[0xa4], 3, Effect::Read, "read configuration"),
                command_at(&[0xa5], 3, Effect::Change, "write configuration"),
            ],
            Family::X11 => vec![command_at(&[0x06, 0x09], 0, Effect::Change, "set polling rate")],
            Family::Wooting => vec![command_at(&[0xd1, 0xda, 0x01], 0, Effect::Read, "read version")],
            Family::Keychron8K
            | Family::Keychron1K
            | Family::Keychron4K
            | Family::Keychron8KNordic
            | Family::KeychronNape
            | Family::NinjutsoLegacy
            | Family::NinjutsoCurrent
            | Family::OrbitalDmsV1
            | Family::OrbitalDmsV2
            | Family::MicrosoftClassic
            | Family::MicrosoftPro
            | Family::Placeholder => Vec::new(),
        }
    }

    fn identify(&mut self, _vendor_id: u16, product_id: u16) {
        if let Some(keychron) = &mut self.keychron {
            keychron.identify(product_id);
        }
        if let Some(ninjutso) = &mut self.ninjutso {
            ninjutso.identify(product_id);
        }
        if let Some(orbital) = &mut self.orbital {
            orbital.identify(product_id);
        }
    }

    fn source(&self) -> &'static str {
        self.source
    }

    fn profiles(&self) -> u8 {
        1
    }

    fn can_save(&self) -> bool {
        false
    }

    fn changes_stay(&self) -> bool {
        !matches!(self.params.family, Family::Placeholder | Family::Wooting | Family::Endgame)
    }

    fn read(&mut self, io: &mut Io) -> Result<Reading> {
        if let Some(keychron) = &mut self.keychron {
            return keychron.read(io);
        }
        if let Some(ninjutso) = &mut self.ninjutso {
            return ninjutso.read(io);
        }
        if let Some(orbital) = &mut self.orbital {
            return orbital.read(io);
        }
        if let Some(microsoft) = &mut self.microsoft {
            return microsoft.read(io);
        }
        match self.params.family {
            Family::Zaunkoenig(p) => self.read_zaunkoenig(io, p),
            Family::Finalmouse(p) => self.read_finalmouse(io, p),
            Family::Endgame => self.read_endgame(io),
            Family::Compx(p) => self.read_compx(io, p),
            Family::Moddo => self.read_moddo(io),
            Family::Fantech => self.read_fantech(io),
            Family::WallhackMouse => self.read_wallhack(io),
            Family::X11 => self.read_x11(io),
            Family::Wooting => self.read_wooting(io),
            Family::Keychron8K
            | Family::Keychron1K
            | Family::Keychron4K
            | Family::Keychron8KNordic
            | Family::KeychronNape => unreachable!("keychron driver"),
            Family::NinjutsoLegacy | Family::NinjutsoCurrent => unreachable!("ninjutso driver"),
            Family::OrbitalDmsV1 | Family::OrbitalDmsV2 => unreachable!("orbital driver"),
            Family::MicrosoftClassic | Family::MicrosoftPro => unreachable!("microsoft driver"),
            Family::Placeholder => Ok(Reading {
                details: vec![("Protocol".into(), "OpenMouse protocol, settings read not implemented yet".into())],
                problem: Some("this OpenMouse model is recognized but its settings are not implemented yet".into()),
                ..Default::default()
            }),
        }
    }

    fn apply(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        if let Some(keychron) = &mut self.keychron {
            return keychron.apply(io, from, to);
        }
        if let Some(ninjutso) = &mut self.ninjutso {
            return ninjutso.apply(io, from, to);
        }
        if let Some(orbital) = &mut self.orbital {
            return orbital.apply(io, from, to);
        }
        if let Some(microsoft) = &mut self.microsoft {
            return microsoft.apply(io, from, to);
        }
        match self.params.family {
            Family::Zaunkoenig(p) => self.apply_zaunkoenig(io, from, to, p),
            Family::Finalmouse(p) => self.apply_finalmouse(io, from, to, p),
            Family::Endgame => Ok(()),
            Family::Compx(p) => self.apply_compx(io, from, to, p),
            Family::Moddo => self.apply_moddo(io, from, to),
            Family::Fantech => self.apply_fantech(io, from, to),
            Family::WallhackMouse => self.apply_wallhack(io, from, to),
            Family::X11 => self.apply_x11(io, from, to),
            Family::Wooting
            | Family::Keychron8K
            | Family::Keychron1K
            | Family::Keychron4K
            | Family::Keychron8KNordic
            | Family::KeychronNape
            | Family::NinjutsoLegacy
            | Family::NinjutsoCurrent
            | Family::OrbitalDmsV1
            | Family::OrbitalDmsV2
            | Family::MicrosoftClassic
            | Family::MicrosoftPro
            | Family::Placeholder => Ok(()),
        }
    }

    fn save(&mut self, _io: &mut Io) -> Result<()> {
        Err(Error::Invalid("these devices store every change by themselves".into()))
    }
}

impl OpenMouse {
    fn read_zaunkoenig(&mut self, io: &mut Io, p: ZaunParams) -> Result<Reading> {
        let mut buf = [0u8; 64];
        let mut reading = Reading::default();
        if io.read_numbered(2, &mut buf)? >= 2 {
            let start = usize::from(u8::from(buf[0] == 2));
            let end = buf[start..].iter().position(|b| *b == 0).map_or(buf.len(), |n| start + n);
            let version = String::from_utf8_lossy(&buf[start..end]).trim().to_owned();
            if !version.is_empty() {
                reading.details.push(("Firmware".into(), version));
            }
        }
        let mut report = [0u8; 64];
        io.read_numbered(3, &mut report)?;
        let start = usize::from(u8::from(report[0] == 3));
        if report.len() < start + 2 {
            reading.problem = Some("Zaunkoenig configuration report is too short".into());
            return Ok(reading);
        }
        let word = u16::from_le_bytes([report[start], report[start + 1]]);
        let config = match zaun_decode(word, p) {
            Ok(config) => config,
            Err(e) => {
                reading.problem = Some(e.to_string());
                return Ok(reading);
            }
        };
        self.zaun = Some(config);
        let settings = zaun_settings(config, p);
        reading.active_dpi = Some(1);
        reading.settings = settings;
        reading.limits.dpi = Some(DpiLimits { min: p.dpi_step, max: p.dpi_max, step: p.dpi_step });
        reading.limits.polling_hz = vec![1000, 2000, 4000, 8000];
        let on_off = || vec![(0, "Off".to_string()), (1, "On".to_string())];
        reading.limits.options.push(Choice { id: "angle_snapping", label: "Angle snapping", values: on_off() });
        reading.limits.options.push(Choice {
            id: "lift_off",
            label: "Lift-off distance",
            values: (1..=3).map(|mm| (mm, format!("{mm} mm"))).collect(),
        });
        reading.limits.options.push(Choice {
            id: "usb_speed",
            label: "USB speed",
            values: vec![(0, "Full".into()), (1, "High".into())],
        });
        reading.limits.options.push(Choice {
            id: "primary_button",
            label: "Primary button",
            values: vec![(0, "Left".into()), (1, "Right".into())],
        });
        if p.name == "M2K"
            && let Some(choice) = reading.limits.options.iter_mut().find(|c| c.id == "lift_off")
        {
            choice.values.retain(|(v, _)| *v != 1);
        }
        Ok(reading)
    }

    fn apply_zaunkoenig(&mut self, io: &mut Io, from: &Settings, to: &Settings, p: ZaunParams) -> Result<()> {
        let current = self.zaun.ok_or_else(|| Error::Invalid("Zaunkoenig configuration was not read".into()))?;
        let option = |id: &str, default: u16| to.options.get(id).copied().unwrap_or(default);
        let mut config = current;
        if to.dpi_levels != from.dpi_levels {
            let dpi = *to.dpi_levels.first().ok_or_else(|| Error::Invalid("DPI".into()))?;
            config.dpi = dpi;
        }
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            let code = match hz {
                1000 => 3,
                2000 => 2,
                4000 => 1,
                8000 => 0,
                _ => return Err(Error::Invalid(format!("{hz} Hz"))),
            };
            config.polling_code = code;
        }
        config.angle_snapping = option("angle_snapping", u16::from(config.angle_snapping)) != 0;
        config.lift_off_mm = option("lift_off", u16::from(config.lift_off_mm)) as u8;
        config.usb_high = option("usb_speed", u16::from(config.usb_high)) != 0;
        config.primary_right = option("primary_button", u16::from(config.primary_right)) != 0;
        let word = zaun_encode(config, p)?;
        let report = [0x03, (word & 0xff) as u8, (word >> 8) as u8, 0, 0];
        io.send_numbered(&report)?;
        self.zaun = Some(config);
        Ok(())
    }

    fn finalmouse_exchange(&self, io: &mut Io, command: u8, payload: &[u8], p: FinalParams) -> Result<Vec<u8>> {
        if payload.len() > 60 {
            return Err(Error::Invalid("Finalmouse payload is too long".into()));
        }
        let mut body = [0u8; 63];
        body[0] = (2 + payload.len()) as u8;
        body[1] = 0x80 | command;
        body[2] = payload.len() as u8;
        body[3..3 + payload.len()].copy_from_slice(payload);
        let mut frame = [0u8; 64];
        frame[0] = p.out_id;
        frame[1..].copy_from_slice(&body);
        let mut reply = [0u8; 64];
        io.numbered_output_exchange(&frame, &mut reply, TIMEOUT, |a| {
            a.len() == 64
                && (a[0] == p.in_id || matches!(a[0], 1 | 2 | 3 | 5))
                && a[2] == command
                && usize::from(a[3]) + 4 <= a.len()
        })?;
        let length = usize::from(reply[3]).min(reply.len() - 4);
        Ok(reply[4..4 + length].to_vec())
    }

    fn read_finalmouse(&mut self, io: &mut Io, p: FinalParams) -> Result<Reading> {
        let mut reading = Reading::default();
        let dpi_cmd = if p.slx { 16 } else { 3 };
        let polling_cmd = if p.slx { 17 } else { 4 };
        let dpi_payload = self.finalmouse_exchange(io, dpi_cmd, &[], p)?;
        let polling_payload = self.finalmouse_exchange(io, polling_cmd, &[], p)?;
        let dpi = if dpi_payload.len() >= 2 { u16::from_le_bytes([dpi_payload[0], dpi_payload[1]]) } else { 0 };
        let hz =
            if polling_payload.len() >= 2 { u16::from_le_bytes([polling_payload[0], polling_payload[1]]) } else { 0 };
        if dpi == 0 || hz == 0 {
            reading.problem = Some(format!("Finalmouse reported DPI {dpi} and polling {hz} Hz"));
        }
        let mut battery = None;
        if let Ok(payload) = self.finalmouse_exchange(io, if p.slx { 38 } else { 5 }, &[], p) {
            let (percent, charging) = if p.slx && payload.len() >= 3 {
                (payload[0].min(100), false)
            } else if payload.len() >= 2 {
                (finalmouse_battery_percent(u16::from_le_bytes([payload[0], payload[1]])), false)
            } else {
                (100, false)
            };
            battery = Some((percent, charging));
        }
        reading.battery = battery;
        self.finalmouse = Some(FinalmouseState { dpi, polling_hz: hz });
        reading.settings.dpi_levels = vec![dpi];
        reading.settings.polling_hz = (hz != 0).then_some(hz);
        reading.active_dpi = Some(1);
        reading.limits.dpi = Some(DpiLimits { min: 100, max: p.dpi_max, step: 50 });
        reading.limits.polling_hz = vec![125, 250, 500, 1000, 2000, 4000, 8000];
        Ok(reading)
    }

    fn apply_finalmouse(&mut self, io: &mut Io, from: &Settings, to: &Settings, p: FinalParams) -> Result<()> {
        if to.dpi_levels != from.dpi_levels {
            let dpi = *to.dpi_levels.first().ok_or_else(|| Error::Invalid("DPI".into()))?;
            if !(100..=p.dpi_max).contains(&dpi) {
                return Err(Error::Invalid(format!("{dpi} DPI")));
            }
            self.finalmouse_exchange_io(io, 16, &dpi.to_le_bytes(), p)?;
        }
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            self.finalmouse_exchange_io(io, 17, &hz.to_le_bytes(), p)?;
        }
        Ok(())
    }

    fn finalmouse_exchange_io(&self, io: &mut Io, command: u8, payload: &[u8], p: FinalParams) -> Result<Vec<u8>> {
        self.finalmouse_exchange(io, command, payload, p)
    }

    fn read_endgame(&self, io: &mut Io) -> Result<Reading> {
        io.forbid_changes();
        let mut reading = Reading::default();
        let mut frame = [0u8; 17];
        frame[0] = 0x08;
        frame[1] = 0x04;
        let sum: u32 = frame[..16].iter().map(|b| u32::from(*b)).sum();
        frame[16] = (0x55u32.wrapping_sub(sum & 0xff) & 0xff) as u8;
        if io.send_numbered(&frame).is_ok() {
            let mut reply = [0u8; 17];
            if io.read_at_least(&mut reply, TIMEOUT).is_ok() {
                let body = if reply[0] == 0x09 { &reply[1..17] } else { &reply[..16] };
                if body.len() >= 7 && body[0] == 0x04 && body[1] == 0 && body[5] <= 100 {
                    reading.battery = Some((body[5], body[6] != 0));
                }
            }
        }
        Ok(reading)
    }

    fn read_compx(&mut self, io: &mut Io, p: CompxParams) -> Result<Reading> {
        self.compx_profile.clear();
        let mut reading = Reading::default();
        if let Ok(battery) = compx_exchange(io, compx_simple(0x04))
            && battery[5] <= 100
        {
            reading.battery = Some((battery[5], battery[6] == 1));
        }
        if let Ok(firmware) = compx_exchange(io, compx_simple(0x12)) {
            reading.firmware = Some(format!("{}.{:02x}", firmware[5], firmware[6]));
        }
        let mut profile = vec![0u8; 0xb7];
        for (start, end) in [(0usize, 0x2c), (0xa8, 0xb7)] {
            let mut address = start;
            while address < end {
                let length = (end - address).min(10);
                let chunk = compx_read_flash(io, address as u16, length)?;
                profile[address..address + length].copy_from_slice(&chunk);
                address += length;
            }
        }
        self.compx_profile = profile;
        let mut problems = Vec::new();
        let settings = &mut reading.settings;
        let polling = compx_scalar(&self.compx_profile, 0).and_then(compx_decode_polling);
        match polling {
            Some(hz) => settings.polling_hz = Some(hz),
            None => problems.push("polling rate".into()),
        }
        let count = compx_scalar(&self.compx_profile, 2).map_or(1, |c| c.clamp(1, 8) as usize);
        let active = compx_scalar(&self.compx_profile, 4).map_or(0, |c| c as usize).min(count.saturating_sub(1));
        reading.active_dpi = Some((active + 1) as u8);
        let mut stages = Vec::new();
        for index in 0..count {
            let offset = 12 + index * 4;
            if offset + 4 > self.compx_profile.len() {
                break;
            }
            match compx_decode_dpi(&self.compx_profile[offset..offset + 4]) {
                Some(dpi) if dpi <= p.dpi_max => stages.push(dpi),
                _ => {
                    problems.push(format!("DPI stage {}", index + 1));
                    stages.clear();
                    break;
                }
            }
        }
        settings.dpi_levels = stages.clone();
        if !stages.is_empty() {
            reading.limits.dpi = Some(DpiLimits { min: 50, max: p.dpi_max, step: 50 });
        }
        reading.limits.polling_hz = vec![125, 250, 500, 1000, 2000, 4000, 8000];
        let lod = compx_scalar(&self.compx_profile, 10);
        if let Some(code) = lod {
            if matches!(code, 1..=3) {
                settings.options.insert("lift_off".into(), code as u16);
                reading.limits.options.push(Choice {
                    id: "lift_off",
                    label: "Lift-off distance",
                    values: vec![(3, "Low".into()), (1, "Medium".into()), (2, "High".into())],
                });
            } else {
                problems.push(format!("lift-off code {code}"));
            }
        }
        if let Some(ms) = compx_scalar(&self.compx_profile, 0xa9).filter(|ms| *ms <= 30) {
            settings.options.insert("debounce".into(), ms.into());
            reading.limits.options.push(Choice {
                id: "debounce",
                label: "Debounce time",
                values: (0..=30).map(|ms| (ms, format!("{ms} ms"))).collect(),
            });
        } else {
            problems.push("debounce time".into());
        }
        let switches = [("motion_sync", 0xab), ("angle_snapping", 0xaf), ("ripple_control", 0xb1)];
        for (id, address) in switches {
            if let Some(value) = compx_scalar(&self.compx_profile, address).filter(|v| *v <= 1) {
                settings.options.insert(id.into(), value.into());
                reading.limits.options.push(Choice {
                    id,
                    label: match id {
                        "motion_sync" => "Motion sync",
                        "angle_snapping" => "Angle snapping",
                        _ => "Ripple control",
                    },
                    values: vec![(0, "Off".into()), (1, "On".into())],
                });
            } else if self.compx_profile.len() > address + 1 {
                problems.push(id.into());
            }
        }
        if !problems.is_empty() {
            reading.problem = Some(format!("unexpected settings: {}", problems.join(", ")));
        }
        Ok(reading)
    }

    fn apply_compx(&mut self, io: &mut Io, from: &Settings, to: &Settings, p: CompxParams) -> Result<()> {
        if self.compx_profile.is_empty() {
            return Err(Error::Invalid("the CompX mouse was not read first".into()));
        }
        let option = |s: &Settings, id: &str| -> Result<u8> {
            s.options.get(id).and_then(|v| u8::try_from(*v).ok()).ok_or_else(|| Error::Invalid(id.into()))
        };
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            let code = compx_encode_polling(hz).ok_or_else(|| Error::Invalid(format!("{hz} Hz")))?;
            compx_write_scalar(io, 0, code)?;
        }
        if to.options.get("lift_off") != from.options.get("lift_off") {
            let code = option(to, "lift_off")?;
            if !matches!(code, 1..=3) {
                return Err(Error::Invalid("lift-off distance".into()));
            }
            compx_write_scalar(io, 10, code)?;
        }
        if to.options.get("debounce") != from.options.get("debounce") {
            let ms = option(to, "debounce")?;
            if ms > 30 {
                return Err(Error::Invalid(format!("debounce {ms} ms")));
            }
            compx_write_scalar(io, 0xa9, ms)?;
        }
        for (id, address) in [("motion_sync", 0xab), ("angle_snapping", 0xaf), ("ripple_control", 0xb1)] {
            if to.options.get(id) != from.options.get(id) {
                let value = option(to, id)?;
                if value > 1 {
                    return Err(Error::Invalid(id.into()));
                }
                compx_write_scalar(io, address, value)?;
            }
        }
        if to.dpi_levels != from.dpi_levels {
            if to.dpi_levels.len() != from.dpi_levels.len() {
                return Err(Error::Invalid("DPI stage count".into()));
            }
            for (index, dpi) in to.dpi_levels.iter().enumerate() {
                if *dpi == from.dpi_levels[index] {
                    continue;
                }
                if *dpi > p.dpi_max {
                    return Err(Error::Invalid(format!("{dpi} DPI")));
                }
                let encoded = compx_encode_dpi(*dpi).ok_or_else(|| Error::Invalid(format!("{dpi} DPI")))?;
                compx_write_flash(io, (12 + index * 4) as u16, &encoded)?;
            }
        }
        Ok(())
    }

    fn read_moddo(&mut self, io: &mut Io) -> Result<Reading> {
        let mut buf = [0u8; 64];
        let n = io.read_numbered(0x02, &mut buf)?;
        let payload = if n > 0 && buf[0] == 0x02 { &buf[1..n.min(64)] } else { &buf[..n.min(64)] };
        if payload.len() < 7 {
            return Ok(Reading {
                problem: Some("moddoMOUSE configuration was not ready".into()),
                ..Default::default()
            });
        }
        let polling = u16::from_le_bytes([payload[0], payload[1]]);
        let lift = payload[2];
        let dpi_x = u16::from_le_bytes([payload[3], payload[4]]);
        let dpi_y = u16::from_le_bytes([payload[5], payload[6]]);
        if polling == 0 || !(50..=26_000).contains(&dpi_x) || !dpi_x.is_multiple_of(50) {
            return Ok(Reading {
                problem: Some("moddoMOUSE configuration was not ready".into()),
                ..Default::default()
            });
        }
        let mut reading = Reading::default();
        reading.settings.dpi_levels = vec![dpi_x];
        reading.settings.polling_hz = Some(polling);
        if dpi_x == dpi_y {
            reading.limits.dpi = Some(DpiLimits { min: 50, max: 26_000, step: 50 });
        } else {
            reading.details.push(("DPI".into(), format!("{dpi_x} × {dpi_y} (separate axes)")));
        }
        reading.limits.polling_hz = vec![125, 250, 500, 1000];
        if matches!(lift, 1 | 2) {
            reading.settings.options.insert("lift_off".into(), lift.into());
            reading.limits.options.push(Choice {
                id: "lift_off",
                label: "Lift-off distance",
                values: vec![(1, "1 mm".into()), (2, "2 mm".into())],
            });
        }
        let mut bat = [0u8; 64];
        if let Ok(n) = io.read_numbered(0x04, &mut bat) {
            let payload = if n > 0 && bat[0] == 0x04 { &bat[1..n.min(64)] } else { &bat[..n.min(64)] };
            if payload.len() >= 4 && payload[3] & 1 != 0 && payload[0] <= 100 {
                let status = payload[2];
                reading.battery = Some((payload[0], matches!(status, 0x44 | 0x46)));
            }
        }
        let mut fw = [0u8; 64];
        if let Ok(n) = io.read_numbered(0x03, &mut fw) {
            let payload = if n > 0 && fw[0] == 0x03 { &fw[1..n.min(64)] } else { &fw[..n.min(64)] };
            if payload.len() >= 8 {
                let version = |offset: usize| {
                    let v = &payload[offset..offset + 4];
                    (v.iter().any(|b| *b != 0)).then(|| format!("v{}.{}.{}", v[0], v[1], v[2]))
                };
                if let Some(mouse) = version(4) {
                    reading.firmware = Some(mouse);
                }
                if let Some(dongle) = version(0) {
                    reading.details.push(("Dongle firmware".into(), dongle));
                }
            }
        }
        Ok(reading)
    }

    fn moddo_read_config(&self, io: &mut Io) -> Result<[u8; 11]> {
        let mut buf = [0u8; 64];
        let n = io.read_numbered(0x02, &mut buf)?;
        let payload = if n > 0 && buf[0] == 0x02 { &buf[1..n.min(64)] } else { &buf[..n.min(64)] };
        if payload.len() < 11 {
            return Err(Error::Protocol("moddoMOUSE configuration report is short".into()));
        }
        let mut config = [0u8; 11];
        config.copy_from_slice(&payload[..11]);
        Ok(config)
    }

    fn apply_moddo(&mut self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        let mut config = self.moddo_read_config(io)?;
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            if ![125u16, 250, 500, 1000].contains(&hz) {
                return Err(Error::Invalid(format!("{hz} Hz")));
            }
            config[0..2].copy_from_slice(&hz.to_le_bytes());
        }
        if to.dpi_levels != from.dpi_levels {
            let dpi = *to.dpi_levels.first().ok_or_else(|| Error::Invalid("DPI".into()))?;
            if !(50..=26_000).contains(&dpi) || !dpi.is_multiple_of(50) {
                return Err(Error::Invalid(format!("{dpi} DPI")));
            }
            config[3..5].copy_from_slice(&dpi.to_le_bytes());
            config[5..7].copy_from_slice(&dpi.to_le_bytes());
        }
        if to.options.get("lift_off") != from.options.get("lift_off") {
            let lift = to.options.get("lift_off").copied().ok_or_else(|| Error::Invalid("lift-off distance".into()))?;
            if !matches!(lift, 1 | 2) {
                return Err(Error::Invalid("lift-off distance".into()));
            }
            config[2] = lift as u8;
        }
        let mut report = vec![0x02];
        report.extend_from_slice(&config);
        io.send_numbered(&report)?;
        Ok(())
    }

    fn fantech_query(&self, io: &mut Io, command: u8, args: &[u8]) -> Result<[u8; 64]> {
        let mut request = [0u8; 64];
        request[0] = command;
        for (index, byte) in args.iter().enumerate().take(63) {
            request[index + 1] = *byte;
        }
        io.feature_query(&request, Duration::from_millis(30), |a| a.iter().any(|b| *b != 0))
    }

    fn read_fantech(&mut self, io: &mut Io) -> Result<Reading> {
        let mut reading = Reading::default();
        let dpi = self.fantech_query(io, 0x90, &[0])?;
        let rate = self.fantech_query(io, 0x83, &[])?;
        let slot = usize::from(dpi[2].min(7));
        let slots = usize::from(dpi[3].clamp(1, 8));
        let x = u16::from_le_bytes([dpi[8 + slot * 2], dpi[9 + slot * 2]]);
        let y = u16::from_le_bytes([dpi[24 + slot * 2], dpi[25 + slot * 2]]);
        let hz = match rate[2] {
            0 => 8000,
            1 => 4000,
            2 => 2000,
            3 => 1000,
            4 => 500,
            5 => 125,
            other => {
                reading.problem = Some(format!("Fantech polling rate code {other}"));
                0
            }
        };
        if x == 0 {
            reading.problem = Some("Fantech GET_DPI carried no DPI value".into());
        }
        reading.settings.dpi_levels = vec![x];
        reading.settings.polling_hz = (hz != 0).then_some(hz);
        reading.active_dpi = Some(slot as u8 + 1);
        reading.active_profile = Some(slot as u8 + 1);
        self.fantech_slot = Some(slot as u8);
        if x > 0 && x == y {
            reading.limits.dpi = Some(DpiLimits { min: 100, max: 42_000, step: 50 });
        }
        reading.limits.polling_hz = vec![125, 500, 1000, 2000, 4000, 8000];
        reading.details.push(("DPI slots".into(), format!("{slots} slots")));
        Ok(reading)
    }

    fn apply_fantech(&self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            let code = match hz {
                8000 => 0,
                4000 => 1,
                2000 => 2,
                1000 => 3,
                500 => 4,
                125 => 5,
                _ => return Err(Error::Invalid(format!("{hz} Hz"))),
            };
            let _ = self.fantech_query(io, 0x08, &[code])?;
        }
        if to.dpi_levels != from.dpi_levels {
            let dpi = *to.dpi_levels.first().ok_or_else(|| Error::Invalid("DPI".into()))?;
            if !(100..=42_000).contains(&dpi) || !dpi.is_multiple_of(50) {
                return Err(Error::Invalid(format!("{dpi} DPI")));
            }
            let current = self.fantech_query(io, 0x90, &[0])?;
            let slot = usize::from(current[2].min(7));
            if self.fantech_slot.is_some_and(|expected| usize::from(expected) != slot) {
                return Err(Error::Invalid(format!(
                    "the mouse switched to DPI slot {} since the page was edited: nothing was changed, check the page and try again",
                    slot + 1
                )));
            }
            let slots = current[3].clamp(1, 8);
            let mut request = [0u8; 64];
            request[0] = 0x10;
            request[1] = 0;
            request[2] = slot as u8;
            request[3] = slots;
            request[8..40].copy_from_slice(&current[8..40]);
            request[8 + slot * 2..10 + slot * 2].copy_from_slice(&dpi.to_le_bytes());
            request[24 + slot * 2..26 + slot * 2].copy_from_slice(&dpi.to_le_bytes());
            let _ = io.feature_query(&request, Duration::from_millis(30), |a| a.iter().any(|b| *b != 0))?;
        }
        Ok(())
    }

    fn read_wallhack(&mut self, io: &mut Io) -> Result<Reading> {
        let mut reading = Reading::default();
        let battery = [0, 0, 0xba, 0, 0, 0, 0];
        let mut body = [0u8; 63];
        body[..battery.len()].copy_from_slice(&battery);
        if let Ok(reply) = wallhack_exchange(io, body, 0xba)
            && reply[7] <= 100
        {
            reading.battery = Some((reply[7], reply[8] == 1));
        }
        let polling_reply = wallhack_read(io, 104, 1)?;
        let rank = polling_reply[7];
        let hz = WALLHACK_POLLING.get(usize::from(rank)).copied();
        if let Some(hz) = hz {
            reading.settings.polling_hz = Some(hz);
        } else {
            reading.problem = Some(format!("WALLHACK polling rank {rank}"));
        }
        let rank_reply = wallhack_read(io, 12, 1)?;
        let stage = rank_reply[7].min(7);
        self.wallhack_stage = Some(stage);
        reading.active_profile = Some(stage + 1);
        let record = wallhack_read(io, 77 + u16::from(stage) * 9, 9)?;
        let dpi = u16::from_le_bytes([record[9], record[10]]);
        if (100..=30_000).contains(&dpi) {
            reading.settings.dpi_levels = vec![dpi];
            reading.active_dpi = Some(stage + 1);
            reading.limits.dpi = Some(DpiLimits { min: 100, max: 30_000, step: 50 });
        } else {
            reading.problem = Some(format!("WALLHACK DPI {dpi}"));
        }
        reading.limits.polling_hz = vec![125, 250, 500, 1000, 2000, 4000, 8000];
        Ok(reading)
    }

    fn apply_wallhack(&self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            let rank =
                WALLHACK_POLLING.iter().position(|v| *v == hz).ok_or_else(|| Error::Invalid(format!("{hz} Hz")))?;
            let _ = wallhack_write(io, 104, &[rank as u8])?;
        }
        if to.dpi_levels != from.dpi_levels {
            let dpi = *to.dpi_levels.first().ok_or_else(|| Error::Invalid("DPI".into()))?;
            if !(100..=30_000).contains(&dpi) || !(dpi - 100).is_multiple_of(50) {
                return Err(Error::Invalid(format!("{dpi} DPI")));
            }
            let rank_reply = wallhack_read(io, 12, 1)?;
            let stage = rank_reply[7].min(7);
            if self.wallhack_stage.is_some_and(|expected| expected != stage) {
                return Err(Error::Invalid(format!(
                    "the mouse switched to DPI stage {} since the page was edited: nothing was changed, check the page and try again",
                    stage + 1
                )));
            }
            let [lo, hi] = dpi.to_le_bytes();
            let _ = wallhack_write(io, 77 + u16::from(stage) * 9, &[1, 0, lo, hi, 0x90, 1, 0xff, 0xff, 0])?;
        }
        Ok(())
    }

    fn read_x11(&mut self, io: &mut Io) -> Result<Reading> {
        let mut buf = [0u8; 64];
        let mut reading = Reading::default();
        let n = match io.read_numbered(0x06, &mut buf) {
            Ok(n) if n >= 5 => n.min(buf.len()),
            Ok(_) => {
                reading.problem = Some("the X11 polling feature report was too short".into());
                return Ok(reading);
            }
            Err(_) => {
                reading.problem = Some("the X11 polling feature report did not answer".into());
                return Ok(reading);
            }
        };
        let bytes = if buf[0] == 0x06 { &buf[1..n] } else { &buf[..n] };
        let payload = if bytes.len() >= 4 && bytes[0] == 0x09 && bytes[1] == 0x01 { &bytes[2..] } else { bytes };
        let Some(&[code, inverse]) = payload.get(..2) else {
            reading.problem = Some("the X11 polling feature report was too short".into());
            return Ok(reading);
        };
        let hz = if inverse != code ^ 0xff {
            None
        } else {
            match code {
                0x08 => Some(125u16),
                0x04 => Some(250),
                0x02 => Some(500),
                0x01 => Some(1000),
                _ => None,
            }
        };
        if hz.is_none() {
            reading.problem = Some("the X11 polling report has an unknown rate code".into());
            return Ok(reading);
        }
        reading.settings.polling_hz = hz;
        reading.limits.polling_hz = vec![125, 250, 500, 1000];
        Ok(reading)
    }

    fn apply_x11(&self, io: &mut Io, from: &Settings, to: &Settings) -> Result<()> {
        if to.polling_hz != from.polling_hz {
            let hz = to.polling_hz.ok_or_else(|| Error::Invalid("polling rate".into()))?;
            let code = match hz {
                125 => 0x08,
                250 => 0x04,
                500 => 0x02,
                1000 => 0x01,
                _ => return Err(Error::Invalid(format!("{hz} Hz"))),
            };
            let report = [0x06, 0x09, 0x01, code, 0xff - code, 0, 0, 0, 0];
            io.send_numbered(&report)?;
        }
        Ok(())
    }

    fn read_wooting(&self, io: &mut Io) -> Result<Reading> {
        io.forbid_changes();
        let request = [0xd1, 0xda, 0x01, 0, 0, 0, 0, 0];
        let mut reading = Reading::default();
        if let Ok(reply) = io.feature_query(&request, Duration::from_millis(100), |a| a[2] == 0x01 && a[3] == 0x88) {
            let version =
                String::from_utf8_lossy(&reply[4..]).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_owned();
            if !version.is_empty() {
                reading.firmware = Some(version);
            }
        }
        Ok(reading)
    }
}

// The shared query helper is used by Finalmouse through `finalmouse_exchange`.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compx_checksum_and_dpi_round_trip() {
        let p = compx_simple(0x04);
        assert!(compx_checksum_ok(&p));
        for dpi in [50u16, 400, 800, 1600, 10_000, 26_000, 30_100, 42_000] {
            let bytes = compx_encode_dpi(dpi).expect("encodes");
            assert_eq!(compx_decode_dpi(&bytes), Some(dpi), "{dpi} -> {bytes:?}");
        }
        assert!(compx_encode_dpi(25).is_none());
    }

    #[test]
    fn compx_polling_table_round_trips() {
        for hz in [125u16, 250, 500, 1000, 2000, 4000, 8000] {
            let code = compx_encode_polling(hz).unwrap();
            assert_eq!(compx_decode_polling(code), Some(hz));
        }
        assert!(compx_encode_polling(333).is_none());
    }

    #[test]
    fn zaunkoenig_config_word_round_trips() {
        let p = ZAUN_M3K;
        let config = ZaunConfig {
            usb_high: true,
            polling_code: 1,
            lift_off_mm: 3,
            angle_snapping: true,
            primary_right: false,
            dpi: 1600,
        };
        let word = zaun_encode(config, p).unwrap();
        assert_eq!(zaun_decode(word, p).unwrap(), config);
        assert!(zaun_encode(ZaunConfig { usb_high: false, polling_code: 1, ..config }, p).is_err());
    }

    #[test]
    fn finalmouse_battery_curve_and_wallhack_helpers() {
        assert_eq!(finalmouse_battery_percent(0), 0);
        assert_eq!(finalmouse_battery_percent(4380), 100);
        assert!(finalmouse_battery_percent(3880) >= 50);
        assert_eq!(WALLHACK_POLLING[3], 1000);
        assert_eq!(WALLHACK_POLLING[17], 8000);
    }

    #[test]
    fn registry_models_select_their_driver_family_and_collection() {
        let cases: &[(u16, u16, Family, u16)] = &[
            (0x3434, 0xd060, Family::Keychron8K, 0xffc1),
            (0x3434, 0xd030, Family::Keychron1K, 0x8c),
            (0x3434, 0xd040, Family::Keychron4K, 0xff0a),
            (0x3434, 0xd038, Family::Keychron4K, 0xff0a),
            (0x3434, 0xd077, Family::Keychron8KNordic, 0xff0a),
            (0x3434, 0x0440, Family::KeychronNape, 0xff60),
            (0x31e3, 0x1100, Family::Wooting, 0xff55),
            (0x1915, 0xae11, Family::NinjutsoLegacy, 0xff00),
            (0x1915, 0xae8c, Family::NinjutsoLegacy, 0xff00),
            (0x093a, 0xe010, Family::NinjutsoCurrent, 0xff00),
            (0x093a, 0xeb01, Family::NinjutsoCurrent, 0xff00),
            (0x1915, 0x080c, Family::OrbitalDmsV2, 0xff0a),
            (0x1915, 0x080b, Family::OrbitalDmsV2, 0xff0a),
            (0x1915, 0x0747, Family::OrbitalDmsV1, 0xff0a),
            (0x1915, 0x0746, Family::OrbitalDmsV1, 0xff0a),
            (0x045e, 0x0823, Family::MicrosoftClassic, 0x000c),
            (0x045e, 0x082a, Family::MicrosoftPro, 0xff07),
        ];
        for &(vendor, product, family, usage) in cases {
            let model = crate::peripheral::find(vendor, product).expect("registered model");
            assert_eq!(model.usage_page, Some(usage), "{vendor:04x}:{product:04x}");
            match model.protocol {
                Protocol::OpenMouse(params) => assert_eq!(params.family, family, "{vendor:04x}:{product:04x}"),
                _ => panic!("{vendor:04x}:{product:04x} is not an OpenMouse model"),
            }
        }
        // The 4K receiver is not one of the wired product ids: its driver takes the receiver path.
        let receiver = crate::peripheral::find(0x3434, 0xd038).unwrap();
        assert_eq!(receiver.product_ids, &[0xd038]);
        let placeholder = crate::peripheral::find(0x3879, 0x0806).expect("WALLHACK K-001 placeholder");
        let mut driver = crate::peripheral::task::driver(placeholder);
        let hid = crate::peripheral::fake::FakeHid::new(|_| Vec::new());
        let mut io = Io::new(Box::new(hid), driver.commands(), true);
        assert!(driver.read(&mut io).unwrap().problem.is_some(), "unimplemented models are read-only");
    }

    #[test]
    fn read_only_openmouse_families_forbid_changes() {
        for (vendor, product) in [(0x3367, 0x1962), (0x31e3, 0x1100)] {
            let model = crate::peripheral::find(vendor, product).expect("read-only model");
            let mut driver = crate::peripheral::task::driver(model);
            let hid = crate::peripheral::fake::FakeHid::new(|_| Vec::new());
            {
                let mut fake = hid.0.lock().unwrap();
                if vendor == 0x3367 {
                    // Endgame: accept the numbered request and answer at once.
                    fake.numbered = Some((Box::new(|_: &[u8]| true), Box::new(|_: u8| None)));
                    fake.pending.push_back(vec![0u8; 17]);
                } else {
                    // Wooting: a ready feature answer.
                    fake.on_feature = Some(Box::new(|_: &[u8]| {
                        let mut reply = vec![0u8; 8];
                        reply[2] = 0x01;
                        reply[3] = 0x88;
                        reply
                    }));
                }
            }
            let mut io = Io::new(Box::new(hid), driver.commands(), true);
            driver.read(&mut io).unwrap();
            assert!(!io.changes_allowed(), "{vendor:04x}:{product:04x}");
        }
    }

    #[test]
    fn openmouse_codecs_hold_for_every_value() {
        // CompX DPI: every supported value round-trips, and every decodable stage is a valid DPI.
        for dpi in (50u16..=42_000).step_by(50) {
            if let Some(encoded) = compx_encode_dpi(dpi) {
                assert_eq!(compx_decode_dpi(&encoded), Some(dpi), "{dpi} -> {encoded:?}");
            }
        }
        for low in 0..=u8::MAX {
            for flags in 0..=u8::MAX {
                let checksum = 0x55u8.wrapping_sub(low.wrapping_add(low).wrapping_add(flags));
                let stage = [low, low, flags, checksum];
                let decoded = compx_decode_dpi(&stage);
                if let Some(dpi) = decoded {
                    assert!(dpi >= 50 && dpi.is_multiple_of(50), "{dpi} from {stage:02x?}");
                    if let Some(encoded) = compx_encode_dpi(dpi) {
                        assert_eq!(compx_decode_dpi(&encoded), Some(dpi), "{dpi} -> {encoded:?}");
                    }
                }
            }
        }
        for code in 0..=u8::MAX {
            if let Some(hz) = compx_decode_polling(code) {
                assert_eq!(compx_encode_polling(hz), Some(code), "{hz} Hz");
            }
        }
        for hz in 0..=u16::MAX {
            if let Some(code) = compx_encode_polling(hz) {
                assert_eq!(compx_decode_polling(code), Some(hz), "{hz} Hz");
            }
        }
        // Zaunkoenig: every configuration word the M3K or M2K can report encodes back to itself.
        for p in [ZAUN_M3K, ZAUN_M2K] {
            for word in 0..=u16::MAX {
                let Ok(config) = zaun_decode(word, p) else { continue };
                assert!(config.dpi >= p.dpi_step && config.dpi <= p.dpi_max);
                assert!((1..=3).contains(&config.lift_off_mm));
                let settings = zaun_settings(config, p);
                assert!(settings.polling_hz.is_some());
                if let Ok(encoded) = zaun_encode(config, p) {
                    assert_eq!(encoded, word, "{word:#06x} -> {config:?}");
                    assert_eq!(zaun_decode(encoded, p).unwrap(), config);
                }
            }
        }
        // Finalmouse's battery curve never goes back on the scale.
        let mut previous = 0;
        for millivolts in 0..=u16::MAX {
            let percent = finalmouse_battery_percent(millivolts);
            assert!(percent <= 100 && percent >= previous, "{millivolts} mV: {percent} < {previous}");
            previous = percent;
        }
    }
}
