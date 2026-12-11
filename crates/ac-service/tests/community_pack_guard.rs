//! Real Wikipedia RETF/FLAT pack (en-US-msp) mounted with the shipped Hinglish packs: community rules
//! must not rewrite words the Hinglish packs list as valid, and must still correct ordinary typos.

use ac_service::AppService;
use ac_storage::PortablePaths;
use std::path::Path;
#[test]
fn shipped_wikipedia_rules_never_rewrite_valid_hinglish_spellings_and_still_fire_elsewhere() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let d = tempfile::tempdir().unwrap();
    for sub in ["Languages", "Optional"] {
        std::fs::create_dir_all(d.path().join("Dictionaries").join(sub)).unwrap();
        for e in std::fs::read_dir(root.join("Dictionaries").join(sub))
            .unwrap()
            .flatten()
        {
            if e.path().is_file() {
                std::fs::copy(
                    e.path(),
                    d.path().join("Dictionaries").join(sub).join(e.file_name()),
                )
                .unwrap();
            }
        }
    }
    let svc = AppService::open(PortablePaths::from_root(d.path())).unwrap();
    let mut cfg = svc.config.read().clone();
    cfg.disabled_packs.clear();
    svc.apply_config(cfg).unwrap();
    let tsv = std::fs::read_to_string(root.join("Dictionaries/Optional/en-US-msp/en-US-msp.tsv"))
        .unwrap();
    let open = |rel: &str| {
        ac_dictpack::LazyDictPack::open(root.join("Dictionaries").join(rel), 1 << 20).unwrap()
    };
    let (core, ext) = (
        open("Languages/hi-Latn.acpack"),
        open("Languages/hi-Latn-ext.acpack"),
    );
    let (mut n, mut changed) = (0, 0);
    let (mut core_hit, mut core_changed, mut ext_hit, mut ext_changed) = (0, 0, 0, 0);
    let mut examples = vec![];
    let mut unchanged_examples: Vec<String> = vec![];
    for l in tsv.lines().filter(|l| !l.starts_with('#')) {
        let t = l.split('\t').next().unwrap();
        n += 1;
        let out = svc.analyze_lab_text(t, None).corrected_text;
        let ch = out != t;
        if ch {
            changed += 1;
        } else if unchanged_examples.len() < 60 {
            unchanged_examples.push(t.to_string());
        }
        let in_core = matches!(core.lookup_word_frequency(t), Ok(Some(_)));
        // A spelling the extended list saw almost never (<= 20 times) is itself treated as a
        // likely typo and may be fixed by one slip; every one of these is a typo on Wikipedia's
        // list too (adultrated, spritualism). Better-attested extended spellings stay protected.
        let in_ext = matches!(ext.lookup_word_frequency(t), Ok(Some(f)) if f > 20);
        if in_core {
            core_hit += 1;
            if ch {
                core_changed += 1;
                examples.push(format!("core {t}->{out}"));
            }
        }
        if in_ext {
            ext_hit += 1;
            if ch {
                ext_changed += 1;
                examples.push(format!("ext {t}->{out}"));
            }
        }
    }
    assert!(n > 10_000, "real RETF data present: {n}");
    assert!(
        core_hit > 0 && ext_hit > 0,
        "overlap sample must be non-empty"
    );
    assert_eq!(
        core_changed, 0,
        "core Hinglish word rewritten: {examples:?}"
    );
    assert_eq!(
        ext_changed, 0,
        "extended Hinglish word rewritten: {examples:?}"
    );
    // With every pack on (the default) the Hinglish ambiguity list also protects ~5.5% of the
    // community typos, because those spellings are plausible romanised Hinglish (measured 94.4%;
    // ~98.6% with that list switched off). That trade-off is deliberate.
    assert!(
        changed * 100 >= n * 93,
        "community rules should mostly fire: {changed}/{n}; unchanged e.g. {unchanged_examples:?}"
    );
    assert_eq!(svc.analyze_lab_text("dum", None).corrected_text, "dum");
    assert_eq!(
        svc.analyze_lab_text("accidently", None).corrected_text,
        "accidentally"
    );
}
