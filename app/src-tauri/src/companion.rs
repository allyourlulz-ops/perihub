//! OpenMouse Bridge's companion engine inside PeriHub: watches the focused app and running
//! processes, resolves per-app and game profiles, applies stored mouse settings through the
//! safe offline-control journal, and restores them when the profile ends or PeriHub quits.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use perihub_core::Error;
use perihub_core::companion::{
    ApplicationProfile, AutomationIo, Baseline, DeviceIdentity, NativeAutomation, ProfileSettings, Readback,
};
use perihub_core::games;
use perihub_core::peripheral::Settings;
use tauri::{AppHandle, Manager as _};

use crate::AppState;

static AUTOMATION: OnceLock<Mutex<NativeAutomation>> = OnceLock::new();
static ACTIVE: OnceLock<Mutex<Option<ApplicationProfile>>> = OnceLock::new();

fn automation() -> &'static Mutex<NativeAutomation> {
    AUTOMATION.get_or_init(|| Mutex::new(NativeAutomation::default()))
}

fn active_slot() -> &'static Mutex<Option<ApplicationProfile>> {
    ACTIVE.get_or_init(|| Mutex::new(None))
}

/// The profile applying right now, as the loopback API reports it.
pub fn active_profile() -> Option<ApplicationProfile> {
    active_slot().lock().ok().and_then(|slot| slot.clone())
}

struct ManagerIo {
    app: AppHandle,
}

impl ManagerIo {
    fn peripheral(
        &self,
        device_id: &str,
    ) -> Option<perihub_core::worker::Worker<perihub_core::peripheral::task::PeripheralTask>> {
        let state = self.app.state::<AppState>();
        state.manager.peripheral(device_id).ok()
    }

    fn apply_peripheral(
        &self,
        worker: &perihub_core::worker::Worker<perihub_core::peripheral::task::PeripheralTask>,
        dpi: Option<u32>,
        polling: Option<u32>,
    ) -> perihub_core::Result<()> {
        worker
            .call(move |p| {
                let info = p.info()?;
                let mut settings: Settings = info.settings.clone();
                if let Some(dpi) = dpi {
                    let dpi = u16::try_from(dpi).map_err(|_| Error::Invalid("DPI out of range".into()))?;
                    if let Some(first) = settings.dpi_levels.first_mut() {
                        *first = dpi;
                    } else {
                        settings.dpi_levels.push(dpi);
                    }
                }
                if let Some(hz) = polling {
                    settings.polling_hz =
                        Some(u16::try_from(hz).map_err(|_| Error::Invalid("polling rate out of range".into()))?);
                }
                if settings == info.settings {
                    return Ok(());
                }
                p.change(&settings, false, None)?;
                p.keep_changes();
                Ok(())
            })
            .map_err(|e| Error::Protocol(format!("device change failed: {e}")))
    }
}

impl AutomationIo for ManagerIo {
    fn read(&mut self, device_id: &str) -> perihub_core::Result<Baseline> {
        if let Some(worker) = self.peripheral(device_id) {
            let info = worker.call(|p| p.info())?;
            let polling = info.settings.polling_hz.map(u32::from);
            let dpi = info.settings.dpi_levels.first().copied().map(u32::from);
            return Ok(Baseline { identity: DeviceIdentity::of_profile(device_id), dpi, polling_rate_hz: polling });
        }
        let manager = self.app.state::<AppState>().manager.clone();
        let mouse = manager.mouse().map_err(|_| Error::NotConnected)?;
        let state = mouse.call(|m| m.state()).map_err(|e| Error::Protocol(e.to_string()))?;
        Ok(Baseline {
            identity: DeviceIdentity::of_profile(device_id),
            dpi: Some(u32::from(state.current_dpi)),
            // A Logitech onboard profile holds its polling rate, but the driver changes it only
            // by saving the profile; the automatic journal leaves that field alone.
            polling_rate_hz: None,
        })
    }

    fn write(&mut self, device_id: &str, _baseline: &Baseline, settings: &ProfileSettings) -> perihub_core::Result<()> {
        if let Some(worker) = self.peripheral(device_id) {
            return self.apply_peripheral(&worker, settings.dpi, settings.polling_rate_hz);
        }
        let manager = self.app.state::<AppState>().manager.clone();
        let mouse = manager.mouse().map_err(|_| Error::NotConnected)?;
        if let Some(dpi) = settings.dpi {
            let dpi = u16::try_from(dpi).map_err(|_| Error::Invalid("DPI out of range".into()))?;
            mouse.call(move |m| m.preview_dpi(dpi)).map_err(|e| Error::Protocol(e.to_string()))?;
        }
        Ok(())
    }

