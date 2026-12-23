//! OpenMouse Bridge's companion features folded into PeriHub: per-app and game device
//! profiles, tracked games and local applications, the safe offline-control journal, and
//! the loopback API's configuration.
//!
//! The journal logic and profile shapes follow OpenMouse Bridge (MIT, see
//! `THIRD-PARTY-NOTICES.md`), rewritten for PeriHub's error and settings types.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::games::{RunningProcess, matches_target, path_key};

/// Default port of the local loopback API on 127.0.0.1.
pub const API_PORT: u16 = 17846;
/// Origins OpenMouse uses by default, plus PeriHub's own local pages.
pub const OFFICIAL_ORIGINS: &[&str] = &[
    "https://control.openmouse.app",
    "https://dev.openmouse.app",
    "https://openmouse.app",
    "https://www.openmouse.app",
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameConfig {
    pub name: String,
    #[serde(default)]
    pub executables: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocalApplicationKind {
    Game,
    App,
}

impl Default for LocalApplicationKind {
    fn default() -> Self {
        Self::App
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocalApplicationActivation {
    Running,
    Focused,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalApplication {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub executable: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub kind: LocalApplicationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activation: Option<LocalApplicationActivation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_identifier: Option<String>,
}

impl LocalApplication {
    pub fn effective_activation(&self) -> LocalApplicationActivation {
        self.activation.unwrap_or(match self.kind {
            LocalApplicationKind::Game => LocalApplicationActivation::Running,
            LocalApplicationKind::App => LocalApplicationActivation::Focused,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileApplication {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub executable: String,
    #[serde(default)]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activation: Option<LocalApplicationActivation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_identifier: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileDevice {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSettings {
    #[serde(default)]
    pub dpi: Option<u32>,
    #[serde(default)]
    pub polling_rate_hz: Option<u32>,
    /// Other settings the control panel stores; kept and handed back untouched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationProfile {
    #[serde(default)]
    pub application: ProfileApplication,
    #[serde(default)]
    pub device: ProfileDevice,
    #[serde(default)]
    pub settings: ProfileSettings,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

impl ApplicationProfile {
    /// What the profile is for, as the matcher names it.
    pub fn application_key(&self) -> String {
        if let Some(id) = &self.application.local_id {
            return id.clone();
        }
        if !self.application.path.is_empty() {
            return path_key(&self.application.path);
        }
        [&self.application.path, &self.application.executable, &self.application.name]
            .into_iter()
            .find(|value| !value.is_empty())
            .map(|value| value.to_ascii_lowercase())
            .unwrap_or_default()
    }
}

/// The companion settings kept in `config.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CompanionConfig {
    /// Per-app and per-game profiles with stored mouse DPI and polling settings.
    pub profiles: Vec<ApplicationProfile>,
    pub default_profile: Option<ApplicationProfile>,
    /// Games the user added by hand.
    pub custom_games: Vec<GameConfig>,
    /// Games tracked for game detection and profiles.
    pub games: Vec<GameConfig>,
    pub local_applications: Vec<LocalApplication>,
    /// Host origins the loopback API accepts besides requests without an Origin header.
    pub allowed_origins: Vec<String>,
    /// Apply a matching profile's stored settings to a connected mouse, restoring the
    /// previous values when the profile ends or PeriHub quits.
    pub offline_control: bool,
    /// Look at running processes for game and local-app profiles.
    pub game_detection: bool,
    /// Serve the local HTTP API on 127.0.0.1:17846.
    pub api_enabled: bool,
}

impl Default for CompanionConfig {
    fn default() -> Self {
        Self {
            profiles: Vec::new(),
            default_profile: None,
            custom_games: Vec::new(),
            games: Vec::new(),
            local_applications: Vec::new(),
            allowed_origins: OFFICIAL_ORIGINS.iter().map(|s| (*s).to_owned()).collect(),
            offline_control: true,
            game_detection: true,
            api_enabled: true,
        }
    }
}

impl CompanionConfig {
    /// Tracked games: the catalog (when one is stored) plus custom games, without duplicates.
    pub fn tracked_games(&self) -> Vec<GameConfig> {
        let mut games = self.games.clone();
        for custom in &self.custom_games {
            if !games.iter().any(|game| game.name.eq_ignore_ascii_case(&custom.name)) {
                games.push(custom.clone());
            }
        }
        games
    }

    pub fn normalize(&mut self) {
        for profile in self.profiles.iter_mut().chain(self.default_profile.iter_mut()) {
            profile.application.name = profile.application.name.trim().to_owned();
            profile.application.executable = profile.application.executable.trim().to_owned();
            profile.application.path = profile.application.path.trim().to_owned();
            profile.device.id = profile.device.id.trim().to_owned();
            profile.device.name = profile.device.name.trim().to_owned();
        }
        self.profiles.retain(|p| !p.application_key().is_empty() && !p.device.id.is_empty());
        let mut seen = std::collections::HashSet::new();
        self.profiles.retain(|p| seen.insert((p.application_key(), p.device.id.clone())));
        if let Some(profile) = &self.default_profile
            && (profile.application_key().is_empty() || profile.device.id.is_empty())
        {
            self.default_profile = None;
        }
        for game in &mut self.games.iter_mut().chain(self.custom_games.iter_mut()) {
            game.name = game.name.trim().to_owned();
            game.executables.retain(|e| !e.trim().is_empty());
            game.executables.truncate(32);
        }
        self.games.retain(|g| !g.name.is_empty() && !g.executables.is_empty());
        self.custom_games.retain(|g| !g.name.is_empty() && !g.executables.is_empty());
        self.local_applications.truncate(256);
        for origin in OFFICIAL_ORIGINS {
            if !self.allowed_origins.iter().any(|o| o == origin) {
                self.allowed_origins.push((*origin).to_owned());
            }
        }
        self.allowed_origins.sort();
        self.allowed_origins.dedup();
    }

    /// The profile that applies right now: one for the focused app first, then one for a
    /// running game or running local target, else the default profile.
    pub fn active_profile<'a>(
        &'a self,
        focused: Option<&str>,
        running: &[RunningProcess],
    ) -> Option<&'a ApplicationProfile> {
        if let Some(focused) = focused {
            if let Some(profile) =
                self.profiles.iter().find(|p| p.enabled && profile_matches_focused(p, self, focused, running))
            {
                return Some(profile);
            }
        }
        if let Some(profile) = self.profiles.iter().find(|p| p.enabled && profile_matches_running(p, self, running)) {
            return Some(profile);
        }
        self.default_profile.as_ref().filter(|p| p.enabled)
    }
}

fn stem(value: &str) -> &str {
    value.rsplit(['/', '\\']).next().unwrap_or(value)
}

fn app_name_matches(application: &ProfileApplication, app: &str) -> bool {
    let app = app.trim().to_ascii_lowercase();
    if app.is_empty() {
        return false;
    }
    let exe = application.executable.to_ascii_lowercase();
    let exe_stem = exe.strip_suffix(".exe").unwrap_or(&exe).to_owned();
    let name = application.name.to_ascii_lowercase();
    let path_stem = application.path.rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
    let path_stem = path_stem.strip_suffix(".exe").unwrap_or(&path_stem).to_owned();
    app == exe || app == exe_stem || app == name || (!path_stem.is_empty() && app == path_stem)
}

fn local_target_matches_focused(target: &LocalApplication, focused: &str, running: &[RunningProcess]) -> bool {
    if target.effective_activation() != LocalApplicationActivation::Focused {
        return false;
    }
    let app = focused.trim().to_ascii_lowercase();
    let exe = target.executable.to_ascii_lowercase();
    let exe_stem = exe.strip_suffix(".exe").unwrap_or(&exe).to_owned();
    if app == exe || app == exe_stem || app == target.name.to_ascii_lowercase() {
        return true;
    }
    running.iter().any(|process| {
        process.executable.eq_ignore_ascii_case(focused)
            && matches_target(&target.path, &target.executable, &process.path, &process.executable)
    })
}

fn profile_matches_focused(
    profile: &ApplicationProfile,
    config: &CompanionConfig,
    focused: &str,
    running: &[RunningProcess],
) -> bool {
    if let Some(local_id) = &profile.application.local_id {
        return config
            .local_applications
            .iter()
            .find(|target| &target.id == local_id)
            .is_some_and(|target| local_target_matches_focused(target, focused, running));
    }
    if app_name_matches(&profile.application, focused) {
        return true;
    }
    let games = config.tracked_games();
    games.iter().any(|game| {
        profile_matches_game(profile, game) && game.executables.iter().any(|exe| exe.eq_ignore_ascii_case(focused))
    })
}

fn profile_matches_game(profile: &ApplicationProfile, game: &GameConfig) -> bool {
    let application = &profile.application;
    (application.path.is_empty()
        && application.executable.is_empty()
        && !application.name.is_empty()
        && application.name.eq_ignore_ascii_case(&game.name))
        || (!application.name.is_empty() && application.name.eq_ignore_ascii_case(&game.name))
        || (!application.executable.is_empty()
            && game.executables.iter().any(|exe| exe.eq_ignore_ascii_case(&application.executable)))
}

fn profile_matches_running(profile: &ApplicationProfile, config: &CompanionConfig, running: &[RunningProcess]) -> bool {
    if let Some(local_id) = &profile.application.local_id {
        return config.local_applications.iter().find(|target| &target.id == local_id).is_some_and(|target| {
            target.effective_activation() == LocalApplicationActivation::Running
                && !target.path.is_empty()
                && running
                    .iter()
                    .any(|process| matches_target(&target.path, &target.executable, &process.path, &process.executable))
        });
    }
    if profile.application.activation == Some(LocalApplicationActivation::Focused) {
        return false;
    }
    let application = &profile.application;
    let direct = running.iter().any(|process| {
        if !application.path.is_empty() {
            matches_target(&application.path, &application.executable, &process.path, &process.executable)
        } else if !application.executable.is_empty() {
            application.executable.eq_ignore_ascii_case(&process.executable)
        } else {
            !application.name.is_empty()
                && (application.name.eq_ignore_ascii_case(&process.executable)
                    || application.name.eq_ignore_ascii_case(stem(&process.path)))
        }
    });
    if direct {
        return true;
    }
    let games = config.tracked_games();
    games.iter().any(|game| {
        profile_matches_game(profile, game)
            && running
                .iter()
                .any(|process| game.executables.iter().any(|exe| exe.eq_ignore_ascii_case(&process.executable)))
    })
}

// ---- Safe offline control journal ----

/// A mouse as the native driver sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeviceIdentity {
    pub vendor_id: u16,
    pub product_id: u16,
    pub path: String,
    pub serial_number: String,
    pub interface: Option<i32>,
}

impl DeviceIdentity {
    /// A profile device id identifies its mouse by brand and serial or USB id.
    pub fn of_profile(device_id: &str) -> Self {
        Self {
            vendor_id: 0,
            product_id: 0,
            path: device_id.to_owned(),
            serial_number: device_id.to_owned(),
            interface: None,
        }
    }
}

/// Settings read from the mouse before a profile was applied, kept for putting them back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Baseline {
    pub identity: DeviceIdentity,
    /// `None` when the device cannot report it.
    pub dpi: Option<u32>,
    pub polling_rate_hz: Option<u32>,
}

pub type Readback = (Option<u32>, Option<u32>);

/// What the journal needs from a mouse: read the baseline, write settings, and optionally read
/// what the mouse is running now so a manual change is not overwritten on restore.
pub trait AutomationIo {
    fn read(&mut self, device_id: &str) -> Result<Baseline>;
    fn write(&mut self, device_id: &str, baseline: &Baseline, settings: &ProfileSettings) -> Result<()>;
    fn current(&mut self, _device_id: &str) -> Result<Option<Readback>> {
        Ok(None)
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct ManualIntent {
    pub dpi: u64,
    pub polling: u64,
}

impl ManualIntent {
    pub const fn new() -> Self {
        Self { dpi: 0, polling: 0 }
    }

    /// A manual change on a Zaunkoenig mouse ends automatic ownership of that field.
    pub fn invalidate(&mut self, brand: &str, dpi: bool, polling: bool) -> Result<()> {
        if brand.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}').eq_ignore_ascii_case("Zaunkoenig") {
            if dpi {
                self.dpi =
                    self.dpi.checked_add(1).ok_or_else(|| Error::Protocol("manual DPI ownership exhausted".into()))?;
            }
            if polling {
                self.polling = self
                    .polling
                    .checked_add(1)
                    .ok_or_else(|| Error::Protocol("manual polling ownership exhausted".into()))?;
            }
        }
        Ok(())
    }
}

struct Entry {
    baseline: Baseline,
    dpi: bool,
    polling: bool,
    applied: Readback,
    failed: bool,
    restore_after: Option<Instant>,
    restore_delay: Duration,
}

#[derive(Default)]
pub struct NativeAutomation {
    entries: HashMap<String, Entry>,
    attempted: Option<ApplicationProfile>,
    apply_deferred: bool,
    apply_error: Option<String>,
    observed_manual: ManualIntent,
}

impl NativeAutomation {
    pub fn entries_len(&self) -> usize {
        self.entries.len()
    }

    pub fn observe_manual_intent(&mut self, intent: &ManualIntent) {
        let dpi = intent.dpi != self.observed_manual.dpi;
        let polling = intent.polling != self.observed_manual.polling;
        if dpi || polling {
            let mut superseded = false;
            self.entries.retain(|id, entry| {
                if id.split_once(':').is_some_and(|(brand, _)| brand.eq_ignore_ascii_case("Zaunkoenig")) {
                    superseded |= (dpi && entry.dpi) || (polling && entry.polling);
                    entry.dpi &= !dpi;
                    entry.polling &= !polling;
                }
                entry.dpi || entry.polling
            });
            if superseded {
                self.apply_error =
                    Some("native automatic settings superseded by manual intent; untouched fields remain owned".into());
            }
        }
        self.observed_manual = *intent;
    }

    pub fn pending_restores_for(&self, desired: Option<&ApplicationProfile>) -> usize {
        self.entries
            .iter()
            .filter(|(id, entry)| entry.failed || desired.is_none_or(|profile| &profile.device.id != *id))
            .count()
    }

    pub fn reconcile(&mut self, desired: Option<&ApplicationProfile>, io: &mut impl AutomationIo) -> Result<()> {
        self.reconcile_at(desired, io, Instant::now())
    }

    pub fn reconcile_at(
        &mut self,
        desired: Option<&ApplicationProfile>,
        io: &mut impl AutomationIo,
        now: Instant,
    ) -> Result<()> {
        let mut errors = Vec::new();
        let mut removed: Vec<_> = self
            .entries
            .keys()
            .filter(|id| desired.is_none_or(|profile| &profile.device.id != *id) || self.entries[*id].failed)
            .cloned()
            .collect();
        removed.sort();
        for id in removed {
            let entry = self.entries.get_mut(&id).expect("entry exists");
            entry.failed = true;
            if entry.restore_after.is_some_and(|deadline| now < deadline) {
                errors.push(format!("{id}: native restoration pending; retry delayed, original baseline retained"));
                continue;
            }
            let result = (|| -> Result<()> {
                if let Some((dpi, polling_rate_hz)) = io.current(&id)? {
                    entry.dpi &= dpi.is_some() && dpi == entry.applied.0;
                    entry.polling &= polling_rate_hz.is_some() && polling_rate_hz == entry.applied.1;
                }
                let settings = ProfileSettings {
                    dpi: entry.baseline.dpi.filter(|_| entry.dpi),
                    polling_rate_hz: entry.baseline.polling_rate_hz.filter(|_| entry.polling),
                    snapshot: None,
                };
                io.write(&id, &entry.baseline, &settings)
            })();
            match result {
                Ok(()) => {
                    self.entries.remove(&id);
                }
                Err(error) => {
                    entry.restore_after = Some(now + entry.restore_delay);
                    entry.restore_delay = entry.restore_delay.saturating_mul(2).min(Duration::from_secs(60));
                    errors.push(format!("{id}: native restoration pending: {error}"));
                }
            }
        }
        let needs_apply = desired != self.attempted.as_ref() || self.apply_deferred;
        let blocked = needs_apply
            && desired.is_some_and(|profile| match self.entries.get(&profile.device.id) {
                Some(entry) => entry.failed,
                None => self.entries.len() >= 64,
            });
        if blocked {
            self.apply_deferred = true;
            self.apply_error = Some("native apply deferred until restoration completes".into());
        } else if needs_apply {
            self.apply_deferred = false;
            self.attempted = desired.cloned();
            self.apply_error = None;
            if let Some(profile) = desired
                && let Err(error) = self.apply(profile, io)
            {
                self.apply_error = Some(format!("{}: {error}", profile.device.id));
            }
        }
        if let Some(error) = &self.apply_error {
            errors.push(error.clone());
        }
        if errors.is_empty() { Ok(()) } else { Err(Error::Protocol(errors.join("; "))) }
    }

    fn apply(&mut self, profile: &ApplicationProfile, io: &mut impl AutomationIo) -> Result<()> {
        let id = &profile.device.id;
        if self.entries.get(id).is_some_and(|entry| entry.failed) {
            return Err(Error::Protocol("previous native restoration must finish before another write".into()));
        }
        if profile.settings.dpi.is_none()
            && profile.settings.polling_rate_hz.is_none()
            && !self.entries.contains_key(id)
        {
            return Ok(());
        }
        if let Some(entry) = self.entries.get_mut(id) {
            let acquire_dpi = profile.settings.dpi.is_some() && !entry.dpi;
            let acquire_polling = profile.settings.polling_rate_hz.is_some() && !entry.polling;
            if acquire_dpi || acquire_polling {
                let fresh = io.read(id)?;
                if fresh.identity != entry.baseline.identity || fresh.dpi == Some(0) || fresh.polling_rate_hz == Some(0)
                {
                    return Err(Error::Protocol(
                        "fresh native baseline identity/readback is missing or changed".into(),
                    ));
                }
                if acquire_dpi {
                    entry.baseline.dpi = fresh.dpi;
                }
                if acquire_polling {
                    entry.baseline.polling_rate_hz = fresh.polling_rate_hz;
                }
            }
        }
        if !self.entries.contains_key(id) {
            if self.entries.len() >= 64 {
                return Err(Error::Protocol(
                    "native restoration journal is full; refusing another hardware change".into(),
                ));
            }
            let baseline = io.read(id)?;
            if baseline.dpi == Some(0)
                || baseline.polling_rate_hz == Some(0)
                || baseline.identity.path.is_empty()
                || baseline.identity.path.len() > 2048
                || baseline.identity.serial_number.is_empty()
                || baseline.identity.serial_number.len() > 256
            {
                return Err(Error::Protocol(
                    "unsupported or invalid acknowledged native baseline identity/readback".into(),
                ));
            }
            if self.entries.values().any(|entry| entry.baseline.identity == baseline.identity) {
                return Err(Error::Protocol(
                    "resolved native device is already owned by another profile device identity".into(),
                ));
            }
            self.entries.insert(
                id.clone(),
                Entry {
                    baseline,
                    dpi: false,
                    polling: false,
                    applied: (None, None),
                    failed: false,
                    restore_after: None,
                    restore_delay: Duration::from_secs(1),
                },
            );
        }
        let entry = self.entries.get_mut(id).expect("entry exists");
        entry.dpi |= profile.settings.dpi.is_some();
        entry.polling |= profile.settings.polling_rate_hz.is_some();
        let settings = ProfileSettings {
            dpi: profile.settings.dpi.or_else(|| entry.baseline.dpi.filter(|_| entry.dpi)),
            polling_rate_hz: profile
                .settings
                .polling_rate_hz
                .or_else(|| entry.baseline.polling_rate_hz.filter(|_| entry.polling)),
            snapshot: None,
        };
        // Recorded before the write, so a write that fails part-way still restores whichever value did land.
        entry.applied = (settings.dpi, settings.polling_rate_hz);
        entry.failed = true;
        io.write(id, &entry.baseline, &settings)?;
        entry.failed = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeIo {
        baseline: Option<Baseline>,
        writes: Vec<(String, ProfileSettings)>,
        current: Option<Readback>,
        fail_writes: bool,
    }

    impl AutomationIo for FakeIo {
        fn read(&mut self, device_id: &str) -> Result<Baseline> {
            Ok(self.baseline.clone().unwrap_or_else(|| Baseline {
                identity: DeviceIdentity::of_profile(device_id),
                dpi: Some(800),
                polling_rate_hz: Some(1000),
            }))
        }

        fn write(&mut self, device_id: &str, _baseline: &Baseline, settings: &ProfileSettings) -> Result<()> {
            if self.fail_writes {
                return Err(Error::Timeout);
            }
            self.writes.push((device_id.to_owned(), settings.clone()));
            self.current = (settings.dpi, settings.polling_rate_hz).into();
            Ok(())
        }

        fn current(&mut self, _device_id: &str) -> Result<Option<Readback>> {
            Ok(self.current)
        }
    }

    fn profile(dpi: Option<u32>, polling: Option<u32>) -> ApplicationProfile {
        ApplicationProfile {
            application: ProfileApplication {
                name: "Game".into(),
                executable: "game.exe".into(),
                ..Default::default()
            },
            device: ProfileDevice { id: "Logitech:1".into(), name: "Mouse".into() },
            settings: ProfileSettings { dpi, polling_rate_hz: polling, snapshot: None },
            enabled: true,
        }
    }

    #[test]
    fn a_profile_is_applied_and_its_baseline_restored_when_it_ends() {
        let mut automation = NativeAutomation::default();
        let mut io = FakeIo::default();
        let p = profile(Some(1600), Some(2000));
        automation.reconcile(Some(&p), &mut io).unwrap();
        assert_eq!(io.writes.len(), 1);
        assert_eq!(io.writes[0].1.dpi, Some(1600));
        automation.reconcile(None, &mut io).unwrap();
        assert_eq!(io.writes.len(), 2);
        assert_eq!(io.writes[1].1.dpi, Some(800));
        assert_eq!(io.writes[1].1.polling_rate_hz, Some(1000));
        assert_eq!(automation.entries_len(), 0);
    }

    #[test]
    fn a_manual_change_after_apply_is_left_alone_on_restore() {
        let mut automation = NativeAutomation::default();
        let mut io = FakeIo::default();
        let p = profile(Some(1600), Some(2000));
        automation.reconcile(Some(&p), &mut io).unwrap();
        // The user changed DPI by hand after the profile was applied.
        io.current = Some((Some(3200), Some(2000)));
        automation.reconcile(None, &mut io).unwrap();
        let last = &io.writes.last().unwrap().1;
        assert_eq!(last.dpi, Some(800), "baseline DPI restored");
        assert_eq!(last.polling_rate_hz, Some(1000));
    }

    #[test]
    fn a_failed_restore_keeps_the_baseline_and_blocks_new_writes_until_it_works() {
        let mut automation = NativeAutomation::default();
        let mut io = FakeIo::default();
        let start = Instant::now();
        let p = profile(Some(1600), None);
        automation.reconcile_at(Some(&p), &mut io, start).unwrap();
        io.fail_writes = true;
        assert!(automation.reconcile_at(None, &mut io, start).is_err());
        assert_eq!(automation.entries_len(), 1);
        assert_eq!(automation.pending_restores_for(None), 1);
        // Another profile is deferred while restoration is pending.
        let q = profile(Some(3200), None);
        let err = automation.reconcile_at(Some(&q), &mut io, start + Duration::from_secs(1)).unwrap_err();
        assert!(err.to_string().contains("restoration"));
        assert_eq!(io.writes.len(), 1, "no new write while restore is pending");
        io.fail_writes = false;
        automation.reconcile_at(None, &mut io, start + Duration::from_secs(2)).unwrap();
        assert_eq!(automation.entries_len(), 0);
        assert_eq!(io.writes.last().unwrap().1.dpi, Some(800));
    }

    #[test]
    fn manual_intent_invalidates_only_zaunkoenig_fields() {
        let mut intent = ManualIntent::new();
        intent.invalidate("Logitech", true, true).unwrap();
        assert_eq!(intent, ManualIntent::new());
        intent.invalidate("Zaunkoenig", true, false).unwrap();
        assert_eq!(intent.dpi, 1);
        assert_eq!(intent.polling, 0);
    }

    #[test]
    fn profiles_pick_focused_apps_then_running_games_then_default() {
        let mut config = CompanionConfig::default();
        config.profiles.push(ApplicationProfile {
            application: ProfileApplication {
                name: "Editor".into(),
                executable: "editor".into(),
                ..Default::default()
            },
            device: ProfileDevice { id: "mouse:1".into(), name: "Mouse".into() },
            settings: ProfileSettings { dpi: Some(1600), ..Default::default() },
            enabled: true,
        });
        config.local_applications.push(LocalApplication {
            id: "local:game".into(),
            name: "My Game".into(),
            executable: "mygame.exe".into(),
            path: String::new(),
            kind: LocalApplicationKind::Game,
            ..Default::default()
        });
        config.default_profile = Some(profile(Some(800), Some(1000)));
        let running = vec![RunningProcess { executable: "editor".into(), path: "/usr/bin/editor".into() }];
        assert_eq!(config.active_profile(Some("editor"), &running).unwrap().settings.dpi, Some(1600));
        assert_eq!(
            config.active_profile(Some("other"), &running).unwrap().settings.dpi,
            Some(1600),
            "editor still running"
        );
        assert_eq!(config.active_profile(None, &[]).unwrap().settings.dpi, Some(800));
    }
}
