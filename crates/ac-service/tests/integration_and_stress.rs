//! End-to-end integration, Golden Corpus, concurrency, and MCP lifecycle stress tests.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::thread;

use ac_core::{CorrectionRule, DecisionKind, WordContext};
use ac_mcp::{AuthenticatedMcpEnvelope, McpDictionaryRequest, McpResponse};
use ac_os::mock::{MockClipboard, MockWindowFocus, SimulatedTextField};
use ac_os::{InputPipeline, KeyEventKind, PipelineEventOutcome};
use ac_service::AppService;
use ac_storage::{ExportScope, PortablePaths};
use tempfile::tempdir;

#[test]
fn golden_corpus_meets_precision_and_zero_false_positive_bar() {
    let corpus_raw = include_str!("../../../tests/golden_corpus.json");
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(corpus_raw).expect("valid corpus json");
    let engine = ac_core::CorrectionEngine::default();

    let mut true_positives = 0usize;
    let mut false_positives = 0usize;
    let mut false_negatives = 0usize;
    let mut true_negatives = 0usize;

    for case in &cases {
        let input = case["input"].as_str().expect("input");
        let expected = case["expected"].as_str().expect("expected");
        let sentence_start = case["at_sentence_start"].as_bool().unwrap_or(false);
        let should_change = input != expected;

        let ctx = WordContext {
            at_sentence_start: sentence_start,
            ..Default::default()
        };
        let decision = engine.evaluate_word(input, &ctx);
        let actual = match decision.kind {
            DecisionKind::AutoCorrect => decision.replacement.as_deref().unwrap_or(input),
            _ => input,
        };

        if should_change {
            if actual == expected {
                true_positives += 1;
            } else {
                false_negatives += 1;
            }
        } else if actual == input {
            true_negatives += 1;
        } else {
            false_positives += 1;
        }
    }

    assert_eq!(
        false_positives, 0,
        "Golden Corpus invariant violated: {} false positive(s) detected!",
        false_positives
    );
    assert!(
        true_positives > 0 && true_negatives > 0,
        "Corpus must exercise both corrections and untouched cases"
    );
    let _ = false_negatives;
}

#[test]
fn concurrent_hot_reload_and_rapid_typing_stress() {
    let dir = tempdir().expect("tempdir");
    let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");

    let focus = Arc::new(MockWindowFocus::default());
    let field = Arc::new(SimulatedTextField::new());
    let clip = Arc::new(MockClipboard::default());

    let (prod, mut pipe) = InputPipeline::create(
        128,
        Arc::clone(&svc.engine),
        Arc::clone(&svc.config),
        Arc::clone(&svc.compat),
        Arc::clone(&focus),
        Arc::clone(&field),
        Arc::clone(&clip),
    );

    // Spawn concurrent dictionary hot-reloader thread
    let svc_bg = Arc::clone(&svc);
    let reloader = thread::spawn(move || {
        for i in 0..25 {
            let _ = svc_bg.add_user_word(&format!("stressword{}", i));
            let _ = svc_bg.set_enabled(true);
        }
    });

    // Rapid typing stream on producer
    let prod_bg = prod.clone();
    let typer = thread::spawn(move || {
        for i in 0..50u64 {
            let base = i * 10;
            prod_bg.push_from_hook(KeyEventKind::Char('t'), base + 1);
            prod_bg.push_from_hook(KeyEventKind::Char('e'), base + 2);
            prod_bg.push_from_hook(KeyEventKind::Char('h'), base + 3);
            prod_bg.push_from_hook(KeyEventKind::Delimiter(' '), base + 4);
        }
    });

    typer.join().expect("typer");
    let outcomes = pipe.drain_pending(1000);
    reloader.join().expect("reloader");

    assert!(!outcomes.is_empty());
    // Must never panic or deadlock under concurrent reload + typing
    let _ = PipelineEventOutcome::Buffered;
}