    fn current(&mut self, device_id: &str) -> perihub_core::Result<Option<Readback>> {
        if let Some(worker) = self.peripheral(device_id) {
            let info = worker.call(|p| p.info())?;
            return Ok(Some((
                info.settings.dpi_levels.first().copied().map(u32::from),
                info.settings.polling_hz.map(u32::from),
            )));
        }
        let manager = self.app.state::<AppState>().manager.clone();
        let mouse = manager.mouse().map_err(|_| Error::NotConnected)?;
        let state = mouse.call(|m| m.state()).map_err(|e| Error::Protocol(e.to_string()))?;
        Ok(Some((Some(u32::from(state.current_dpi)), None)))
    }
}

/// Starts the background profile engine (once).
pub fn start(app: AppHandle) {
    let spawned = std::thread::Builder::new().name("perihub-companion".into()).spawn(move || {
        let mut last_profile: Option<ApplicationProfile> = None;
        let mut last_controlled: Option<ApplicationProfile> = None;
        loop {
            std::thread::sleep(Duration::from_millis(1000));
            let state = app.state::<AppState>();
            let companion = state.config.lock().unwrap().companion.clone();
            let focused = state.profiles.focused();
            let running = if companion.game_detection
                && (!companion.profiles.is_empty()
                    || !companion.games.is_empty()
                    || !companion.custom_games.is_empty()
                    || !companion.local_applications.is_empty())
            {
                games::running_processes()
            } else {
                Vec::new()
            };
            let active = companion.active_profile(focused.as_deref(), &running).cloned();
            if let Ok(mut slot) = active_slot().lock() {
                *slot = active.clone();
            }
            let changed = active != last_profile;
            if changed {
                if let Some(profile) = &active
                    && !profile.application.name.is_empty()
                    && companion.offline_control
                {
                    crate::overlay::show(&app, "PeriHub profile", &profile.application.name);
                }
                last_profile = active.clone();
            }
            let desired = if companion.offline_control { active } else { None };
            if desired != last_controlled {
                let mut io = ManagerIo { app: app.clone() };
                let mut journal = automation().lock().unwrap_or_else(|p| p.into_inner());
                if let Err(error) = journal.reconcile(desired.as_ref(), &mut io) {
                    log::warn!("companion profile: {error}");
                }
                last_controlled = desired;
            }
        }
    });
    if let Err(error) = spawned {
        log::warn!("cannot start the companion profile engine: {error}");
    }
}

/// Restores the baseline before PeriHub quits.
pub fn shutdown(app: &AppHandle) {
    let mut io = ManagerIo { app: app.clone() };
    let mut journal = automation().lock().unwrap_or_else(|p| p.into_inner());
    if let Err(error) = journal.reconcile(None, &mut io) {
        log::warn!("companion profile restore on exit: {error}");
    }
}

/// Applies one native DPI/polling change asked for over the loopback API, without the profile
/// journal (the caller is the panel controlling the mouse itself).
pub fn apply_manual(app: &AppHandle, brand: &str, dpi: Option<u32>, polling: Option<u32>) -> Result<(), String> {
    let state = app.state::<AppState>();
    let brand = brand.trim();
    let peripherals = state.manager.status().peripherals;
    if let Some(info) =
        peripherals.iter().find(|info| !brand.is_empty() && info.brand.eq_ignore_ascii_case(brand)).cloned()
        && let Ok(worker) = state.manager.peripheral(&info.key)
    {
        let io = ManagerIo { app: app.clone() };
        io.apply_peripheral(&worker, dpi, polling).map_err(|e| e.to_string())?;
        return Ok(());
    }
    if brand.is_empty() || brand.eq_ignore_ascii_case("Logitech") {
        let mut io = ManagerIo { app: app.clone() };
        let baseline = io.read("manual").map_err(|e| e.to_string())?;
        io.write("manual", &baseline, &ProfileSettings { dpi, polling_rate_hz: polling, snapshot: None })
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    Err(format!("no connected mouse of brand {brand}"))
}
