//! English and Hinglish are separate, default-on packs; either can be switched off without
//! touching the other, and extra lists follow their language.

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
    let all = [
        "en-US",
        "en-US-msp",
        "hi-Latn",
        "hi-Latn-ambig",
        "hi-Latn-ext",
    ];
    assert_eq!(loaded(&svc), all, "all packs load by default");
    assert_eq!(
        svc.analyze_lab_text("abandonned", None).corrected_text,
        "abandoned"
    );

    // Hinglish off: English (and its community list) untouched, all Hinglish packs gone.
    let mut cfg = svc.config.read().clone();
    cfg.disabled_languages = vec!["hi-Latn".into()];
    svc.apply_config(cfg).unwrap();
    assert_eq!(loaded(&svc), ["en-US", "en-US-msp"]);
    assert_eq!(
        svc.analyze_lab_text("recieve", None).corrected_text,
        "receive"
    );

    // English off, Hinglish on: the reverse.
    let mut cfg = svc.config.read().clone();
    cfg.disabled_languages = vec!["en-US".into()];
    svc.apply_config(cfg).unwrap();
    assert_eq!(loaded(&svc), ["hi-Latn", "hi-Latn-ambig", "hi-Latn-ext"]);
    assert_eq!(
        svc.analyze_lab_text("kal meeting hai", None).corrected_text,
        "kal meeting hai"
    );

    // Setting persists across a restart, and switching back on restores everything live.
    let svc2 = AppService::open(PortablePaths::from_root(d.path())).unwrap();
    assert_eq!(loaded(&svc2), ["hi-Latn", "hi-Latn-ambig", "hi-Latn-ext"]);
    let mut cfg = svc2.config.read().clone();
    cfg.disabled_languages.clear();
    svc2.apply_config(cfg).unwrap();
    assert_eq!(loaded(&svc2), all);

    // A single extra list can be switched off on its own.
    let mut cfg = svc2.config.read().clone();
    cfg.disabled_optional_packs = vec!["en-US-msp".into()];
    svc2.apply_config(cfg).unwrap();
    assert!(!loaded(&svc2).contains(&"en-US-msp".to_string()));
    assert!(loaded(&svc2).contains(&"hi-Latn-ambig".to_string()));
}