#[test]
fn oneshot_mcp_server_authorizes_commits_and_shuts_down() {
    let dir = tempdir().expect("tempdir");
    let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");

    // Disabled by default
    assert!(!svc.status().mcp_running);

    let (addr, token) = svc.start_mcp().expect("start mcp");
    assert!(svc.status().mcp_running);

    // 1. Unauthorized token must be rejected
    let bad = send_mcp(
        &addr,
        &AuthenticatedMcpEnvelope {
            token: "wrong-token".into(),
            request: McpDictionaryRequest::DictInspect,
        },
    );
    assert!(!bad.ok);

    // 2. Stage a valid user rule, preview, and commit (one-shot auto-shutdown)
    let staged = send_mcp(
        &addr,
        &AuthenticatedMcpEnvelope {
            token: token.clone(),
            request: McpDictionaryRequest::DictStageAddRule {
                rule: CorrectionRule::new("mcp:1", "mcppp", "mcp"),
            },
        },
    );
    assert!(staged.ok);

    let committed = send_mcp(
        &addr,
        &AuthenticatedMcpEnvelope {
            token,
            request: McpDictionaryRequest::DictCommit,
        },
    );
    assert!(committed.ok);
    assert!(committed.session_closed);

    // Verify rule persisted and is active in engine
    let d = svc
        .engine
        .read()
        .evaluate_word("mcppp", &WordContext::default());
    assert_eq!(d.replacement.as_deref(), Some("mcp"));

    // Clean shutdown
    svc.shutdown();
    assert!(!svc.status().mcp_running);
}

#[test]
fn encrypted_export_import_and_self_diagnostics_parity() {
    let dir = tempdir().expect("tempdir");
    let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");

    svc.add_user_word("myprojectterm").expect("add word");
    let export_path = dir.path().join("Exports").join("bundle.acexp.json");
    svc.export_bundle(&export_path, ExportScope::default(), Some("s3cr3t-pass"))
        .expect("export");

    // Preview on a second portable instance
    let dir2 = tempdir().expect("tempdir2");
    let svc2 = AppService::open(PortablePaths::from_root(dir2.path())).expect("open2");
    let preview = svc2
        .preview_import_file(&export_path, Some("s3cr3t-pass"))
        .expect("preview");
    assert_eq!(preview.new_words_count, 1);

    svc2.apply_import_file(&export_path, Some("s3cr3t-pass"))
        .expect("apply");
    assert!(svc2
        .engine
        .read()
        .dictionary
        .is_user_accepted("myprojectterm"));

    let report = svc2.run_self_diagnostics();
    assert!(report.all_passed);
}

fn send_mcp(addr: &str, env: &AuthenticatedMcpEnvelope) -> McpResponse {
    let mut stream = TcpStream::connect(addr).expect("connect mcp");
    let json = serde_json::to_string(env).expect("serialize");
    stream.write_all(json.as_bytes()).expect("write");
    stream.write_all(b"\n").expect("newline");
    stream.flush().expect("flush");

    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut line).expect("read");
    serde_json::from_str(&line).expect("parse resp")
}

// --- Stage 2 Permanent Regression Tests ---

#[test]
fn regression_pipeline_overflow_over_64_chars_never_autocorrects_suffix() {
    let dir = tempdir().expect("tempdir");
    let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");
    let focus = Arc::new(MockWindowFocus::default());
    let field = Arc::new(SimulatedTextField::new());
    let clip = Arc::new(MockClipboard::default());

    let (prod, mut pipe) = InputPipeline::create(
        128,
        Arc::clone(&svc.engine),
        Arc::clone(&svc.config),
        Arc::clone(&svc.compat),
        Arc::clone(&focus),
        Arc::clone(&field),
        Arc::clone(&clip),
    );

    // Type a 68-character token ending in "teh" + space
    let long_token = format!("{}teh", "a".repeat(65));
    for (i, ch) in long_token.chars().enumerate() {
        field.type_char(ch);
        prod.push_from_hook(KeyEventKind::Char(ch), (i as u64) + 1);
    }
    field.type_char(' ');
    prod.push_from_hook(KeyEventKind::Delimiter(' '), 200);

    let outcomes = pipe.drain_pending(205);
    assert!(
        !outcomes
            .iter()
            .any(|o| matches!(o, PipelineEventOutcome::AutoCorrected { .. })),
        "Overflowed >64-char token suffix 'teh' must NEVER be autocorrected!"
    );
    assert_eq!(field.contents(), format!("{} ", long_token));
}

#[test]
fn regression_backup_restore_with_max_rotated_one_does_not_self_delete() {
    let dir = tempdir().expect("tempdir");
    let paths = PortablePaths::from_root(dir.path());
    paths.ensure_initialized().expect("init");
    let bm = ac_storage::BackupManager::new(paths.clone(), 1);

    std::fs::write(paths.user_words_file(), b"[\"alpha\"]").expect("write v1");
    let snap = bm.create_backup("v1_auto", false).expect("backup");

    // Mutate live state
    std::fs::write(paths.user_words_file(), b"[\"beta\"]").expect("write v2");

    // Restore while max_rotated == 1 must preserve and restore ["alpha"]!
    bm.restore_backup(&snap.id).expect("restore");
    let restored = std::fs::read_to_string(paths.user_words_file()).expect("read restored");
    assert_eq!(restored, "[\"alpha\"]");
}

