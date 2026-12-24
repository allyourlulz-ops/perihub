use super::*;
use serde_json::json;

fn apex(name: &str) -> LightingPreset {
    LightingPreset { name: name.into(), lighting: KeyboardLighting::Off }
}

#[test]
fn round_trip_and_unique_names_include_the_whole_batch() {
    let long = "🎨".repeat(20);
    let mut config = AppConfig::default();
    config.lighting_presets.extend([apex("Night"), apex(&long)]);
    let batch = Batch::Apex(vec![apex("Night"), apex("night"), apex(&long)]);
    let mut parsed = decode(&encode(&batch).unwrap()).unwrap();
    parsed.names(&config, None, true).unwrap();
    let Batch::Apex(preview) = &parsed else { panic!() };
    assert_eq!(preview[0].name, "Night (2)");
    assert_eq!(preview[1].name, "night (3)");
    assert_eq!(preview[2].name, format!("{} (2)", "🎨".repeat(18)));
    assert_eq!(config.lighting_presets.len(), 2);
    let saved = merged(&config, None, parsed.clone()).unwrap();
    assert_eq!(saved.lighting_presets.len(), 5);
    assert!(merged(&saved, None, parsed).is_err(), "stale preview cannot overwrite");
}

#[test]
fn rejects_invalid_or_mixed_files_before_any_save() {
    let batch = Batch::Apex(vec![apex("Good"), apex("Other")]);
    let valid: serde_json::Value = serde_json::from_slice(&encode(&batch).unwrap()).unwrap();
    assert!(decode(b"{").is_err());
    for lighting in [
        json!({"type":"unknown"}),
        json!({"type":"static", "colors":["#ff0000"]}),
        json!({"type":"gradient", "from":"red", "to":"#00ffff"}),
        json!({"type":"wave", "reverse":true, "period_ms":499}),
        json!({"type":"color_cycle", "period_ms":15001}),
        json!({"type":"reactive", "base":"#ffffff", "flash":"#eeeeee", "fade_ms":3001}),
        json!({"type":"off", "period_ms":123}),
    ] {
        let mut file = valid.clone();
        file["data"]["presets"][1]["lighting"] = lighting;
        assert!(decode(file.to_string().as_bytes()).is_err());
    }
    for name in ["  ", "bad\nname", &"x".repeat(41)] {
        assert!(encode(&Batch::Apex(vec![apex(name)])).is_err());
    }
    let mut newer = valid;
    newer["version"] = json!(2);
    assert!(decode(newer.to_string().as_bytes()).is_err());
}

#[test]
fn logitech_preserves_colours_and_checks_speed_by_effect() {
    let look = json!({"zones":[
        {"zone":0, "effect":1, "color":"#ff0000", "period_ms":null, "direction":null},
        {"zone":1, "effect":10, "color":"#00ff00", "period_ms":2500, "direction":null}
    ], "keys":[[1,"#0000ff"]]});
    let mut preset = LogitechPreset { name: "Focus".into(), look: serde_json::from_value(look).unwrap() };
    let batch = Batch::Logitech(vec![preset.clone()]);
    let parsed = decode(&encode(&batch).unwrap()).unwrap();
    let config = AppConfig::default();
    assert!(merged(&config, None, parsed.clone()).is_err());
    let saved = merged(&config, Some("G915"), parsed).unwrap();
    assert_eq!(saved.logitech_presets["G915"].as_slice(), std::slice::from_ref(&preset));
    assert!(saved.lighting_presets.is_empty());
    preset.look.zones[1].period_ms = Some(20001);
    assert!(encode(&Batch::Logitech(vec![preset.clone()])).is_err());
    preset.look.zones[1].effect = 0xffff;
    assert!(encode(&Batch::Logitech(vec![preset])).is_err());
}
