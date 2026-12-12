//! Tests against the REAL shipped packs in `Dictionaries/Languages/` (built by
//! `scripts/build_dictpacks.py`). These are the release-gating false-positive and coverage checks.

use std::path::PathBuf;
use std::sync::Arc;

use ac_core::{Aggressiveness, CorrectionEngine, DecisionKind, WordContext};
use ac_dictpack::{LazyDictPack, MultiPackManager};

/// Release builds (and scripts/verify.*) run the FULL sweeps; unoptimised debug builds sample
/// every `STRIDE`-th word / fewer typos so a plain `cargo test` stays fast.
const STRIDE: usize = if cfg!(debug_assertions) { 16 } else { 1 };
const MEASURE_DIV: usize = if cfg!(debug_assertions) { 8 } else { 1 };

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn pack_path(lang: &str) -> PathBuf {
    root()
        .join("Dictionaries/Languages")
        .join(format!("{lang}.acpack"))
}

fn engine_with(langs: &[&str]) -> CorrectionEngine {
    engine_with_level(langs, Aggressiveness::Balanced)
}

fn engine_with_level(langs: &[&str], level: Aggressiveness) -> CorrectionEngine {
    let mgr = Arc::new(MultiPackManager::new());
    for l in langs {
        mgr.mount(pack_path(l), 8 * 1024 * 1024)
            .expect("mount shipped pack");
        // English ships as a base pack plus separately toggleable extras; all are on by default,
        // so the release gates measure what users actually get.
        if *l == "en-US" {
            for extra in ["en-US-rules", "en-US-tech", "en-US-med"] {
                mgr.mount(pack_path(extra), 8 * 1024 * 1024)
                    .expect("mount shipped English extra pack");
            }
        }
    }
    let mut eng = CorrectionEngine::default().with_external_packs(mgr);
    level.apply_to(&mut eng.policy);
    eng
}

fn ingest_words(lang: &str, file: &str) -> Vec<String> {
    let text =
        std::fs::read_to_string(root().join("datasets").join(lang).join("ingest").join(file))
            .expect("ingest file");
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect()
}

#[test]
fn english_pack_has_full_vocabulary_and_is_small() {
    let p = pack_path("en-US");
    let size = std::fs::metadata(&p).expect("exists").len();
    assert!(size < 4 * 1024 * 1024, "pack too large: {size}");
    let pack = LazyDictPack::open(&p, 4 * 1024 * 1024).expect("open");
    for w in ["the", "photosynthesis", "keyboard", "information", "don't"] {
        assert!(
            pack.lookup_word_frequency(w).expect("lookup").is_some(),
            "{w}"
        );
    }
}