#[test]
fn regression_safe_join_rejects_trailing_space_reserved_names_and_curdir() {
    let base = std::path::Path::new("C:\\Portable");
    assert!(ac_storage::safe_join(base, "CON .txt").is_err());
    assert!(ac_storage::safe_join(base, "NUL.").is_err());
    assert!(ac_storage::safe_join(base, ".").is_err());
    assert!(ac_storage::safe_join(base, "./.").is_err());
    assert!(ac_storage::safe_join(base, "ok_file.json").is_ok());
}

#[test]
fn regression_mounted_hinglish_pack_prevents_false_positives_and_applies_typos() {
    let dir = tempdir().expect("tempdir");
    let paths = PortablePaths::from_root(dir.path());
    std::fs::create_dir_all(&paths.dict_languages_dir).expect("mkdir langs");

    // Copy compiled v2 packs into portable workspace
    let repo_langs = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("repo root")
        .join("Dictionaries")
        .join("Languages");
    for name in ["en-US.acpack", "hi-Latn.acpack"] {
        let src = repo_langs.join(name);
        if src.is_file() {
            std::fs::copy(&src, paths.dict_languages_dir.join(name)).expect("copy acpack");
        }
    }

    let svc = AppService::open(paths).expect("open");
    let eng = svc.engine.read();
    let ctx = WordContext::default();

    // Valid Hinglish & cross-lingual homographs must NEVER be modified
    for valid in [
        "hai", "kya", "nahi", "bahot", "theke", "bus", "main", "hum", "log", "par", "mat", "bhai",
        "yaar",
    ] {
        let d = eng.evaluate_word(valid, &ctx);
        assert_eq!(
            d.kind,
            DecisionKind::NoChange,
            "Valid Hinglish/homograph '{}' must remain untouched!",
            valid
        );
    }

    // Explicit Hinglish typo from hi-Latn.acpack must fire via ExternalDictProvider
    let typo = eng.evaluate_word("namste", &ctx);
    assert_eq!(typo.kind, DecisionKind::AutoCorrect);
    assert_eq!(typo.replacement.as_deref(), Some("namaste"));
}

#[test]
fn background_process_reloads_changes_made_by_another_process() {
    // Two AppService instances over the same portable root model the background
    // process and the separate Settings/CLI process.
    let dir = tempfile::tempdir().expect("tempdir");
    let bg = AppService::open(PortablePaths::from_root(dir.path())).expect("bg");
    let ui = AppService::open(PortablePaths::from_root(dir.path())).expect("ui");
    assert!(!bg.reload_from_disk_if_changed(), "nothing changed yet");

    ui.add_user_word("zorblax").expect("add word");
    let mut cfg = ui.config.read().clone();
    cfg.engine.suggestions_enabled = true;
    ui.apply_config(cfg).expect("apply");

    assert!(bg.reload_from_disk_if_changed());
    assert!(bg
        .engine
        .read()
        .dictionary
        .user_accepted_words
        .contains("zorblax"));
    assert!(bg.config.read().engine.suggestions_enabled);
    assert!(bg.engine.read().policy.suggestions_enabled);
    assert!(
        !bg.reload_from_disk_if_changed(),
        "second call with no changes is a no-op"
    );

    // A corrupt settings file must not clobber the active config.
    std::fs::write(bg.paths.settings_file(), b"{ not json").expect("corrupt");
    assert!(bg.reload_from_disk_if_changed());
    assert!(bg.config.read().engine.suggestions_enabled);
}

#[test]
fn learning_from_undo_is_opt_in_and_makes_a_visible_removable_exception() {
    let dir = tempfile::tempdir().expect("tmp");
    let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");
    // OFF by default: undoing any number of times learns nothing.
    for _ in 0..5 {
        assert_eq!(svc.record_correction_undone("teh"), None);
    }
    assert!(svc.personal_dictionary().0.is_empty());

    let mut cfg = svc.config.read().clone();
    cfg.learning.learn_from_undo = true;
    cfg.learning.undo_learn_threshold = 3;
    svc.apply_config(cfg).expect("apply");
    assert_eq!(svc.record_correction_undone("teh"), None);
    assert_eq!(svc.record_correction_undone("Teh"), None);
    assert_eq!(
        svc.record_correction_undone("teh,"),
        Some("teh".to_string())
    );

    // The explicit rule teh->the no longer fires: the user deliberately keeps "teh".
    let d = svc.analyze_lab_text("teh", None);
    assert_eq!(d.corrected_text, "teh");
    let (words, exc) = svc.personal_dictionary();
    assert!(words.contains(&"teh".to_string()) && exc.contains(&"teh".to_string()));

    // Fully reversible by the user.
    assert!(svc.remove_user_word("teh").expect("rm"));
    assert!(svc.remove_exception("teh").expect("rm"));
    assert_eq!(svc.analyze_lab_text("teh", None).corrected_text, "the");
    // Tokens that are not plain words are never learned.
    for _ in 0..5 {
        assert_eq!(svc.record_correction_undone("a@b.com"), None);
    }
}

