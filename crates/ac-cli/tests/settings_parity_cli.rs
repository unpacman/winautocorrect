//! CLI parity with the Settings window: generic `config set`, program exclusions,
//! shortcuts, diagnostics and the personal-dictionary list. Every change must persist,
//! validate first (nothing changes on error), and leave unrelated settings untouched.

use ac_cli::{run_command, CliArgs, Commands};
use ac_service::AppService;
use ac_storage::{AppCompatMode, AppConfig, PortablePaths, ThemeMode};
use clap::{CommandFactory, Parser};

fn parse(args: &[&str]) -> Commands {
    let mut v = vec!["AutoCorrect"];
    v.extend_from_slice(args);
    CliArgs::try_parse_from(v)
        .expect("parses")
        .command
        .expect("a command")
}

fn open(dir: &std::path::Path) -> std::sync::Arc<AppService> {
    AppService::open(PortablePaths::from_root(dir)).unwrap()
}

#[test]
fn config_set_changes_one_value_and_validates() {
    let dir = tempfile::tempdir().unwrap();
    let svc = open(dir.path());
    let before = svc.config.read().clone();
    assert_eq!(
        run_command(
            &svc,
            parse(&["config", "set", "appearance.theme", "dark"]),
            true
        ),
        0
    );
    assert_eq!(
        run_command(
            &svc,
            parse(&["config", "set", "engine.suggestions_enabled", "true"]),
            true
        ),
        0
    );
    assert_eq!(
        run_command(
            &svc,
            parse(&["config", "set", "resources.memory_threshold_percent", "80"]),
            true
        ),
        0
    );
    {
        let c = svc.config.read();
        assert_eq!(c.appearance.theme, ThemeMode::Dark);
        assert!(c.engine.suggestions_enabled);
        assert_eq!(c.resources.memory_threshold_percent, 80);
        // Untouched.
        assert_eq!(c.compatibility, before.compatibility);
        assert_eq!(c.shortcuts, before.shortcuts);
    }
    let snapshot = svc.config.read().clone();
    for bad in [
        vec!["config", "set", "appearance.font_scale", "9"],
        vec!["config", "set", "engine.suggestions_enabled", "yes"],
        vec!["config", "set", "appearance.theme", "purple"],
        vec!["config", "set", "no.such.key", "1"],
        vec!["config", "set", "schema_version", "1"],
        vec!["config", "set", "compatibility", "{}"],
        vec!["config", "set", "shortcuts.open_settings", "F5"],
        vec![
            "config",
            "set",
            "compatibility.excluded_exes",
            "[\"..\\\\evil\"]",
        ],
    ] {
        assert_ne!(run_command(&svc, parse(&bad), true), 0, "{bad:?}");
        assert_eq!(*svc.config.read(), snapshot, "{bad:?} must change nothing");
    }
    assert_eq!(
        run_command(&svc, parse(&["config", "get", "appearance.theme"]), true),
        0
    );
    assert_ne!(
        run_command(&svc, parse(&["config", "get", "nope"]), true),
        0
    );
    svc.shutdown();
    let again = open(dir.path());
    assert_eq!(again.config.read().appearance.theme, ThemeMode::Dark);
    again.shutdown();
}

#[test]
fn apps_commands_edit_exclusions_and_per_program_modes() {
    let dir = tempfile::tempdir().unwrap();
    let svc = open(dir.path());
    assert_eq!(
        run_command(
            &svc,
            parse(&["apps", "exclude", r"C:\Tools\Notepad.EXE"]),
            true
        ),
        0
    );
    assert_eq!(
        run_command(&svc, parse(&["apps", "exclude", "notepad"]), true),
        0
    );
    assert_eq!(
        run_command(&svc, parse(&["apps", "set", "code", "full"]), true),
        0
    );
    assert_eq!(
        run_command(&svc, parse(&["apps", "rdp", "conservative"]), true),
        0
    );
    {
        let c = svc.config.read();
        assert_eq!(
            c.compatibility.excluded_exes,
            vec!["notepad.exe".to_string()]
        );
        assert_eq!(
            c.compatibility.exe_overrides.get("code.exe"),
            Some(&AppCompatMode::Full)
        );
        assert_eq!(c.compatibility.rdp_vm_mode, AppCompatMode::Conservative);
    }
    // The compatibility manager uses them immediately.
    let win = ac_os::traits::ActiveWindowInfo {
        process_name: "notepad.exe".into(),
        ..Default::default()
    };
    let d = svc.compat.evaluate(&win, &svc.config.read().compatibility);
    assert!(!d.allows_autocorrect());
    assert_ne!(
        run_command(&svc, parse(&["apps", "set", "x.exe", "sometimes"]), true),
        0
    );
    assert_ne!(
        run_command(&svc, parse(&["apps", "exclude", "a*b.exe"]), true),
        0
    );
    assert_eq!(
        run_command(&svc, parse(&["apps", "include", "notepad.exe"]), true),
        0
    );
    assert_eq!(
        run_command(&svc, parse(&["apps", "include", "code.exe"]), true),
        0
    );
    assert_eq!(run_command(&svc, parse(&["apps", "list"]), true), 0);
    let c = svc.config.read();
    assert!(c.compatibility.excluded_exes.is_empty() && c.compatibility.exe_overrides.is_empty());
}

