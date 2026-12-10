//! Wikipedia community typo data (`en-US-msp`): runtime gating of `community_uncertain` rules and the
//! shipped optional pack's false-positive safety.
use std::path::PathBuf;
use std::sync::Arc;

use ac_core::{
    Aggressiveness, CaseMode, CorrectionEngine, CorrectionRule, DecisionKind, WordContext,
};
use ac_dictpack::{write_pack, CompressionCodec, MultiPackManager, PackMetadata};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rule(src: &str, rep: &str, category: &str) -> CorrectionRule {
    CorrectionRule {
        id: format!("t:{src}"),
        source: src.into(),
        replacement: rep.into(),
        case_mode: CaseMode::CasePreserving,
        enabled: true,
        priority: 0,
        app_exe: None,
        provenance: Some("test".into()),
        category: Some(category.into()),
    }
}

fn engine(mgr: Arc<MultiPackManager>, level: Aggressiveness) -> CorrectionEngine {
    let mut e = CorrectionEngine::default().with_external_packs(mgr);
    level.apply_to(&mut e.policy);
    e
}

#[test]
fn uncertain_community_rules_fire_only_at_aggressive_level() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("test-msp.acpack");
    let meta = PackMetadata {
        language_code: "test-msp".into(),
        display_name: "t".into(),
        pack_version: "1".into(),
        license: "CC-BY-SA-4.0".into(),
        sources: vec![],
        total_vocab_words: 0,
        total_rules: 0,
        total_bigrams: 0,
        total_homograph_guards: 0,
    };
    let rules = vec![
        rule("qxzcertain", "certainty", "community_misspelling"),
        rule("qxzunsure", "unsureness", "community_uncertain"),
    ];
    write_pack(
        &p,
        &meta,
        CompressionCodec::Zlib,
        &[("certainty".into(), 500), ("unsureness".into(), 500)],
        &rules,
        &[],
        &[],
    )
    .unwrap();
    let ctx = WordContext::default();
    for (level, uncertain_fires) in [
        (Aggressiveness::Conservative, false),
        (Aggressiveness::Balanced, false),
        (Aggressiveness::Aggressive, true),
    ] {
        let mgr = Arc::new(MultiPackManager::new());
        mgr.mount(&p, 1 << 20).unwrap();
        let e = engine(mgr, level);
        let sure = e.evaluate_word("qxzcertain", &ctx);
        assert_eq!(
            sure.kind,
            DecisionKind::AutoCorrect,
            "{level:?}: silent community rule: {sure:?}"
        );
        assert_eq!(sure.replacement.as_deref(), Some("certainty"));
        let unsure = e.evaluate_word("qxzunsure", &ctx);
        assert_eq!(
            unsure.kind == DecisionKind::AutoCorrect,
            uncertain_fires,
            "{level:?}: uncertain rule: {unsure:?}"
        );
    }
}

fn shipped_msp() -> PathBuf {
    root().join("Dictionaries/Optional/en-US-msp.acpack")
}

fn msp_rows() -> Vec<(String, String, String)> {
    let t = std::fs::read_to_string(root().join("Dictionaries/Optional/en-US-msp/en-US-msp.tsv"))
        .expect("data export next to the pack");
    t.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            (c[0].to_string(), c[1].to_string(), c[2].to_string())
        })
        .collect()
}

#[test]
fn shipped_community_pack_corrects_its_rules_and_never_touches_valid_english_words() {
    let mgr = Arc::new(MultiPackManager::new());
    mgr.mount(root().join("Dictionaries/Languages/en-US.acpack"), 8 << 20)
        .unwrap();
    mgr.mount(shipped_msp(), 8 << 20).unwrap();
    let e = engine(mgr, Aggressiveness::Aggressive); // strictest test: uncertain rules active too
    let ctx = WordContext::default();
    let rows = msp_rows();
    assert!(rows.len() > 1000, "{}", rows.len());
    let mut fired = 0usize;
    let mut checked = 0usize;
    for (typo, corr, _tier) in rows.iter().step_by(7) {
        let d = e.evaluate_word(typo, &ctx);
        checked += 1;
        if d.kind == DecisionKind::AutoCorrect && d.replacement.as_deref() == Some(corr.as_str()) {
            fired += 1;
        }
    }
    eprintln!("msp rules reaching their documented correction: {fired}/{checked}");
    assert!(fired as f64 / checked as f64 > 0.95, "{fired}/{checked}");

    // No valid English word may be auto-corrected by non-rule logic or by a community rule.
    let vocab =
        std::fs::read_to_string(root().join("datasets/en-US/ingest/unigram_symspell_en_82k.txt"))
            .unwrap();
    let mut bad = Vec::new();
    for w in vocab
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .step_by(5)
    {
        let d = e.evaluate_word(w, &ctx);
        if d.kind == DecisionKind::AutoCorrect
            && d.rule_id
                .as_deref()
                .is_some_and(|r| r.starts_with("en-US-msp:"))
        {
            bad.push(format!("{w}->{:?}", d.replacement));
        }
    }
    assert!(
        bad.is_empty(),
        "community rules fired on valid words: {bad:?}"
    );
}

#[test]
fn shipped_community_data_files_carry_attribution_and_every_source_revision() {
    let dir = root().join("Dictionaries/Optional/en-US-msp");
    for f in [
        "ATTRIBUTION.md",
        "MANIFEST.json",
        "README_DATA.md",
        "en-US-msp.tsv",
        "skipped_rules.tsv",
    ] {
        assert!(dir.join(f).is_file(), "missing {f}");
    }
    let attr = std::fs::read_to_string(dir.join("ATTRIBUTION.md")).unwrap();
    assert!(
        attr.contains("CC BY-SA 4.0")
            && attr.contains("Wikipedia contributors")
            && attr.contains("revision id:")
    );
    assert!(attr.contains("creativecommons.org/licenses/by-sa/4.0"));
    let m: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("MANIFEST.json")).unwrap()).unwrap();
    assert_eq!(m["license"], "CC-BY-SA-4.0");
    assert!(m["sources"].as_array().is_some_and(|s| !s.is_empty()
        && s.iter()
            .all(|x| x["revision_id"].is_number() || x["revision_id"].is_string())));
}