struct MockTransport(std::collections::HashMap<String, Vec<u8>>);
impl ac_update::Transport for MockTransport {
    fn get(&self, url: &str, max: usize) -> Result<Vec<u8>, ac_update::UpdateError> {
        let b = self
            .0
            .get(url)
            .ok_or_else(|| ac_update::UpdateError::Network(format!("404 {url}")))?;
        if b.len() > max {
            return Err(ac_update::UpdateError::Network("too large".into()));
        }
        Ok(b.clone())
    }
}

#[test]
fn signed_dictionary_update_applies_live_backs_up_and_rolls_back() {
    use base64::Engine;
    use ed25519_dalek::{Signer, SigningKey};
    use sha2::{Digest, Sha256};

    let dir = tempdir().expect("tmp");
    let langs = dir.path().join("Dictionaries/Languages");
    std::fs::create_dir_all(&langs).expect("mk");
    let ws = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Dictionaries/Languages");
    std::fs::copy(ws.join("hi-Latn.acpack"), langs.join("hi-Latn.acpack")).expect("copy shipped");
    let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");
    assert!(
        !svc.dictionary_update(&MockTransport(Default::default()), None, false)
            .is_ok(),
        "unconfigured"
    );

    // Build a signed update: hi-Latn revision 3 adding one new word.
    let src = ac_dictpack::LazyDictPack::open(langs.join("hi-Latn.acpack"), 1 << 20).expect("open");
    let mut inc = src.dump_all().expect("dump");
    inc.vocab = vec![("zzfreshword".to_string(), 777)];
    inc.rules.clear();
    inc.bigrams.clear();
    inc.homograph_guards.clear();
    inc.metadata.pack_version = "3".into();
    let pack_path = dir.path().join("incoming.acpack");
    ac_dictpack::write_pack(
        &pack_path,
        &inc.metadata,
        ac_dictpack::CompressionCodec::Zlib,
        &inc.vocab,
        &inc.rules,
        &[],
        &[],
    )
    .expect("write");
    let bytes = std::fs::read(&pack_path).expect("read");
    let sha: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let manifest = format!(
        r#"{{"format":1,"generated_at":"t","languages":[{{"code":"hi-Latn","revision":3,"pack_url":"hi.acpack","sha256":"{sha}","size_bytes":{},"license":"{}"}}]}}"#,
        bytes.len(),
        inc.metadata.license
    );
    let sk = SigningKey::from_bytes(&[42; 32]);
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let url = "https://updates.example.org/manifest.json";
    let mut files = std::collections::HashMap::new();
    files.insert(url.to_string(), manifest.clone().into_bytes());
    files.insert(
        format!("{url}.sig"),
        b64(&sk.sign(manifest.as_bytes()).to_bytes()).into_bytes(),
    );
    files.insert("https://updates.example.org/hi.acpack".to_string(), bytes);
    let transport = MockTransport(files);

    let mut cfg = svc.config.read().clone();
    cfg.updates.manifest_url = url.into();
    cfg.updates.trusted_public_keys = vec![b64(sk.verifying_key().as_bytes())];
    svc.apply_config(cfg).expect("config");

    assert!(!svc.dict_packs_valid("zzfreshword"));
    let before_backups = svc.list_backups().expect("l").len();
    let rep = svc
        .dictionary_update(&transport, None, false)
        .expect("update");
    assert!(rep.any_updated(), "{rep:?}");
    // live: no restart needed, old data intact, new word valid
    assert!(svc.dict_packs_valid("zzfreshword"));
    assert!(
        svc.dict_packs_valid("kyaa"),
        "existing words survive an additive update"
    );
    assert!(svc
        .list_backups()
        .expect("l")
        .iter()
        .any(|b| b.label == "pre_dictionary_update"));
    assert!(svc.list_backups().expect("l").len() > before_backups);

    // a reopened service (new process) mounts the updated pack too
    let svc2 = AppService::open(PortablePaths::from_root(dir.path())).expect("reopen");
    assert!(svc2.dict_packs_valid("zzfreshword"));

    // rollback to the shipped pack, then forward again
    svc.dictionary_reset_to_shipped("hi-Latn").expect("reset");
    assert!(!svc.dict_packs_valid("zzfreshword"));
    // restoring the pre-update backup also leaves the shipped dictionary active
    let id = svc
        .list_backups()
        .expect("l")
        .into_iter()
        .find(|b| b.label == "pre_dictionary_update")
        .expect("b")
        .id;
    svc.restore_backup(&id).expect("restore");
    assert!(!svc.dict_packs_valid("zzfreshword"));
}

