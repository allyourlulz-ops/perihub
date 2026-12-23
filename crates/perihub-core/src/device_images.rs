//! Device product pictures, as OpenMouse Bridge looks them up (MIT, see
//! `THIRD-PARTY-NOTICES.md`): Logitech's front renders come from OpenLogi's asset mirror
//! (<https://assets.openlogi.org>, MIT OR Apache-2.0), whose `index.json` maps model ids and
//! product ids to files with a SHA-256. Renders are downloaded at run time into
//! `<config dir>/device-images/`, checked against that SHA-256, and reused offline. Every other
//! device, and every failure, gets a generic mouse, keyboard, receiver or headset icon.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const DISABLE_ENV: &str = "PERIHUB_DEVICE_IMAGES";
pub const BASE_ENV: &str = "PERIHUB_DEVICE_IMAGES_BASE";
pub const DEFAULT_BASE: &str = "https://assets.openlogi.org";

const INDEX_NAME: &str = "index.json";
const KNOWN_NAME: &str = "devices.json";
pub const FRONT_RENDER_FILES: [&str; 2] = ["front_core.png", "front.png"];
pub const MAX_INDEX_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_RENDER_BYTES: usize = 4 * 1024 * 1024;
const INDEX_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GenericKind {
    #[default]
    Mouse,
    Keyboard,
    Receiver,
    Headset,
}

impl GenericKind {
    pub fn from_name(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
        if has(&["headset", "headphone", "earbud", "earphone"]) {
            Self::Headset
        } else if has(&["keyboard", "keypad", "numpad", " keys"]) {
            Self::Keyboard
        } else if has(&["receiver", "dongle", "unifying", "lightspeed", "bolt"]) {
            Self::Receiver
        } else {
            Self::Mouse
        }
    }
}

/// What PeriHub knows about a device to look its picture up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceModel {
    pub logitech: bool,
    pub kind: GenericKind,
    pub extended_model_id: Option<u8>,
    pub product_ids: Vec<u16>,
    pub name: Option<String>,
}

impl DeviceModel {
    /// A model from the device name (and brand when known).
    pub fn from_name(brand: &str, name: &str) -> Self {
        let logitech = brand.eq_ignore_ascii_case("Logitech") || name.to_ascii_lowercase().starts_with("logitech ");
        Self {
            logitech,
            kind: GenericKind::from_name(name),
            extended_model_id: None,
            product_ids: Vec::new(),
            name: Some(name.trim().to_owned()),
        }
    }

