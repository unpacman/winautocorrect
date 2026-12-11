//! The optional AutoHotkey switch: off by default, independent, and backward/forward compatible.

use ac_storage::{AppConfig, IntegrationsConfig};

#[test]
fn ahk_is_off_by_default() {
    let c = AppConfig::default();
    assert!(!c.integrations.ahk_enabled);
    assert_eq!(c.integrations, IntegrationsConfig::default());
    c.validate().unwrap();
}

#[test]
fn settings_written_before_the_switch_existed_still_load_with_it_off() {
    let mut v = serde_json::to_value(AppConfig::default()).unwrap();
    v.as_object_mut().unwrap().remove("integrations");
    let c: AppConfig = serde_json::from_value(v).unwrap();
    assert!(!c.integrations.ahk_enabled);
    // An empty or partial section also falls back to off.
    let mut v = serde_json::to_value(AppConfig::default()).unwrap();
    v["integrations"] = serde_json::json!({});
    let c: AppConfig = serde_json::from_value(v).unwrap();
    assert!(!c.integrations.ahk_enabled);
}

#[test]
fn switch_round_trips_and_touches_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut on = AppConfig::default();
    on.integrations.ahk_enabled = true;
    on.save_to_path(&path).unwrap();
    let back = AppConfig::load_from_path(&path).unwrap();
    assert!(back.integrations.ahk_enabled);
    let mut expect = AppConfig::default();
    expect.integrations.ahk_enabled = true;
    assert_eq!(
        back, expect,
        "only the AHK switch differs from the defaults"
    );
    let mut off = back.clone();
    off.integrations.ahk_enabled = false;
    assert_eq!(off, AppConfig::default());
}

#[test]
fn switch_is_independent_of_every_pack_and_language_toggle() {
    let mut c = AppConfig {
        disabled_packs: vec!["en-US-rules".into(), "hi-Latn-ambig".into()],
        disabled_languages: vec!["hi-Latn".into()],
        ..Default::default()
    };
    c.general.enabled = false;
    for ahk in [false, true] {
        c.integrations.ahk_enabled = ahk;
        let s = serde_json::to_string(&c).unwrap();
        let back: AppConfig = serde_json::from_str(&s).unwrap();
        assert_eq!(back.integrations.ahk_enabled, ahk);
        assert_eq!(back.disabled_packs, c.disabled_packs);
        assert_eq!(back.disabled_languages, c.disabled_languages);
        assert!(!back.general.enabled);
        back.validate().unwrap();
    }
}