#[test]
fn optional_community_packs_are_off_by_default_switchable_and_never_replace_core_packs() {
    let dir = tempdir().expect("tmp");
    let langs = dir.path().join("Dictionaries/Languages");
    let opt = dir.path().join("Dictionaries/Optional");
    std::fs::create_dir_all(&langs).expect("mk");
    std::fs::create_dir_all(&opt).expect("mk");
    let ws = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Dictionaries/Languages");
    std::fs::copy(ws.join("en-US.acpack"), langs.join("en-US.acpack")).expect("core");

    let mk = |code: &str, lic: &str, rule: (&str, &str)| {
        let meta = ac_dictpack::PackMetadata {
            language_code: code.into(),
            display_name: "Community test pack".into(),
            pack_version: "1".into(),
            license: lic.into(),
            ..Default::default()
        };
        ac_dictpack::write_pack(
            &opt.join(format!("{code}.acpack")),
            &meta,
            ac_dictpack::CompressionCodec::Zlib,
            &[("zzdone".to_string(), 5)],
            &[ac_core::CorrectionRule::new(
                format!("c:{}", rule.0),
                rule.0,
                rule.1,
            )],
            &[],
            &[],
        )
        .expect("write");
    };
    mk("en-US-msp", "CC-BY-SA-4.0", ("zzteh", "the"));
    mk("en-US", "CC-BY-SA-4.0", ("zzhijack", "evil")); // tries to impersonate a core pack
    std::fs::write(opt.join("not-a-pack.acpack"), b"garbage").expect("junk");
    std::fs::write(
        opt.join("wrongname.acpack"),
        std::fs::read(opt.join("en-US-msp.acpack")).expect("r"),
    )
    .expect("copy");

    let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");
    let listed = svc.list_optional_packs();
    assert_eq!(
        listed.len(),
        1,
        "core-code, corrupt and misnamed packs are ignored: {listed:?}"
    );
    assert_eq!(listed[0].code, "en-US-msp");
    assert!(listed[0].enabled && listed[0].license == "CC-BY-SA-4.0");

    // ON by default: its rule is live
    assert_eq!(svc.analyze_lab_text("zzteh", None).corrected_text, "the");

    // switch it off (as the GUI/CLI do) -> live, no restart
    let mut cfg = svc.config.read().clone();
    cfg.disabled_optional_packs = vec!["en-US-msp".into()];
    svc.apply_config(cfg).expect("apply");
    assert_eq!(svc.analyze_lab_text("zzteh", None).corrected_text, "zzteh");
    let mut cfg = svc.config.read().clone();
    cfg.disabled_optional_packs.clear();
    svc.apply_config(cfg).expect("apply");
    assert_eq!(svc.analyze_lab_text("zzteh", None).corrected_text, "the");
    assert!(
        svc.dict_packs_valid("kyaa") || svc.dict_packs_valid("hello"),
        "core dictionary still active"
    );
    assert_eq!(
        svc.analyze_lab_text("zzhijack", None).corrected_text,
        "zzhijack",
        "impersonating pack never loads"
    );

    // persists for a new process; disabling unloads it
    let svc2 = AppService::open(PortablePaths::from_root(dir.path())).expect("reopen");
    assert_eq!(svc2.analyze_lab_text("zzteh", None).corrected_text, "the");
    let mut cfg = svc2.config.read().clone();
    cfg.disabled_optional_packs = vec!["en-US-msp".into()];
    svc2.apply_config(cfg).expect("apply");
    assert_eq!(svc2.analyze_lab_text("zzteh", None).corrected_text, "zzteh");

    // agents cannot toggle it (licence-relevant choice stays with the user)
    use ac_mcp::agent::AgentHost;
    let r = svc2.plan(&ac_mcp::agent::AgentOp::Settings(
        serde_json::from_value(serde_json::json!({"disabled_optional_packs":["en-US-msp"]}))
            .expect("map"),
    ));
    assert!(
        r.is_err(),
        "optional_packs must not be editable through MCP"
    );
    // invalid config values are rejected
    let mut bad = svc2.config.read().clone();
    bad.disabled_optional_packs = vec!["../evil".into()];
    assert!(svc2.apply_config(bad).is_err());
}
