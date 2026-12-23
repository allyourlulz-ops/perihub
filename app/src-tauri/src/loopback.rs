//! OpenMouse Bridge's local loopback HTTP API, folded into PeriHub: bound only to
//! `127.0.0.1:17846`, with a loopback Host check and an explicit browser Origin allowlist.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use perihub_core::battery;
use perihub_core::companion::{API_PORT, GameConfig, LocalApplication};
use perihub_core::games;
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager as _};

use crate::AppState;

const MAX_BODY: usize = 1024 * 1024;
const HANDSHAKE_LEASE: Duration = Duration::from_secs(20);

static STARTED: AtomicBool = AtomicBool::new(false);
static HANDSHAKE: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn handshake_slot() -> &'static Mutex<Option<Instant>> {
    HANDSHAKE.get_or_init(|| Mutex::new(None))
}

/// Starts the loopback API server (once), when enabled in the companion settings.
pub fn start(app: AppHandle) {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let enabled = app.state::<AppState>().config.lock().unwrap().companion.api_enabled;
    if !enabled {
        STARTED.store(false, Ordering::SeqCst);
        return;
    }
    let spawned = std::thread::Builder::new().name("perihub-loopback".into()).spawn(move || {
        let listener = match TcpListener::bind(("127.0.0.1", API_PORT)) {
            Ok(listener) => listener,
            Err(error) => {
                log::warn!("loopback API could not listen on 127.0.0.1:{API_PORT}: {error}");
                STARTED.store(false, Ordering::SeqCst);
                return;
            }
        };
        log::info!("loopback API listening on http://127.0.0.1:{API_PORT}");
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let app = app.clone();
            let _ = std::thread::Builder::new().name("perihub-loopback-request".into()).spawn(move || {
                if let Err(error) = handle(&app, stream) {
                    log::debug!("loopback request: {error}");
                }
            });
        }
    });
    if let Err(error) = spawned {
        log::warn!("cannot start the loopback API: {error}");
        STARTED.store(false, Ordering::SeqCst);
    }
}

struct Request {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

struct Response {
    status: u16,
    body: Vec<u8>,
    content_type: &'static str,
}

impl Response {
    fn json(status: u16, value: impl Into<Value>) -> Self {
        Self { status, body: serde_json::to_vec(&value.into()).unwrap_or_else(|_| b"{}".to_vec()), content_type: "application/json" }
    }
    fn ok(value: impl Into<Value>) -> Self {
        Self::json(200, value)
    }
    fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(status, json!({"error": message.into()}))
    }
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let target = parts.next().unwrap_or("/").to_owned();
    let path = target.split_once('?').map_or(target.as_str(), |(p, _)| p);
    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
        if headers.len() > 128 {
            break;
        }
    }
    let length = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if length > MAX_BODY {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "body too large"));
    }
    let mut body = vec![0u8; length];
    if length > 0 {
        reader.read_exact(&mut body)?;
    }
    Ok(Request { method, path: path.to_owned(), headers, body })
}

fn loopback_authority(host: &str) -> bool {
    let (name, port) = host.rsplit_once(':').map_or((host, None), |(n, p)| (n, Some(p)));
    let name = name.trim_start_matches('[').trim_end_matches(']');
    if !matches!(name, "localhost" | "127.0.0.1" | "::1") {
        return false;
    }
    match port {
        None => true,
        Some("") => false,
        Some(port) => port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p != 0),
    }
}

