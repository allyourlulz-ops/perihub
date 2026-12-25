//! Portable lighting files contain only named effects, never settings, device identifiers or profile rules.
use std::collections::{HashMap, HashSet};
use std::io::Read;

use perihub_core::config::{AppConfig, LightingPreset, LogitechPreset};
use perihub_core::effects::KeyboardLighting;
use perihub_core::hidpp::host::{Look, effect};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, FilePath};

use crate::AppState;

const FORMAT: &str = "perihub-lighting-presets";
const VERSION: u32 = 1;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_PRESETS: usize = 500;
const NAME_LIMIT: usize = 40;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LightingFile {
    format: String,
    version: u32,
    data: Batch,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "keyboard", content = "presets", rename_all = "lowercase", deny_unknown_fields)]
pub enum Batch {
    Apex(Vec<LightingPreset>),
    Logitech(Vec<LogitechPreset>),
}

fn check_look(look: &Look) -> Result<(), &'static str> {
    let mut zones = HashSet::new();
    if look.zones.is_empty() {
        return Err("no lighting zones");
    }
    for z in &look.zones {
        if !zones.insert(z.zone) {
            return Err("duplicate zone");
        }
        if !effect::ALL.contains(&z.effect) {
            return Err("unknown Logitech effect");
        }
        let color = matches!(z.effect, effect::FIXED | effect::BREATHING | effect::RIPPLE);
        if z.color.is_some() != color {
            return Err("missing or unexpected zone colour");
        }
        match z.effect {
            effect::BREATHING if !matches!(z.period_ms, Some(1000..=20000)) => {
                return Err("breathing period must be 1000–20000 ms");
            }
            effect::CYCLE | effect::WAVE if !matches!(z.period_ms, Some(1000..=30000)) => {
                return Err("cycle or wave period must be 1000–30000 ms");
            }
            effect::RIPPLE if z.period_ms.is_some_and(|ms| !(20..=500).contains(&ms)) => {
                return Err("ripple period must be 20–500 ms");
            }
            effect::OFF | effect::FIXED if z.period_ms.is_some() => {
                return Err("unexpected period for this effect");
            }
            _ => {}
        }
        if z.direction.is_some() != (z.effect == effect::WAVE) || z.direction.is_some_and(|d| d > 8) {
            return Err("invalid wave direction");
        }
    }
    let mut keys = HashSet::new();
    if look.keys.iter().any(|(key, _)| !keys.insert(*key)) {
        return Err("duplicate key");
    }
    if !keys.is_empty() && !look.zones.iter().any(|z| z.effect == effect::FIXED) {
        return Err("key colours require a fixed zone");
    }
    Ok(())
}

fn check_apex(lighting: &KeyboardLighting) -> Result<(), &'static str> {
    use KeyboardLighting::*;
    match lighting {
        Breathing { period_ms, .. } | ColorCycle { period_ms } | Wave { period_ms, .. }
            if !(500..=15000).contains(period_ms) =>
        {
            Err("period must be 500–15000 ms")
        }
        Reactive { fade_ms, .. } if !(100..=3000).contains(fade_ms) => Err("fade must be 100–3000 ms"),
        _ => Ok(()),
    }
}

fn check_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() || name.chars().any(char::is_control) || name.encode_utf16().count() > NAME_LIMIT {
        return Err("use a non-blank name of 1–40 characters without control characters");
    }
    Ok(())
}

impl Batch {
    fn validate(&self) -> Result<(), String> {
        fn validate_all<T>(items: &[T], check: impl Fn(&T) -> Result<(), &'static str>) -> Result<(), String> {
            if items.is_empty() {
                return Err("no lighting presets in this file".into());
            }
            if items.len() > MAX_PRESETS {
                return Err(format!("too many presets (at most {MAX_PRESETS})"));
            }
            for (i, item) in items.iter().enumerate() {
                check(item).map_err(|reason| format!("preset {}: {reason}", i + 1))?;
            }
            Ok(())
        }
        match self {
            Self::Apex(items) => validate_all(items, |p| check_name(&p.name).and_then(|_| check_apex(&p.lighting))),
            Self::Logitech(items) => validate_all(items, |p| check_name(&p.name).and_then(|_| check_look(&p.look))),
        }
    }