    pub fn with_product(mut self, vendor_id: u16, product_id: u16) -> Self {
        if vendor_id == 0x046d {
            self.logitech = true;
        }
        if product_id != 0 && !self.product_ids.contains(&product_id) {
            self.product_ids.insert(0, product_id);
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceImage {
    Render(PathBuf),
    Generic(GenericKind),
}

#[derive(Debug, Deserialize)]
pub struct Index {
    pub schema_version: u32,
    pub devices: BTreeMap<String, DeviceEntry>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DeviceEntry {
    #[serde(rename = "modelId")]
    pub model_id: String,
    #[serde(rename = "modelIds", default)]
    pub model_ids: Vec<String>,
    #[serde(rename = "displayName", default)]
    pub display_name: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    pub asset_path: String,
    #[serde(default)]
    pub files: Vec<FileEntry>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct FileEntry {
    pub name: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub bytes: u64,
}

impl DeviceEntry {
    fn model_id_candidates(&self) -> impl Iterator<Item = &str> + '_ {
        std::iter::once(self.model_id.as_str()).chain(
            self.model_ids
                .iter()
                .map(String::as_str)
                .filter(|id| !id.eq_ignore_ascii_case(&self.model_id)),
        )
    }

    pub fn front_render(&self) -> Option<&FileEntry> {
        FRONT_RENDER_FILES.iter().find_map(|name| self.files.iter().find(|file| file.name == *name))
    }

    pub fn generic_kind(&self) -> Option<GenericKind> {
        match self.kind.to_ascii_uppercase().as_str() {
            "MOUSE" | "TRACKBALL" | "TOUCHPAD" | "PRESENTER" => Some(GenericKind::Mouse),
            "KEYBOARD" | "NUMPAD" => Some(GenericKind::Keyboard),
            "HEADSET" | "HEADPHONES" => Some(GenericKind::Headset),
            "RECEIVER" | "DONGLE" => Some(GenericKind::Receiver),
            _ => None,
        }
    }
}

impl Index {
    pub fn parse(bytes: &[u8]) -> crate::Result<Self> {
        let index: Self = serde_json::from_slice(bytes)?;
        if index.schema_version != 1 {
            return Err(crate::Error::Protocol(format!(
                "unsupported device image index schema {}",
                index.schema_version
            )));
        }
        Ok(index)
    }

    fn find(&self, matches: impl Fn(&str) -> bool) -> Option<(&str, &DeviceEntry)> {
        self.devices
            .iter()
            .find(|(_, entry)| entry.model_id_candidates().any(&matches))
            .map(|(depot, entry)| (depot.as_str(), entry))
    }

    /// The depot for `model`, by `{ext:x}{pid:04x}`, then the bare PID as a suffix, then the
    /// display name.
    pub fn resolve(&self, model: &DeviceModel) -> Option<(&str, &DeviceEntry)> {
        let pids: Vec<u16> = model.product_ids.iter().copied().filter(|id| *id != 0).collect();
        if let Some(ext) = model.extended_model_id {
            for pid in &pids {
                let key = format!("{ext:x}{pid:04x}");
                if let Some(hit) = self.find(|id| id.eq_ignore_ascii_case(&key)) {
                    return Some(hit);
                }
            }
        }
        for pid in &pids {
            let suffix = format!("{pid:04x}");
            if let Some(hit) = self.find(|id| id.to_ascii_lowercase().ends_with(&suffix)) {
                return Some(hit);
            }
        }
        let name = display_name_of(model.name.as_deref().unwrap_or(""));
        if name.is_empty() {
            return None;
        }
        self.devices
            .iter()
            .find(|(_, entry)| entry.display_name.eq_ignore_ascii_case(name))
            .map(|(depot, entry)| (depot.as_str(), entry))
    }
}

fn display_name_of(name: &str) -> &str {
    let name = name.trim();
    for prefix in ["logitech ", "logi "] {
        if name.len() > prefix.len() && name[..prefix.len()].eq_ignore_ascii_case(prefix) {
            return name[prefix.len()..].trim();
        }
    }
    name
}

fn safe_relative(path: &str, allow_slash: bool) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.') || (allow_slash && b == b'/'))
        && path.split('/').all(|part| part != ".." && part != ".")
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderRef {
    pub url: String,
    pub file_name: String,
    pub sha256: Option<String>,
}

pub fn render_ref(base: &str, depot: &str, entry: &DeviceEntry) -> Option<RenderRef> {
    let file = entry.front_render()?;
    let asset_path = entry.asset_path.trim_start_matches('/');
    if !safe_relative(asset_path, true) || !safe_relative(depot, false) {
        return None;
    }
    let sha256 = is_sha256(&file.sha256).then(|| file.sha256.to_ascii_lowercase());
    let file_name = match &sha256 {
        Some(sha) => format!("{sha}.png"),
        None => format!("{depot}-{}", file.name),
    };
    let separator = if asset_path.ends_with('/') { "" } else { "/" };
    Some(RenderRef {
        url: format!("{}/{asset_path}{separator}{}", base.trim_end_matches('/'), file.name),
        file_name,
        sha256,
    })
}

/// How the cache reaches the network; tests pass fixtures.
pub trait Fetch {
    fn get(&self, url: &str, max_bytes: usize) -> crate::Result<Vec<u8>>;
}

/// The on-disk cache: `index.json`, `devices.json` (device id to resolved render) and renders
/// named by their SHA-256.
pub struct Cache {
    dir: PathBuf,
    base: String,
    downloads: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    Render(PathBuf),
    NoRender(Option<GenericKind>),
}

impl Cache {
    pub fn new(dir: PathBuf, base: String, downloads: bool) -> Self {
        Self { dir, base, downloads }
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join(INDEX_NAME)
    }

    fn renders(&self) -> PathBuf {
        self.dir.join("renders")
    }

    pub fn index(&self, fetch: &dyn Fetch) -> crate::Result<Index> {
        let path = self.index_path();
        let cached = fs::read(&path).ok();
        let fresh = fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_some_and(|age| age < INDEX_MAX_AGE);
        if let Some(bytes) = &cached
            && (fresh || !self.downloads)
            && let Ok(index) = Index::parse(bytes)
        {
            return Ok(index);
        }
        if self.downloads {
            let url = format!("{}/{INDEX_NAME}", self.base.trim_end_matches('/'));
            match fetch.get(&url, MAX_INDEX_BYTES).and_then(|bytes| {
                let index = Index::parse(&bytes)?;
                Ok((bytes, index))
            }) {
                Ok((bytes, index)) => {
                    self.write(&path, &bytes)?;
                    return Ok(index);
                }
                Err(error) => {
                    if let Some(index) = cached.as_deref().and_then(|bytes| Index::parse(bytes).ok()) {
                        log::debug!("using the cached device image index: {error}");
                        return Ok(index);
                    }
                    return Err(error);
                }
            }
        }
        Err(crate::Error::Protocol("no device image index is cached and downloads are off".into()))
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> crate::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension(format!("tmp{}", std::process::id()));
        fs::write(&temp, bytes)?;
        fs::rename(&temp, path)?;
        Ok(())
    }

    pub fn cached_render(&self, render: &RenderRef) -> Option<PathBuf> {
        let path = self.renders().join(&render.file_name);
        let bytes = fs::read(&path).ok()?;
        let valid = image_type(&bytes) == Some("image/png")
            && render.sha256.as_ref().is_none_or(|sha| sha256_hex(&bytes) == *sha);
        if valid {
            Some(path)
        } else {
            let _ = fs::remove_file(&path);
            None
        }
    }

    pub fn render(&self, render: &RenderRef, fetch: &dyn Fetch) -> crate::Result<PathBuf> {
        if let Some(path) = self.cached_render(render) {
            return Ok(path);
        }
        if !self.downloads {
            return Err(crate::Error::Protocol("device image downloads are off".into()));
        }
        let bytes = fetch.get(&render.url, MAX_RENDER_BYTES)?;
        if image_type(&bytes) != Some("image/png") {
            return Err(crate::Error::Protocol("the device image is not a PNG".into()));
        }
        if let Some(sha) = &render.sha256
            && sha256_hex(&bytes) != *sha
        {
            return Err(crate::Error::Protocol("the device image does not match its checksum".into()));
        }
        let path = self.renders().join(&render.file_name);
        self.write(&path, &bytes)?;
        Ok(path)
    }

    pub fn resolve(&self, model: &DeviceModel, fetch: &dyn Fetch) -> crate::Result<Resolved> {
        let index = self.index(fetch)?;
        let Some((depot, entry)) = index.resolve(model) else {
            return Ok(Resolved::NoRender(None));
        };
        let kind = entry.generic_kind();
        let Some(render) = render_ref(&self.base, depot, entry) else {
            return Ok(Resolved::NoRender(kind));
        };
        Ok(Resolved::Render(self.render(&render, fetch)?))
    }

    fn known_path(&self) -> PathBuf {
        self.dir.join(KNOWN_NAME)
    }

    pub fn known(&self) -> HashMap<String, String> {
        fs::read(self.known_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<KnownRenders>(&bytes).ok())
            .map(|known| known.devices)
            .unwrap_or_default()
    }

    pub fn remember(&self, device_id: &str, render: &Path) -> crate::Result<()> {
        let Some(name) = render.file_name().and_then(|name| name.to_str()) else { return Ok(()) };
        let mut devices = self.known();
        if devices.get(device_id).map(String::as_str) == Some(name) {
            return Ok(());
        }
        devices.insert(device_id.to_owned(), name.to_owned());
        let bytes = serde_json::to_vec_pretty(&KnownRenders { devices })?;
        self.write(&self.known_path(), &bytes)
    }

    pub fn remembered(&self, device_id: &str) -> Option<PathBuf> {
        let name = self.known().remove(device_id)?;
        if !safe_relative(&name, false) {
            return None;
        }
        let path = self.renders().join(&name);
        let bytes = fs::read(&path).ok()?;
        (image_type(&bytes) == Some("image/png")).then_some(path)
    }
}

#[derive(Default, Deserialize, Serialize)]
struct KnownRenders {
    devices: HashMap<String, String>,
}

pub fn downloads_enabled() -> bool {
    switch_on(std::env::var(DISABLE_ENV).ok().as_deref())
}

fn switch_on(value: Option<&str>) -> bool {
    value.is_none_or(|value| !matches!(value.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
}

pub fn base_url() -> String {
    std::env::var(BASE_ENV)
        .ok()
        .map(|base| base.trim().to_owned())
        .filter(|base| base.starts_with("https://") || base.starts_with("http://"))
        .unwrap_or_else(|| DEFAULT_BASE.to_owned())
}

pub fn cache_dir() -> PathBuf {
    crate::config::config_dir().join("device-images")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake-image";

    struct Fake {
        bytes: Vec<u8>,
        requests: std::cell::RefCell<Vec<String>>,
    }

    impl Fetch for Fake {
        fn get(&self, url: &str, max_bytes: usize) -> crate::Result<Vec<u8>> {
            self.requests.borrow_mut().push(url.to_owned());
            if self.bytes.len() > max_bytes {
                return Err(crate::Error::Protocol("too large".into()));
            }
            Ok(self.bytes.clone())
        }
    }

    #[test]
    fn resolves_a_logitech_picture_and_checks_its_checksum() {
        let dir = std::env::temp_dir().join(format!("perihub-images-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let sha = sha256_hex(PNG);
        let index = format!(
            r#"{{"schema_version":1,"devices":{{"g502":{{"modelId":"c08b","displayName":"G502 HERO","type":"MOUSE","asset_path":"depot/g502/","files":[{{"name":"front_core.png","sha256":"{sha}","bytes":{}}}]}}}}}}"#,
            PNG.len()
        );
        let fetch = Fake { bytes: index.into_bytes(), requests: Default::default() };
        let cache = Cache::new(dir.clone(), "https://example.test".into(), true);
        // First the index, then the render need different fixtures: write the index cache directly instead.
        let index_path = cache.index_path();
        fs::create_dir_all(&dir).unwrap();
        fs::write(&index_path, &fetch.bytes).unwrap();
        let render_fetch = Fake { bytes: PNG.to_vec(), requests: Default::default() };
        let model = DeviceModel::from_name("Logitech", "G502 HERO").with_product(0x046d, 0xc08b);
        let resolved = cache.resolve(&model, &render_fetch).unwrap();
        let Resolved::Render(path) = resolved else { panic!("expected a render") };
        assert!(path.exists());
        assert_eq!(sha256_hex(&fs::read(&path).unwrap()), sha);
        assert_eq!(render_fetch.requests.borrow().len(), 1);
        // Cached: a second lookup downloads nothing.
        let again = Fake { bytes: vec![], requests: Default::default() };
        assert!(matches!(cache.resolve(&model, &again).unwrap(), Resolved::Render(_)));
        assert!(again.requests.borrow().is_empty());
        // A wrong checksum is refused.
        let bad = Cache::new(dir.join("bad"), "https://example.test".into(), true);
        fs::create_dir_all(&dir.join("bad")).unwrap();
        fs::write(bad.index_path(), &fetch.bytes).unwrap();
        let wrong = Fake { bytes: b"\x89PNG\r\n\x1a\nwrong".to_vec(), requests: Default::default() };
        assert!(bad.resolve(&model, &wrong).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolves_other_devices_to_generic_kinds() {
        assert_eq!(GenericKind::from_name("Keychron K8 keyboard"), GenericKind::Keyboard);
        assert_eq!(GenericKind::from_name("LIGHTSPEED receiver"), GenericKind::Receiver);
        assert_eq!(GenericKind::from_name("Logitech G502 HERO"), GenericKind::Mouse);
    }
}