fn percent_decode(value: &str) -> String {
    let mut out = Vec::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(byte) = hex {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn allowed_origin(app: &AppHandle, origin: &str) -> bool {
    if origin == "null" {
        return false;
    }
    app.state::<AppState>()
        .config
        .lock()
        .map(|config| config.companion.allowed_origins.iter().any(|o| o == origin))
        .unwrap_or(false)
}

fn write_response(stream: &mut TcpStream, response: Response, origin: Option<&str>) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        _ => "Internal Server Error",
    };
    let mut head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nAccess-Control-Allow-Private-Network: true\r\n",
        response.status,
        response.content_type,
        response.body.len()
    );
    if let Some(origin) = origin {
        head.push_str(&format!("Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\nAccess-Control-Allow-Methods: GET, PUT, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nAccess-Control-Max-Age: 3600\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

fn handle(app: &AppHandle, mut stream: TcpStream) -> std::io::Result<()> {
    let request = read_request(&mut stream)?;
    let origin = request.headers.get("origin").cloned();
    if request
        .headers
        .get("host")
        .is_none_or(|host| !loopback_authority(host))
    {
        let response = Response::error(403, "loopback Host required");
        return write_response(&mut stream, response, None);
    }
    if let Some(origin) = &origin {
        if !allowed_origin(app, origin) {
            let response = Response::error(403, "origin not allowed");
            return write_response(&mut stream, response, None);
        }
    }
    let cors_origin = origin.as_deref();
    if request.method == "OPTIONS" {
        return write_response(&mut stream, Response { status: 204, body: Vec::new(), content_type: "text/plain" }, cors_origin);
    }
    let response = route(app, &request);
    write_response(&mut stream, response, cors_origin)
}

fn json_body<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|error| Response::error(400, format!("invalid JSON: {error}")))
}

fn save_companion(
    app: &AppHandle,
    change: impl FnOnce(&mut perihub_core::companion::CompanionConfig) -> Result<(), String>,
) -> Result<(), Response> {
    let state = app.state::<AppState>();
    let mut config = state.config.lock().map_err(|_| Response::error(500, "settings unavailable"))?;
    change(&mut config.companion).map_err(|e| Response::error(400, e))?;
    config.companion.normalize();
    config.save().map_err(|e| Response::error(500, e.to_string()))?;
    Ok(())
}

fn valid_game(game: &GameConfig) -> Result<(), String> {
    if game.name.trim().is_empty() || game.name.chars().count() > 80 {
        return Err("a game needs a name of at most 80 characters".into());
    }
    if game.executables.is_empty() || game.executables.len() > 32 {
        return Err("a game needs between 1 and 32 executables".into());
    }
    if game.executables.iter().any(|e| e.trim().is_empty() || e.chars().count() > 255) {
        return Err("an executable name must be 1 to 255 characters".into());
    }
    Ok(())
}

fn valid_local(app: &LocalApplication) -> Result<(), String> {
    if app.id.trim().is_empty() || !app.id.starts_with("local:") || app.id.chars().count() > 128 {
        return Err("a local target needs a local: id".into());
    }
    if app.name.trim().is_empty() || app.name.chars().count() > 80 {
        return Err("a local target needs a name of at most 80 characters".into());
    }
    if app.executable.trim().is_empty() || app.executable.chars().count() > 255 {
        return Err("a local target needs an executable name".into());
    }
    if app.path.chars().count() > 1024 {
        return Err("a local target path is too long".into());
    }
    Ok(())
}

fn route(app: &AppHandle, request: &Request) -> Response {
    let state = app.state::<AppState>();
    let method = request.method.as_str();
    match (method, request.path.as_str()) {
        ("GET", "/v1/status") => {
            let config = state.config.lock().unwrap();
            let companion = config.companion.clone();
            let battery_threshold = config.battery.low_percent;
            let cooldown = config.battery.cooldown_minutes;
            let automatic_updates = config.check_updates;
            drop(config);
            let focused = state.profiles.focused();
            let running = if companion.game_detection { games::running_processes() } else { Vec::new() };
            let executables: Vec<String> = running.iter().map(|p| p.executable.to_ascii_lowercase()).collect();
            let active_games: Vec<String> = companion
                .tracked_games()
                .into_iter()
                .filter(|game| {
                    game.executables
                        .iter()
                        .any(|exe| executables.contains(&exe.to_ascii_lowercase()))
                })
                .map(|game| game.name)
                .collect();
            let battery_entries: Vec<Value> = battery::entries()
                .into_iter()
                .map(|entry| {
                    json!({
                        "deviceId": entry.id,
                        "name": entry.name,
                        "percent": entry.percent,
                        "charging": entry.charging,
                        "full": entry.full,
                        "line": entry.line(),
                    })
                })
                .collect();
            let connected = handshake_slot()
                .lock()
                .ok()
                .and_then(|slot| *slot)
                .is_some_and(|at| at.elapsed() < HANDSHAKE_LEASE);
            let devices: Vec<Value> = state
                .manager
                .status()
                .peripherals
                .iter()
                .map(|info| {
                    json!({
                        "key": info.key,
                        "brand": info.brand,
                        "model": info.model,
                        "battery": info.battery.map(|b| json!({"percent": b.level, "charging": b.charging})),
                    })
                })
                .collect();
            Response::ok(json!({
                "version": env!("CARGO_PKG_VERSION"),
                "platform": std::env::consts::OS,
                "activeGames": active_games,
                "activeProfile": crate::companion::active_profile(),
                "batteryThresholdPercent": battery_threshold,
                "alertCooldownMinutes": cooldown,
                "automaticUpdates": automatic_updates,
                "autostart": crate::autostart::is_enabled(app),
                "clientConnected": connected,
                "readOnly": perihub_core::writes::read_only(),
                "focusedApplication": focused,
                "battery": battery_entries,
                "devices": devices,
            }))
        }
        ("PUT", "/v1/handshake") => {
            if let Ok(mut slot) = handshake_slot().lock() {
                *slot = Some(Instant::now());
            }
            Response::ok(json!({"ok": true}))
        }
        ("GET", "/v1/games") => {
            let companion = state.config.lock().unwrap().companion.clone();
            let mut games = Vec::new();
            for game in &companion.games {
                games.push(json!({"name": game.name, "executables": game.executables, "source": "preset"}));
            }
            for game in &companion.custom_games {
                games.push(json!({"name": game.name, "executables": game.executables, "source": "custom"}));
            }
            for target in &companion.local_applications {
                games.push(json!({
                    "id": target.id,
                    "name": target.name,
                    "executable": target.executable,
                    "path": target.path,
                    "kind": target.kind,
                    "activation": target.effective_activation(),
                    "source": "local",
                }));
            }
            Response::ok(Value::Array(games))
        }
        ("GET", "/v1/custom-games") => {
            let games = state.config.lock().unwrap().companion.custom_games.clone();
            Response::ok(serde_json::to_value(games).unwrap_or(Value::Array(Vec::new())))
        }
        ("PUT", "/v1/custom-games") => {
            let games: Vec<GameConfig> = match json_body(&request.body) {
                Ok(games) => games,
                Err(response) => return response,
            };
            if games.len() > 200 {
                return Response::error(400, "too many custom games");
            }
            if let Err(error) = games.iter().try_for_each(valid_game) {
                return Response::error(400, error);
            }
            match save_companion(app, |companion| {
                companion.custom_games = games.clone();
                Ok(())
            }) {
                Ok(()) => Response::ok(serde_json::to_value(games).unwrap_or(Value::Array(Vec::new()))),
                Err(response) => response,
            }
        }
        ("GET", "/v1/local-applications") => {
            let apps = state.config.lock().unwrap().companion.local_applications.clone();
            Response::ok(serde_json::to_value(apps).unwrap_or(Value::Array(Vec::new())))
        }
        ("PUT", "/v1/local-applications") => {
            #[derive(Deserialize)]
            struct Payload {
                applications: Vec<LocalApplication>,
            }
            let value: Value = match serde_json::from_slice(&request.body) {
                Ok(value) => value,
                Err(error) => return Response::error(400, format!("invalid JSON: {error}")),
            };
            let apps: Vec<LocalApplication> = if value.is_array() {
                match serde_json::from_value(value) {
                    Ok(apps) => apps,
                    Err(error) => return Response::error(400, format!("invalid JSON: {error}")),
                }
            } else {
                match serde_json::from_value::<Payload>(value) {
                    Ok(payload) => payload.applications,
                    Err(error) => return Response::error(400, format!("invalid JSON: {error}")),
                }
            };
            if apps.len() > 256 {
                return Response::error(400, "too many local targets");
            }
            if let Err(error) = apps.iter().try_for_each(valid_local) {
                return Response::error(400, error);
            }
            let saved = apps.clone();
            match save_companion(app, |companion| {
                companion.local_applications = apps.clone();
                Ok(())
            }) {
                Ok(()) => Response::ok(json!({"ok": true, "applications": saved})),
                Err(response) => response,
            }
        }
        ("GET", "/v1/profiles") => {
            let profiles = state.config.lock().unwrap().companion.profiles.clone();
            Response::ok(serde_json::to_value(profiles).unwrap_or(Value::Array(Vec::new())))
        }
        ("PUT", "/v1/profiles") => {
            #[derive(Deserialize)]
            struct Payload {
                profiles: Vec<perihub_core::companion::ApplicationProfile>,
            }
            let payload: Payload = match json_body(&request.body) {
                Ok(payload) => payload,
                Err(response) => return response,
            };
            if payload.profiles.len() > 256 {
                return Response::error(400, "too many profiles");
            }
            if payload.profiles.iter().any(|p| p.device.id.trim().is_empty() || p.application_key().is_empty()) {
                return Response::error(400, "every profile needs a device and an application");
            }
            match save_companion(app, |companion| {
                companion.profiles = payload.profiles.clone();
                Ok(())
            }) {
                Ok(()) => Response::ok(json!({"ok": true})),
                Err(response) => response,
            }
        }
        ("GET", "/v1/default-profile") => {
            let profile = state.config.lock().unwrap().companion.default_profile.clone();
            Response::ok(serde_json::to_value(profile).unwrap_or(Value::Null))
        }
        ("PUT", "/v1/default-profile") => {
            let profile: perihub_core::companion::ApplicationProfile = match json_body(&request.body) {
                Ok(profile) => profile,
                Err(response) => return response,
            };
            if profile.device.id.trim().is_empty()
                || profile.device.name.trim().is_empty()
                || profile.application.name.trim().is_empty()
            {
                return Response::error(400, "the default profile needs a device and an application name");
            }
            match save_companion(app, |companion| {
                companion.default_profile = Some(profile);
                Ok(())
            }) {
                Ok(()) => Response::ok(json!({"ok": true})),
                Err(response) => response,
            }
        }
        ("DELETE", "/v1/default-profile") => match save_companion(app, |companion| {
            companion.default_profile = None;
            Ok(())
        }) {
            Ok(()) => Response::ok(json!({"ok": true})),
            Err(response) => response,
        },
        ("GET", "/v1/battery") => {
            let entries: Vec<Value> = battery::entries()
                .into_iter()
                .map(|entry| json!({"deviceId": entry.id, "name": entry.name, "percent": entry.percent, "charging": entry.charging, "full": entry.full}))
                .collect();
            Response::ok(Value::Array(entries))
        }
        ("PUT", "/v1/battery") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Reading {
                device_id: String,
                #[serde(default)]
                name: String,
                percent: u8,
                #[serde(default)]
                charging: bool,
                #[serde(default)]
                full: bool,
            }
            let reading: Reading = match json_body(&request.body) {
                Ok(reading) => reading,
                Err(response) => return response,
            };
            if reading.device_id.is_empty() || reading.device_id.len() > 256 {
                return Response::error(400, "invalid deviceId");
            }
            let name = if reading.name.is_empty() { reading.device_id.clone() } else { reading.name.chars().take(256).collect() };
            battery::report(&reading.device_id, &name, Some((reading.percent.min(100), reading.charging, reading.full)));
            Response::ok(json!({"ok": true}))
        }
        ("DELETE", path) if path.starts_with("/v1/battery/") => {
            let id = percent_decode(&path["/v1/battery/".len()..]);
            if id.is_empty() {
                return Response::error(400, "missing device id");
            }
            battery::forget(&id);
            Response::ok(json!({"ok": true}))
        }
        ("GET", "/v1/running-applications") | ("GET", "/v1/applications") => {
            let focused = state.profiles.focused();
            let running = games::running_processes();
            let mut apps = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for process in running {
                if !seen.insert((process.executable.to_ascii_lowercase(), process.path.clone())) {
                    continue;
                }
                let foreground = focused.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(&process.executable));
                apps.push(json!({"name": process.executable, "executable": process.executable, "path": process.path, "foreground": foreground}));
                if apps.len() >= 200 {
                    break;
                }
            }
            Response::ok(Value::Array(apps))
        }
        ("PUT", "/v1/autostart") => {
            #[derive(Deserialize)]
            struct Payload {
                enabled: bool,
            }
            let payload: Payload = match json_body(&request.body) {
                Ok(payload) => payload,
                Err(response) => return response,
            };
            match crate::autostart::set_enabled(app, payload.enabled) {
                Ok(()) => Response::ok(json!({"ok": true})),
                Err(error) => Response::error(500, format!("autostart: {error}")),
            }
        }
        ("PUT", "/v1/panel") => {
            crate::window::show(app, None);
            Response::ok(json!({"ok": true}))
        }
        ("PUT", "/v1/native/settings") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Payload {
                #[serde(default)]
                brand: String,
                #[serde(default)]
                dpi: Option<u32>,
                #[serde(default)]
                polling_rate_hz: Option<u32>,
            }
            let payload: Payload = match json_body(&request.body) {
                Ok(payload) => payload,
                Err(response) => return response,
            };
            match crate::companion::apply_manual(app, &payload.brand, payload.dpi, payload.polling_rate_hz) {
                Ok(()) => Response::ok(json!({"ok": true})),
                Err(error) => Response::error(400, error),
            }
        }
        ("GET", "/v1/logitech/devices") => {
            let status = state.manager.status();
            let devices: Vec<Value> = status
                .mouse
                .iter()
                .map(|mouse| json!({"name": mouse.model, "productId": mouse.product_id}))
                .collect();
            Response::ok(Value::Array(devices))
        }
        (_, path) => Response::error(404, format!("no endpoint {path}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_must_be_loopback() {
        assert!(loopback_authority("127.0.0.1:17846"));
        assert!(loopback_authority("localhost:17846"));
        assert!(loopback_authority("localhost"));
        assert!(loopback_authority("[::1]:17846"));
        assert!(!loopback_authority("example.com:17846"));
        assert!(!loopback_authority("127.0.0.1:0"));
        assert!(!loopback_authority("127.0.0.1:"));
    }

    #[test]
    fn percent_decoding_of_device_ids() {
        assert_eq!(percent_decode("mouse%3A1"), "mouse:1");
        assert_eq!(percent_decode("plain"), "plain");
    }
}