    // Resolve collisions for preview. At confirmation reject a stale preview instead of silently renaming it again.
    fn names(&mut self, config: &AppConfig, model: Option<&str>, preview: bool) -> Result<(), String> {
        let mut taken = HashSet::new();
        let names: Vec<&mut String> = match (self, model) {
            (Self::Apex(items), None) => {
                taken.extend(config.lighting_presets.iter().map(|p| p.name.trim().to_lowercase()));
                items.iter_mut().map(|p| &mut p.name).collect()
            }
            (Self::Logitech(items), Some(model)) => {
                if let Some(saved) = config.logitech_presets.get(model) {
                    taken.extend(saved.iter().map(|p| p.name.trim().to_lowercase()));
                }
                items.iter_mut().map(|p| &mut p.name).collect()
            }
            _ => return Err("these presets are for a different keyboard family".into()),
        };
        let mut counters = HashMap::new();
        for name in names {
            let base = name.trim();
            let mut candidate = base.to_owned();
            while !taken.insert(candidate.to_lowercase()) {
                if !preview {
                    return Err(format!("{name} already exists; open the file again"));
                }
                // Count UTF-16 units like the editor's maxlength, without splitting surrogate pairs.
                let n = counters.entry(base.to_lowercase()).or_insert(1usize);
                *n += 1;
                if *n >= 10_000 {
                    return Err(format!("could not find a free name for {name}"));
                }
                let suffix = format!(" ({n})");
                let mut prefix = base.to_owned();
                while prefix.encode_utf16().count() + suffix.len() > NAME_LIMIT {
                    prefix.pop();
                }
                candidate = format!("{}{suffix}", prefix.trim_end());
            }
            *name = candidate;
        }
        Ok(())
    }
}

fn encode(batch: &Batch) -> Result<Vec<u8>, String> {
    batch.validate()?;
    let file = LightingFile { format: FORMAT.into(), version: VERSION, data: batch.clone() };
    let bytes = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("lighting file exceeds 4 MiB".into());
    }
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<Batch, String> {
    if bytes.len() > MAX_BYTES {
        return Err("lighting file exceeds 4 MiB".into());
    }
    let file: LightingFile = serde_json::from_slice(bytes).map_err(|e| format!("invalid lighting JSON: {e}"))?;
    if file.format != FORMAT || file.version != VERSION {
        return Err("expected a PeriHub lighting preset file, version 1".into());
    }
    file.data.validate()?;
    // Config deserialization is deliberately permissive for migration. Files must match the exported effect
    // exactly (including #rrggbb colours), not silently drop fields belonging to a different effect.
    let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let canonical = serde_json::to_value(&file).map_err(|e| e.to_string())?;
    if !same_effect(&raw, &canonical) {
        return Err("unexpected preset fields or invalid #rrggbb colour".into());
    }
    Ok(file.data)
}

fn same_effect(value: &serde_json::Value, expected: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (value, expected) {
        (Value::String(a), Value::String(b)) => a.eq_ignore_ascii_case(b),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|e| same_effect(v, e)))
        }
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(v, e)| same_effect(v, e)),
        _ => value == expected,
    }
}

fn merged(config: &AppConfig, model: Option<&str>, mut batch: Batch) -> Result<AppConfig, String> {
    batch.validate()?;
    batch.names(config, model, false)?;
    let mut next = config.clone();
    match (batch, model) {
        (Batch::Apex(items), None) => next.lighting_presets.extend(items),
        (Batch::Logitech(items), Some(model)) => next.logitech_presets.entry(model.into()).or_default().extend(items),
        _ => return Err("different keyboard family".into()),
    }
    Ok(next)
}

#[tauri::command]
pub fn logitech_presets(state: State<'_, AppState>, model: String) -> Result<Vec<LogitechPreset>, String> {
    let config = state.config.lock().map_err(|e| e.to_string())?;
    Ok(config.logitech_presets.get(&model).cloned().unwrap_or_default())
}