#[test]
fn no_valid_english_word_is_ever_auto_corrected() {
    let eng = engine_with(&["en-US"]);
    let ctx = WordContext::default();
    // Words that carry an EXPLICIT rule (curated ingest rules + Stage-2 seed rules such as
    // cant/wont -> can't/won't) are intentionally rewritten; everything else must be untouched.
    let mut rules = curated_rule_sources();
    let seed: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("datasets/en-US/source.json")).expect("seed"),
    )
    .expect("seed json");
    for r in seed["rules"].as_array().expect("rules array") {
        rules.insert(r["source"].as_str().expect("source").to_string());
    }
    let words = ingest_words("en-US", "unigram_symspell_en_82k.txt");
    assert!(words.len() > 80_000);
    let mut offenders = Vec::new();
    let mut explicit = 0usize;
    for w in words.iter().step_by(STRIDE) {
        let d = eng.evaluate_word(w, &ctx);
        if d.kind == DecisionKind::AutoCorrect {
            // Intentional: an explicit rule (curated, seed, or built-in apostrophe table) fired.
            if rules.contains(w) || d.rule_id.is_some() {
                explicit += 1;
                continue;
            }
            offenders.push(format!("{w}->{:?}", d.replacement));
            if offenders.len() >= 40 {
                break;
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "valid words corrected by non-rule logic: {offenders:?}"
    );
    assert!(
        explicit < 60,
        "unexpectedly many valid words carry explicit rewrites: {explicit}"
    );
}

#[test]
fn common_misspellings_are_corrected_with_the_shipped_pack() {
    let eng = engine_with(&["en-US"]);
    let ctx = WordContext::default();
    for (typo, want) in [
        ("teh", "the"),
        ("recieve", "receive"),
        ("definately", "definitely"),
        ("seperate", "separate"),
        ("occured", "occurred"),
        ("untill", "until"),
        ("wierd", "weird"),
        ("dont", "don't"),
        ("whats", "what's"),
        ("alot", "a lot"),
    ] {
        let d = eng.evaluate_word(typo, &ctx);
        assert_eq!(d.kind, DecisionKind::AutoCorrect, "{typo}: {d:?}");
        assert_eq!(d.replacement.as_deref(), Some(want), "{typo}");
    }
}

#[test]
fn fuzzy_typos_of_real_words_are_found_via_the_large_pack() {
    let eng = engine_with(&["en-US"]);
    let ctx = WordContext::default();
    // none of these is an explicit rule: they rely on the 82k vocabulary + fuzzy ranking
    let mut failures = Vec::new();
    for (typo, want) in [
        ("informtion", "information"),
        ("photosynthsis", "photosynthesis"),
        ("developmnt", "development"),
        ("benificial", "beneficial"),
        ("restuarant", "restaurant"),
        ("comunication", "communication"),
        ("importnat", "important"),
    ] {
        let d = eng.evaluate_word(typo, &ctx);
        if d.replacement.as_deref() != Some(want) {
            failures.push(format!(
                "{typo}: {:?} {:?} {:.2}",
                d.replacement, d.ignore_reason, d.confidence_score
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

fn hinglish_words() -> Vec<String> {
    let text = std::fs::read_to_string(root().join("datasets/hi-Latn/ingest/variants_curated.tsv"))
        .expect("hinglish lexicon");
    let mut out = Vec::new();
    for l in text.lines().filter(|l| !l.starts_with('#')) {
        let cols: Vec<&str> = l.split('\t').collect();
        out.push(cols[0].to_string());
        out.extend(
            cols[2]
                .split(',')
                .filter(|v| !v.is_empty())
                .map(str::to_string),
        );
    }
    out
}

fn explicit_rule_sources() -> std::collections::HashSet<String> {
    let mut rules = std::collections::HashSet::new();
    for lang in ["en-US", "hi-Latn"] {
        let seed: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root().join("datasets").join(lang).join("source.json"))
                .expect("seed"),
        )
        .expect("json");
        for r in seed["rules"].as_array().expect("arr") {
            rules.insert(r["source"].as_str().expect("s").to_string());
        }
    }
    rules.extend(curated_rule_sources());
    rules
}

/// Sources of every `rules*.txt` file in the English ingest directory (the pack builder globs
/// the same pattern).
fn curated_rule_sources() -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let dirs = ["datasets/en-US/ingest", "datasets/en-US-rules/ingest"];
    for entry in dirs
        .iter()
        .flat_map(|d| std::fs::read_dir(root().join(d)).expect("ingest dir"))
    {
        let path = entry.expect("entry").path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !(name.starts_with("rules") && name.ends_with(".txt")) {
            continue;
        }
        for t in std::fs::read_to_string(&path)
            .expect("rules")
            .split_whitespace()
        {
            if let Some((a, _)) = t.split_once('>') {
                out.insert(a.to_string());
            }
        }
    }
    out
}

#[test]
fn with_both_packs_mounted_no_valid_word_of_either_language_is_auto_corrected() {
    let eng = engine_with(&["en-US", "hi-Latn"]);
    let ctx = WordContext::default();
    let rules = explicit_rule_sources();
    let mut offenders = Vec::new();
    let all: Vec<String> = ingest_words("en-US", "unigram_symspell_en_82k.txt")
        .into_iter()
        .chain(hinglish_words())
        .collect();
    assert!(all.len() > 85_000, "{}", all.len());
    for w in all.iter().step_by(STRIDE) {
        let d = eng.evaluate_word(w, &ctx);
        if d.kind == DecisionKind::AutoCorrect && d.rule_id.is_none() && !rules.contains(w) {
            offenders.push(format!("{w}->{:?}", d.replacement));
            if offenders.len() >= 40 {
                break;
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "valid words corrected by non-rule logic: {offenders:?}"
    );
}

/// Deterministic xorshift so the accuracy measurement is reproducible.
fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Measured typo-correction quality. Wrong corrections (changing to a DIFFERENT word) are the
/// costly failure and are bounded tightly; unchanged (ambiguous/unsure) is the safe outcome.
fn measure(lang_words: &[String], langs: &[&str], seed: u64, n: usize) -> (usize, usize, usize) {
    measure_at(lang_words, langs, seed, n, Aggressiveness::Balanced)
}

fn measure_at(
    lang_words: &[String],
    langs: &[&str],
    seed: u64,
    n: usize,
    level: Aggressiveness,
) -> (usize, usize, usize) {
    let eng = engine_with_level(langs, level);
    let ctx = WordContext::default();
    let mut st = seed;
    let (mut right, mut wrong, mut untouched) = (0, 0, 0);
    let pool: Vec<&String> = lang_words
        .iter()
        .filter(|w| w.len() >= 6 && w.chars().all(|c| c.is_ascii_lowercase()))
        .collect();
    for _ in 0..n {
        let w = pool[(next(&mut st) % pool.len() as u64) as usize];
        let chars: Vec<char> = w.chars().collect();
        let i = 1 + (next(&mut st) % (chars.len() as u64 - 2)) as usize;
        let mut t = chars.clone();
        match next(&mut st) % 3 {
            0 => {
                t.remove(i); // omission
            }
            1 => t.swap(i, i + 1), // transposition (i+1 < len by construction)
            _ => t.insert(i, chars[i]), // duplication
        }
        let typo: String = t.into_iter().collect();
        if &typo == w || pool.iter().any(|p| **p == typo) {
            continue; // typo accidentally became another valid word of the sample
        }
        let d = eng.evaluate_word(&typo, &ctx);
        match (
            d.kind == DecisionKind::AutoCorrect,
            d.replacement.as_deref(),
        ) {
            (true, Some(r)) if r.eq_ignore_ascii_case(w) => right += 1,
            (true, _) => {
                if std::env::var_os("AC_SHOW_WRONG").is_some() {
                    eprintln!("  wrong: {typo} -> {:?} (meant {w})", d.replacement);
                }
                wrong += 1
            }
            _ => untouched += 1,
        }
    }
    (right, wrong, untouched)
}

#[test]
fn measured_english_typo_accuracy_is_high_and_wrong_corrections_are_rare() {
    let words = ingest_words("en-US", "unigram_symspell_en_82k.txt");
    let top: Vec<String> = words.into_iter().take(20_000).collect(); // realistic: frequent words
    let (right, wrong, untouched) =
        measure(&top, &["en-US"], 0x9E37_79B9_7F4A_7C15, 4000 / MEASURE_DIV);
    let total = (right + wrong + untouched) as f64;
    eprintln!("EN typo accuracy: right={right} wrong={wrong} untouched={untouched} total={total}");
    assert!(
        (wrong as f64) / total < 0.03,
        "wrong-correction rate too high: {wrong}/{total}"
    );
    assert!(
        (right as f64) / total > 0.45,
        "correction rate too low: {right}/{total}"
    );
}

#[test]
fn measured_hinglish_typo_accuracy_with_both_packs() {
    let words = hinglish_words();
    let (right, wrong, untouched) = measure(
        &words,
        &["en-US", "hi-Latn"],
        0xD1B5_4A32_D192_ED03,
        3000 / MEASURE_DIV,
    );
    let total = (right + wrong + untouched) as f64;
    eprintln!("HI typo accuracy: right={right} wrong={wrong} untouched={untouched} total={total}");
    assert!(
        (wrong as f64) / total < 0.05,
        "wrong-correction rate too high: {wrong}/{total}"
    );
}

#[test]
fn aggressiveness_levels_trade_coverage_for_safety_measurably() {
    let words: Vec<String> = ingest_words("en-US", "unigram_symspell_en_82k.txt")
        .into_iter()
        .take(20_000)
        .collect();
    let mut rates = Vec::new();
    for level in Aggressiveness::ALL {
        let (r, w, u) = measure_at(
            &words,
            &["en-US"],
            0xA11C_E5ED_1234_5678,
            3000 / MEASURE_DIV,
            level,
        );
        let t = (r + w + u) as f64;
        eprintln!("{:>12}: right={r} wrong={w} untouched={u}", level.label());
        rates.push((r as f64 / t, w as f64 / t));
    }
    // Conservative corrects least, Aggressive most; wrong-correction stays bounded everywhere.
    assert!(
        rates[0].0 <= rates[1].0 + 0.02 && rates[1].0 <= rates[2].0 + 0.02,
        "{rates:?}"
    );
    assert!(
        rates[0].1 <= 0.01,
        "conservative must almost never miscorrect: {rates:?}"
    );
    assert!(rates[2].1 < 0.06, "aggressive wrong-rate bound: {rates:?}");
}

#[test]
fn informal_expansions_only_fire_when_aggressive() {
    let ctx = WordContext::default();
    for (level, expect) in [
        (Aggressiveness::Conservative, false),
        (Aggressiveness::Balanced, false),
        (Aggressiveness::Aggressive, true),
    ] {
        let eng = engine_with_level(&["en-US"], level);
        let d = eng.evaluate_word("thx", &ctx);
        assert_eq!(
            d.kind == DecisionKind::AutoCorrect,
            expect,
            "{level:?}: {d:?}"
        );
    }
}

#[test]
fn full_ram_mode_scale_down_and_restore_are_reversible_and_prefer_rules() {
    let pack = LazyDictPack::open(pack_path("en-US"), 4 * 1024 * 1024).expect("open");
    let uncompressed = pack.total_uncompressed_bytes(false);

    // "Load the entire dictionary into RAM": raise budget above the decoded footprint, warm all.
    pack.set_budget(uncompressed * 8);
    let cached = pack.warm_all(false).expect("warm");
    let st = pack.stats();
    eprintln!(
        "en-US full-RAM: uncompressed={uncompressed} B, cached(decoded)={cached} B ({:.1}x), shards={}",
        cached as f64 / uncompressed as f64,
        st.cached_shards
    );
    assert!(st.cached_shards >= 300 && st.evictions == 0, "{st:?}");
    // everything is a hit now
    let before = pack.stats().cache_misses;
    for w in ["the", "information", "recieve", "keyboard"] {
        let _ = pack.lookup_word_frequency(w).expect("lookup");
    }
    assert_eq!(
        pack.stats().cache_misses,
        before,
        "warm cache must not miss"
    );

    // Memory pressure: scale down to 512 KiB -> evicts immediately, data stays correct.
    pack.set_budget(512 * 1024);
    let st = pack.stats();
    assert!(st.cached_bytes <= 512 * 1024, "{st:?}");
    assert!(st.evictions > 0);
    assert!(pack
        .lookup_word_frequency("information")
        .expect("lookup")
        .is_some());
    assert!(pack.lookup_rule("recieve").expect("rule").is_some());

    // Reversible: raise again and warm; identical answers, no data lost.
    pack.set_budget(uncompressed * 8);
    pack.warm_all(false).expect("rewarm");
    assert!(pack.stats().cached_bytes > 512 * 1024);
    assert!(pack
        .lookup_word_frequency("information")
        .expect("lookup")
        .is_some());
}

// ---------------------------------------------------------------------------------------------
// Extended (protect-only) Hinglish tier: must protect real words without hurting anything else.
// ---------------------------------------------------------------------------------------------

fn extended_words() -> Vec<(String, u32)> {
    let text =
        std::fs::read_to_string(root().join("datasets/hi-Latn-ext/ingest/variants_extended.tsv"))
            .expect("extended tier ingest file");
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let mut cols = l.split('\t');
            let w = cols.next()?.to_string();
            let f = cols
                .next()
                .and_then(|f| f.trim().parse().ok())
                .unwrap_or(u32::MAX);
            Some((w, f))
        })
        .collect()
}

/// Levenshtein distance with adjacent transpositions counted as one edit.
fn osa_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

#[test]
fn extended_tier_is_shipped_protect_only_and_every_sampled_word_is_left_alone() {
    let p = pack_path("hi-Latn-ext");
    let pack = ac_dictpack::LazyDictPack::open(&p, 1 << 20).expect("open ext pack");
    assert!(
        pack.is_protect_only(),
        "extended tier must carry the protect-only header flag"
    );
    let eng = engine_with(&["en-US", "hi-Latn", "hi-Latn-ext"]);
    let ctx = WordContext::default();
    let rules = explicit_rule_sources();
    let words = extended_words();
    assert!(words.len() > 100_000, "{}", words.len());
    // The one exception: a spelling the corpus saw almost never (<= 20 times) is itself likely
    // a typo, and may be fixed when the fix is a single typing slip (`abih` -> `abhi`).
    const NOISE_FREQUENCY: u32 = 20;
    let mut offenders = Vec::new();
    let mut noise_fixed = 0usize;
    for (w, freq) in words.iter().step_by(37) {
        let d = eng.evaluate_word(w, &ctx);
        if d.kind == DecisionKind::AutoCorrect && d.rule_id.is_none() && !rules.contains(w) {
            let r = d.replacement.as_deref().unwrap_or_default().to_lowercase();
            if *freq <= NOISE_FREQUENCY && osa_distance(w, &r) == 1 {
                noise_fixed += 1;
                continue;
            }
            offenders.push(format!("{w}({freq})->{:?}", d.replacement));
            if offenders.len() >= 40 {
                break;
            }
        }
    }
    eprintln!("near-never-seen extended spellings fixed by one slip: {noise_fixed}");
    assert!(
        offenders.is_empty(),
        "extended-tier words corrected by non-rule logic: {offenders:?}"
    );
}

#[test]
fn extended_tier_does_not_degrade_english_or_hinglish_correction() {
    let en: Vec<String> = ingest_words("en-US", "unigram_symspell_en_82k.txt")
        .into_iter()
        .take(20_000)
        .collect();
    let (r0, w0, u0) = measure(&en, &["en-US"], 0x9E37_79B9_7F4A_7C15, 4000 / MEASURE_DIV);
    let (r1, w1, u1) = measure(
        &en,
        &["en-US", "hi-Latn", "hi-Latn-ext"],
        0x9E37_79B9_7F4A_7C15,
        4000 / MEASURE_DIV,
    );
    eprintln!("EN en-only      : right={r0} wrong={w0} untouched={u0}");
    eprintln!("EN +hi +hi-ext  : right={r1} wrong={w1} untouched={u1}");
    let (rh, wh, uh) = measure(
        &en,
        &["en-US", "hi-Latn"],
        0x9E37_79B9_7F4A_7C15,
        4000 / MEASURE_DIV,
    );
    eprintln!("EN +hi (core)   : right={rh} wrong={wh} untouched={uh}");
    let total = (r0 + w0 + u0) as f64;
    assert!(
        w1 <= w0 + (total * 0.002) as usize,
        "English wrong corrections grew: {w0} -> {w1}"
    );
    assert!(
        (r0 as f64 - r1 as f64) / total < 0.02,
        "English correction rate fell >2 points: {r0} -> {r1}"
    );

    let hi = hinglish_words();
    let seed = 0xD1B5_4A32_D192_ED03;
    let (a0, b0, c0) = measure(&hi, &["en-US", "hi-Latn"], seed, 3000 / MEASURE_DIV);
    let (a1, b1, c1) = measure(
        &hi,
        &["en-US", "hi-Latn", "hi-Latn-ext"],
        seed,
        3000 / MEASURE_DIV,
    );
    eprintln!("HI core         : right={a0} wrong={b0} untouched={c0}");
    eprintln!("HI core + ext   : right={a1} wrong={b1} untouched={c1}");
    let t = (a0 + b0 + c0) as f64;
    assert!(
        b1 <= b0 + 2,
        "Hinglish wrong corrections grew: {b0} -> {b1}"
    );
    // The 1% gate is measured on the full release sample (about 2,700 typos;
    // measured 23 wrong = 0.84%, and CI runs it in the release pack gate).
    // The debug quick-run sample is 8x smaller (about 340 typos), where one
    // word is 0.3 points, so it only checks for a gross regression.
    let max_rate = if cfg!(debug_assertions) { 0.02 } else { 0.01 };
    assert!(
        b1 as f64 / t < max_rate,
        "Hinglish wrong-correction rate must stay under {}%: {b1}/{t}",
        max_rate * 100.0
    );
}

#[test]
fn optional_ambiguous_pack_ships_protect_only_and_is_disjoint_from_the_core_pack() {
    let p = root().join("Dictionaries/Optional/hi-Latn-ambig.acpack");
    let amb = ac_dictpack::LazyDictPack::open(&p, 1 << 20).expect("open optional pack");
    assert!(amb.is_protect_only());
    assert_eq!(amb.metadata().language_code, "hi-Latn-ambig");
    let core = ac_dictpack::LazyDictPack::open(pack_path("hi-Latn"), 1 << 20).expect("open core");
    let rules = explicit_rule_sources();
    let mut checked = 0;
    for l in std::fs::read_to_string(
        root().join("datasets/hi-Latn-ambig/ingest/variants_ext_guarded.tsv"),
    )
    .expect("guarded list")
    .lines()
    .filter(|l| !l.starts_with('#'))
    .step_by(97)
    {
        let w = l.split('\t').next().unwrap();
        if rules.contains(w) {
            continue; // the pack builder deliberately drops spellings that are English typo-rule sources
        }
        assert!(
            amb.lookup_word_frequency(w).unwrap().is_some()
                || core.lookup_word_frequency(w).unwrap().is_some(),
            "{w} lost"
        );
        checked += 1;
    }
    assert!(checked > 500, "{checked}");
}

/// SCOWL en_US supplement (scripts/ingest_scowl_us.py): American spellings and inflections the
/// 82k list lacked used to be "corrected" (favorite -> favourite, labor -> labour). Every
/// supplement word must now be left alone, and protect-only rows (count 0) must never be
/// offered as a fix: a typo of a common word must not land on a rare one.
#[test]
fn us_spellings_are_kept_and_protect_only_words_are_never_fix_targets() {
    let eng = engine_with(&["en-US"]);
    let ctx = WordContext::default();
    let rules = curated_rule_sources();
    let words = ingest_words("en-US", "unigram_scowl_us60_supplement.txt");
    assert!(
        words.len() > 15_000,
        "supplement too small: {}",
        words.len()
    );
    let mut offenders = Vec::new();
    for w in words.iter().filter(|w| !w.starts_with('#')).step_by(STRIDE) {
        let d = eng.evaluate_word(w, &ctx);
        if d.kind == DecisionKind::AutoCorrect && !rules.contains(w) && d.rule_id.is_none() {
            offenders.push(format!("{w}->{:?}", d.replacement));
        }
    }
    assert!(offenders.len() <= 2, "US words changed: {offenders:?}");
    for w in [
        "favorite",
        "labor",
        "theater",
        "neighbor",
        "neighborhood",
        "humor",
        "harbor",
        "practicing",
        "canceled",
        "traveler",
        "aluminum",
        "analyze",
        "offense",
        "odor",
        "plow",
        "afterward",
        "modeling",
        "counseling",
    ] {
        let d = eng.evaluate_word(w, &ctx);
        assert_ne!(d.kind, DecisionKind::AutoCorrect, "{w}: {d:?}");
    }
    // Rare protect-only words never capture a typo of another word.
    for (typo, rare) in [
        ("assisnations", "assignations"),
        ("guvenor", "guvnor"),
        ("repremend", "reprehend"),
        ("intelegance", "inelegance"),
        ("musicly", "muscly"),
    ] {
        let d = eng.evaluate_word(typo, &ctx);
        assert_ne!(d.replacement.as_deref(), Some(rare), "{typo}: {d:?}");
    }
    // US spellings with a borrowed count are real fix targets.
    for (typo, want) in [("favorit", "favorite"), ("neighbr", "neighbor")] {
        let d = eng.evaluate_word(typo, &ctx);
        assert_eq!(d.replacement.as_deref(), Some(want), "{typo}: {d:?}");
    }
}

/// Shift held a moment too long: `THe`, `STart`, `BHai` get one capital, even when only a pack
/// knows the word or a Hinglish homograph guard protects it; short forms written that way on
/// purpose (`MSc`, `IDs`, `MHz`) stay.
#[test]
fn double_capitals_are_fixed_for_known_words_and_short_forms_are_kept() {
    let eng = engine_with(&["en-US", "hi-Latn"]);
    let ctx = WordContext {
        previous_word: Some("and".into()),
        ..WordContext::default()
    };
    for (typed, want) in [
        ("THe", "The"),
        ("ARe", "Are"),
        ("STart", "Start"),
        ("CAse", "Case"),
        ("THanks", "Thanks"),
        ("BHai", "Bhai"),
    ] {
        let d = eng.evaluate_word(typed, &ctx);
        assert_eq!(d.replacement.as_deref(), Some(want), "{typed}: {d:?}");
    }
    for typed in ["MSc", "BSc", "IDs", "PCs", "MHz", "GHz", "MEd", "USb"] {
        let d = eng.evaluate_word(typed, &ctx);
        assert_ne!(d.kind, DecisionKind::AutoCorrect, "{typed}: {d:?}");
    }
}

/// The first two letters swapped together with the capital (`hTe`, `uOr`, `tI`, `oDsti`), but
/// never units, brand names or identifiers written that way on purpose.
#[test]
fn swapped_capitals_are_fixed_and_units_and_brands_are_kept() {
    let eng = engine_with(&["en-US", "hi-Latn"]);
    let ctx = WordContext {
        previous_word: Some("and".into()),
        ..WordContext::default()
    };
    for (typed, want) in [
        ("hTe", "The"),
        ("uOr", "Our"),
        ("tI", "It"),
        ("fO", "Of"),
        ("yB", "By"),
        ("oDsti", "Dosti"),
        ("kE", "Ek"),
    ] {
        let d = eng.evaluate_word(typed, &ctx);
        assert_eq!(d.replacement.as_deref(), Some(want), "{typed}: {d:?}");
    }
    for typed in [
        "mA", "kB", "pH", "dB", "nA", "mL", "kW", "mV", "oK", "iPhone", "iPad", "eBay", "eBook",
        "kHz", "xMin", "jQuery",
    ] {
        let d = eng.evaluate_word(typed, &ctx);
        assert_ne!(
            d.rule_id.as_deref(),
            Some("imp:swapped_capital"),
            "{typed}: {d:?}"
        );
    }
}

/// Unknown words that start with two capitals are abbreviations (`DPhil`, `MRes`): a guess may
/// keep both capitals (`THsi` -> `This`) but never drop one (`DPhil` -> `Dhil`).
#[test]
fn double_capital_abbreviations_are_not_guessed_away() {
    let eng = engine_with(&["en-US", "hi-Latn"]);
    let ctx = WordContext {
        previous_word: Some("a".into()),
        ..WordContext::default()
    };
    for typed in ["DPhil", "MRes", "MPhil", "BTech", "MTech", "PGDip"] {
        let d = eng.evaluate_word(typed, &ctx);
        assert_ne!(d.kind, DecisionKind::AutoCorrect, "{typed}: {d:?}");
    }
    let d = eng.evaluate_word("THsi", &ctx);
    assert_eq!(d.replacement.as_deref(), Some("This"), "{d:?}");
}

#[test]
fn joined_words_are_split_and_misspelt_single_words_are_not() {
    let eng = engine_with(&["en-US", "hi-Latn"]);
    let ctx = WordContext {
        previous_word: Some("a".into()),
        ..WordContext::default()
    };
    for (typed, want) in [
        ("withthe", "with the"),
        ("basedon", "based on"),
        ("ofthat", "of that"),
        ("notyet", "not yet"),
        ("becauseof", "because of"),
        ("eachother", "each other"),
        ("justbrowse", "just browse"),
        ("kechalao", "ke chalao"),
    ] {
        let d = eng.evaluate_word(typed, &ctx);
        assert_eq!(d.replacement.as_deref(), Some(want), "{typed}: {d:?}");
    }
    // Brands and names made of two words, misspelt single words that start or end with a
    // short word, and stems are never split.
    for typed in [
        "hotmail",
        "gmail",
        "airbnb",
        "inbalance",
        "forhead",
        "asign",
        "rentor",
        "minian",
        "presidental",
        "believeable",
        "aclaim",
        "similari",
        "nothe",
    ] {
        let d = eng.evaluate_word(typed, &ctx);
        assert_ne!(
            d.rule_id.as_deref(),
            Some("imp:joined_words"),
            "{typed}: {d:?}"
        );
    }
    // Careful levels leave joined words alone.
    let careful = engine_with_level(&["en-US"], Aggressiveness::Conservative);
    let d = careful.evaluate_word("withthe", &ctx);
    assert_ne!(d.kind, DecisionKind::AutoCorrect, "{d:?}");
}

fn after(prev: &str) -> WordContext {
    WordContext {
        previous_word: Some(prev.into()),
        ..WordContext::default()
    }
}

#[test]
fn possessives_of_known_words_are_kept() {
    let eng = engine_with(&["en-US", "en-US-tech", "hi-Latn"]);
    for typed in [
        "user's",
        "owners'",
        "application's",
        "creators'",
        "repo's",
        "user\u{2019}s",
    ] {
        let d = eng.evaluate_word(typed, &after("the"));
        assert_eq!(d.replacement, None, "{typed}: {d:?}");
    }
}

#[test]
fn real_word_typos_are_fixed_only_where_the_previous_word_rules_them_out() {
    let eng = engine_with(&["en-US", "hi-Latn"]);
    // `number off` is no English phrase while `number of` is a very common one.
    let d = eng.evaluate_word("off", &after("number"));
    assert_eq!(d.replacement.as_deref(), Some("of"), "{d:?}");
    assert_eq!(d.rule_id.as_deref(), Some("ctx:real_word"));
    // Listed phrases, the commonest words, no English word before, and the careful level stay.
    for (prev, typed) in [
        ("turn", "off"),
        ("one", "off"),
        ("work", "no"),
        ("abhi", "off"),
    ] {
        let d = eng.evaluate_word(typed, &after(prev));
        assert_eq!(d.replacement, None, "{prev} {typed}: {d:?}");
    }
    let d = eng.evaluate_word("off", &WordContext::default());
    assert_eq!(d.replacement, None, "{d:?}");
    let d = eng.evaluate_word("off", &after("number."));
    assert_eq!(d.replacement, None, "a full stop ends the context: {d:?}");
    let careful = engine_with_level(&["en-US"], Aggressiveness::Conservative);
    let d = careful.evaluate_word("off", &after("number"));
    assert_eq!(d.replacement, None, "{d:?}");
}