#[test]
fn shortcuts_can_be_listed_changed_and_switched_off() {
    let dir = tempfile::tempdir().unwrap();
    let svc = open(dir.path());
    assert_eq!(run_command(&svc, parse(&["shortcuts", "list"]), true), 0);
    assert_eq!(
        run_command(
            &svc,
            parse(&["shortcuts", "set", "undo", "ctrl+shift+f9"]),
            true
        ),
        0
    );
    assert_eq!(
        svc.config.read().shortcuts.undo_last_correction,
        "Ctrl+Shift+F9"
    );
    assert_eq!(
        run_command(&svc, parse(&["shortcuts", "set", "pause", "off"]), true),
        0
    );
    assert_eq!(svc.config.read().shortcuts.pause_current_app, "");
    let snap = svc.config.read().clone();
    for bad in [
        vec!["shortcuts", "set", "undo", "Ctrl+Alt+Z"], // AltGr+Z
        vec!["shortcuts", "set", "undo", "Ctrl+Alt+Shift+A"], // same as toggle
        vec!["shortcuts", "set", "undo", "Ctrl+1"],     // reserved for suggestions
        vec!["shortcuts", "set", "undo", "Q"],          // would block typing
        vec!["shortcuts", "set", "nope", "Ctrl+Shift+F1"],
    ] {
        assert_ne!(run_command(&svc, parse(&bad), true), 0, "{bad:?}");
        assert_eq!(*svc.config.read(), snap);
    }
}

#[test]
fn old_ctrl_alt_z_undo_default_is_migrated_on_load() {
    let dir = tempfile::tempdir().unwrap();
    let svc = open(dir.path());
    let path = svc.paths.settings_file();
    svc.shutdown();
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["shortcuts"]["undo_last_correction"] = "Ctrl+Alt+Z".into();
    std::fs::write(&path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    let cfg = AppConfig::load_from_path(&path).expect("old settings still load");
    assert_eq!(cfg.shortcuts.undo_last_correction, "Ctrl+Alt+Shift+Z");
}

#[test]
fn diagnostics_switch_and_personal_dictionary_list() {
    let dir = tempfile::tempdir().unwrap();
    let svc = open(dir.path());
    assert!(!svc.config.read().diagnostics.enabled);
    assert_eq!(run_command(&svc, parse(&["diagnostics", "on"]), true), 0);
    assert!(svc.config.read().diagnostics.enabled);
    assert!(svc.diagnostics.lock().is_enabled());
    assert_eq!(run_command(&svc, parse(&["diagnostics", "off"]), true), 0);
    assert!(!svc.diagnostics.lock().is_enabled());

    assert_eq!(
        run_command(&svc, parse(&["dict", "add-exception", "Zorblax"]), true),
        0
    );
    assert_eq!(run_command(&svc, parse(&["dict", "list"]), true), 0);
    assert_eq!(svc.personal_dictionary().1.len(), 1);
    assert_eq!(
        run_command(&svc, parse(&["dict", "remove-exception", "zorblax"]), true),
        0
    );
    assert!(svc.personal_dictionary().1.is_empty());
}

#[test]
fn every_command_and_option_has_help_text() {
    let cmd = CliArgs::command();
    let mut missing = Vec::new();
    fn walk(c: &clap::Command, path: String, missing: &mut Vec<String>) {
        for a in c.get_arguments() {
            let id = a.get_id().as_str();
            if matches!(id, "help" | "version" | "json" | "portable_root") {
                continue;
            }
            if a.get_help().is_none() && a.get_long_help().is_none() && !a.is_positional() {
                missing.push(format!("{path} --{id}"));
            }
        }
        for s in c.get_subcommands() {
            if s.get_name() == "help" {
                continue;
            }
            if s.get_about().is_none() {
                missing.push(format!("{path} {} (no description)", s.get_name()));
            }
            walk(s, format!("{path} {}", s.get_name()), missing);
        }
    }
    walk(&cmd, "AutoCorrect".into(), &mut missing);
    assert!(missing.is_empty(), "missing help:\n{}", missing.join("\n"));
}
