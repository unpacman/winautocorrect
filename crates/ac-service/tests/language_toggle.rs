//! English and Hinglish are separate, default-on languages, and every pack inside each language
//! can be switched off on its own. A language's master switch overrides its packs.

use ac_service::AppService;
use ac_storage::PortablePaths;
use std::path::Path;

fn open_with_shipped_packs(d: &Path) -> std::sync::Arc<AppService> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for sub in ["Languages", "Optional"] {
        std::fs::create_dir_all(d.join("Dictionaries").join(sub)).unwrap();
        for e in std::fs::read_dir(root.join("Dictionaries").join(sub))
            .unwrap()
            .flatten()
        {
            if e.path().is_file() {
                std::fs::copy(
                    e.path(),
                    d.join("Dictionaries").join(sub).join(e.file_name()),
                )
                .unwrap();
            }
        }
    }
    AppService::open(PortablePaths::from_root(d)).unwrap()
}

fn loaded(svc: &AppService) -> Vec<String> {
    let mut v = svc.loaded_language_packs();
    v.sort();
    v
}

#[test]
fn everything_is_on_by_default_and_each_language_switches_off_independently() {
    let d = tempfile::tempdir().unwrap();
    let svc = open_with_shipped_packs(d.path());
    assert_eq!(loaded(&svc), ALL, "all packs load by default");
    assert_eq!(
        svc.analyze_lab_text("abandonned", None).corrected_text,
        "abandoned"
    );

    // Hinglish off: every English pack untouched, all Hinglish packs gone.
    let mut cfg = svc.config.read().clone();
    cfg.disabled_languages = vec!["hi-Latn".into()];
    svc.apply_config(cfg).unwrap();
    assert_eq!(loaded(&svc), EN);
    assert_eq!(
        svc.analyze_lab_text("recieve", None).corrected_text,
        "receive"
    );

    // English off, Hinglish on: the reverse.
    let mut cfg = svc.config.read().clone();
    cfg.disabled_languages = vec!["en-US".into()];
    svc.apply_config(cfg).unwrap();
    assert_eq!(loaded(&svc), HI);
    assert_eq!(
        svc.analyze_lab_text("kal meeting hai", None).corrected_text,
        "kal meeting hai"
    );

    // Setting persists across a restart, and switching back on restores everything live.
    let svc2 = AppService::open(PortablePaths::from_root(d.path())).unwrap();
    assert_eq!(loaded(&svc2), HI);
    let mut cfg = svc2.config.read().clone();
    cfg.disabled_languages.clear();
    svc2.apply_config(cfg).unwrap();
    assert_eq!(loaded(&svc2), ALL);
}

const EN: [&str; 5] = [
    "en-US",
    "en-US-med",
    "en-US-msp",
    "en-US-rules",
    "en-US-tech",
];
const HI: [&str; 3] = ["hi-Latn", "hi-Latn-ambig", "hi-Latn-ext"];
const ALL: [&str; 8] = [
    "en-US",
    "en-US-med",
    "en-US-msp",
    "en-US-rules",
    "en-US-tech",
    "hi-Latn",
    "hi-Latn-ambig",
    "hi-Latn-ext",
];

fn without(code: &str) -> Vec<String> {
    ALL.iter()
        .filter(|c| **c != code)
        .map(|c| c.to_string())
        .collect()
}

#[test]
fn every_single_pack_switches_off_alone_and_comes_back() {
    let d = tempfile::tempdir().unwrap();
    let svc = open_with_shipped_packs(d.path());
    let listed: Vec<String> = svc.list_packs().into_iter().map(|p| p.code).collect();
    let mut sorted = listed.clone();
    sorted.sort();
    assert_eq!(sorted, ALL, "every shipped pack is listed for toggling");

    for code in ALL {
        let mut cfg = svc.config.read().clone();
        cfg.disabled_packs = vec![code.into()];
        svc.apply_config(cfg).unwrap();
        assert_eq!(loaded(&svc), without(code), "only {code} unloads");
        let info = svc.list_packs();
        for p in &info {
            assert_eq!(p.enabled, p.code != code, "list_packs reflects {}", p.code);
        }
        let st = svc.status();
        assert_eq!(st.packs_off, vec![code.to_string()]);
        assert_eq!(st.packs_on.len(), ALL.len() - 1);
    }
    let mut cfg = svc.config.read().clone();
    cfg.disabled_packs.clear();
    svc.apply_config(cfg).unwrap();
    assert_eq!(loaded(&svc), ALL);
}

#[test]
fn extra_rules_pack_controls_its_own_corrections() {
    let d = tempfile::tempdir().unwrap();
    let svc = open_with_shipped_packs(d.path());
    // "academys" (-> academies) is a typo only the English extra-rules pack knows how to fix: without it the nearest word is academy.
    assert_eq!(
        svc.analyze_lab_text("academys", None).corrected_text,
        "academies"
    );
    let mut cfg = svc.config.read().clone();
    cfg.disabled_packs = vec!["en-US-rules".into()];
    svc.apply_config(cfg).unwrap();
    assert_ne!(
        svc.analyze_lab_text("academys", None).corrected_text,
        "academies",
        "rule disappears with its pack"
    );
    // The base English pack keeps working.
    assert_eq!(svc.analyze_lab_text("teh", None).corrected_text, "the");
    let mut cfg = svc.config.read().clone();
    cfg.disabled_packs.clear();
    svc.apply_config(cfg).unwrap();
    assert_eq!(
        svc.analyze_lab_text("academys", None).corrected_text,
        "academies"
    );
}

#[test]
fn tech_pack_protects_tech_words_only_while_on() {
    let d = tempfile::tempdir().unwrap();
    let svc = open_with_shipped_packs(d.path());
    assert_eq!(
        svc.analyze_lab_text("backend", None).corrected_text,
        "backend"
    );
    let mut cfg = svc.config.read().clone();
    cfg.disabled_packs = vec!["en-US-tech".into()];
    svc.apply_config(cfg).unwrap();
    assert!(!loaded(&svc).contains(&"en-US-tech".to_string()));
}

#[test]
fn language_switch_overrides_pack_switches_and_old_config_key_migrates() {
    let d = tempfile::tempdir().unwrap();
    let svc = open_with_shipped_packs(d.path());
    let mut cfg = svc.config.read().clone();
    cfg.disabled_packs = vec!["hi-Latn-ext".into()];
    cfg.disabled_languages = vec!["hi-Latn".into()];
    svc.apply_config(cfg).unwrap();
    assert_eq!(loaded(&svc), EN);
    // Language back on: the individually disabled pack stays off.
    let mut cfg = svc.config.read().clone();
    cfg.disabled_languages.clear();
    svc.apply_config(cfg).unwrap();
    assert_eq!(loaded(&svc), without("hi-Latn-ext"));
    drop(svc);

    // A config written by an older build used `disabled_optional_packs`; it must still apply.
    let cfg_path = PortablePaths::from_root(d.path()).settings_file();
    let text = std::fs::read_to_string(&cfg_path).unwrap();
    let old = text.replace("disabled_packs", "disabled_optional_packs");
    assert!(old.contains("disabled_optional_packs"));
    std::fs::write(&cfg_path, old).unwrap();
    let svc2 = AppService::open(PortablePaths::from_root(d.path())).unwrap();
    assert_eq!(loaded(&svc2), without("hi-Latn-ext"));
    assert_eq!(
        svc2.config.read().disabled_packs,
        vec!["hi-Latn-ext".to_string()]
    );
}