/// Saves a Logitech look under a name, replacing a preset with the same name.
#[tauri::command]
pub fn logitech_save_preset(
    state: State<'_, AppState>,
    model: String,
    name: String,
    look: Look,
) -> Result<Vec<LogitechPreset>, String> {
    let name = name.trim().to_string();
    check_name(&name).map_err(String::from)?;
    check_look(&look).map_err(String::from)?;
    let key = name.to_lowercase();
    let mut config = state.config.lock().map_err(|e| e.to_string())?;
    let mut next = config.clone();
    let saved = next.logitech_presets.entry(model).or_default();
    match saved.iter_mut().find(|preset| preset.name.trim().to_lowercase() == key) {
        Some(preset) => {
            preset.name = name;
            preset.look = look;
        }
        None => saved.push(LogitechPreset { name, look }),
    }
    let result = saved.clone();
    next.save().map_err(|e| e.to_string())?;
    *config = next;
    Ok(result)
}

#[tauri::command]
pub fn logitech_delete_preset(
    state: State<'_, AppState>,
    model: String,
    name: String,
) -> Result<Vec<LogitechPreset>, String> {
    let mut config = state.config.lock().map_err(|e| e.to_string())?;
    let mut next = config.clone();
    let saved = next.logitech_presets.entry(model).or_default();
    saved.retain(|p| p.name != name);
    let result = saved.clone();
    next.save().map_err(|e| e.to_string())?;
    *config = next;
    Ok(result)
}

#[tauri::command]
pub async fn lighting_export(app: AppHandle, batch: Batch) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let bytes = encode(&batch)?;
        let dialog = app.dialog().file().add_filter("PeriHub", &["json"]).set_file_name("perihub-lighting.json");
        let Some(path) = dialog.blocking_save_file() else { return Ok(false) };
        let path = path.into_path().map_err(|e| e.to_string())?;
        let temp = path.with_file_name(format!(
            "{}.tmp",
            path.file_name().and_then(|name| name.to_str()).unwrap_or("perihub-lighting.json")
        ));
        std::fs::write(&temp, &bytes).map_err(|e| format!("cannot write lighting file: {e}"))?;
        if let Err(e) = std::fs::rename(&temp, &path) {
            let _ = std::fs::remove_file(&temp);
            return Err(format!("cannot write lighting file: {e}"));
        }
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn lighting_preview(
    app: AppHandle,
    state: State<'_, AppState>,
    model: Option<String>,
) -> Result<Option<Batch>, String> {
    let picked = tauri::async_runtime::spawn_blocking(move || -> Result<Option<Batch>, String> {
        let dialog = app.dialog().file().add_filter("PeriHub", &["json"]);
        let Some(path) = dialog.blocking_pick_file() else { return Ok(None) };
        let path = FilePath::into_path(path).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
            .map_err(|e| format!("cannot read lighting file: {e}"))?;
        decode(&bytes).map(Some)
    })
    .await
    .map_err(|e| e.to_string())??;
    let Some(mut batch) = picked else { return Ok(None) };
    let config = state.config.lock().map_err(|e| e.to_string())?;
    batch.names(&config, model.as_deref(), true)?;
    Ok(Some(batch))
}

/// Commit exactly the previewed batch, never re-reading a file that may have changed since preview.
#[tauri::command]
pub fn lighting_import(state: State<'_, AppState>, model: Option<String>, batch: Batch) -> Result<Batch, String> {
    let mut config = state.config.lock().map_err(|e| e.to_string())?;
    let next = merged(&config, model.as_deref(), batch)?;
    next.save().map_err(|e| e.to_string())?;
    *config = next;
    if let Some(model) = model {
        return Ok(Batch::Logitech(config.logitech_presets[&model].clone()));
    }
    // App profiles reference existing names, none of which an import changes. Editing a rule later
    // loads the updated list via profiles_set; do not reapply the active profile on a file import.
    Ok(Batch::Apex(config.lighting_presets.clone()))
}

#[cfg(test)]
mod tests;
