//! CLI side of the optional AutoHotkey integration: the `ahk` switch and the `remote` client.

use ac_cli::{run_command, run_remote, CliArgs, Commands};
use ac_service::AppService;
use ac_storage::{AppConfig, PortablePaths};
use clap::Parser;

fn parse(args: &[&str]) -> Commands {
    let mut v = vec!["AutoCorrect"];
    v.extend_from_slice(args);
    CliArgs::try_parse_from(v)
        .expect("parses")
        .command
        .expect("a command")
}

#[test]
fn ahk_switch_is_off_by_default_and_toggles_on_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let svc = AppService::open(PortablePaths::from_root(dir.path())).unwrap();
    assert!(!svc.config.read().integrations.ahk_enabled);
    assert_eq!(run_command(&svc, parse(&["ahk"]), true), 0);
    assert_eq!(run_command(&svc, parse(&["ahk", "status"]), false), 0);
    assert!(
        !svc.config.read().integrations.ahk_enabled,
        "status changes nothing"
    );

    // Combine with other switches: they must be untouched by the AHK switch and vice versa.
    assert_eq!(run_command(&svc, parse(&["toggle", "off"]), true), 0);
    assert_eq!(run_command(&svc, parse(&["suggestions", "on"]), true), 0);
    assert_eq!(run_command(&svc, parse(&["ahk", "on"]), true), 0);
    {
        let c = svc.config.read();
        assert!(c.integrations.ahk_enabled);
        assert!(!c.general.enabled);
        assert!(c.engine.suggestions_enabled);
    }
    assert_eq!(run_command(&svc, parse(&["toggle", "on"]), true), 0);
    assert_eq!(run_command(&svc, parse(&["suggestions", "off"]), true), 0);
    assert!(svc.config.read().integrations.ahk_enabled);
    assert_eq!(run_command(&svc, parse(&["ahk", "off"]), true), 0);
    assert_eq!(*svc.config.read(), {
        let mut d = AppConfig::default();
        d.general.first_run_prompt_completed = svc.config.read().general.first_run_prompt_completed;
        d
    });

    // Persisted: a fresh service (another process) sees the same value.
    assert_eq!(run_command(&svc, parse(&["ahk", "on"]), true), 0);
    svc.shutdown();
    let again = AppService::open(PortablePaths::from_root(dir.path())).unwrap();
    assert!(again.config.read().integrations.ahk_enabled);
    again.shutdown();
}

#[test]
fn ahk_rejects_bad_values_without_changing_anything() {
    let dir = tempfile::tempdir().unwrap();
    let svc = AppService::open(PortablePaths::from_root(dir.path())).unwrap();
    for bad in ["maybe", "", "onn", "ON;rm"] {
        assert_eq!(run_command(&svc, parse(&["ahk", bad]), true), 2, "{bad:?}");
    }
    assert!(!svc.config.read().integrations.ahk_enabled);
}

#[test]
fn remote_validates_locally_before_touching_any_pipe() {
    // Unknown verbs, extra words and flag-like sections never leave the process: exit code 2.
    for args in [
        vec!["type".to_string(), "hello".to_string()],
        vec!["run".to_string()],
        vec!["ping".to_string(), "x".to_string()],
        vec!["settings".to_string(), "--portable-root".to_string()],
        vec!["status\u{0}".to_string()],
    ] {
        assert_eq!(run_remote(&args, 200, true), 2, "{args:?}");
    }
}

#[test]
fn remote_without_a_running_instance_reports_not_reachable() {
    // No instance runs in the test process. On Windows the pipe is absent (7); elsewhere the
    // channel is unsupported (also 7). Either way: a clear error, no hang.
    let t = std::time::Instant::now();
    assert_eq!(run_remote(&["ping".to_string()], 300, true), 7);
    assert!(t.elapsed() < std::time::Duration::from_secs(3));
}

#[test]
fn remote_and_ahk_parse_with_their_documented_shapes() {
    assert!(matches!(parse(&["ahk"]), Commands::Ahk { state: None }));
    assert!(matches!(
        parse(&["ahk", "on"]),
        Commands::Ahk { state: Some(_) }
    ));
    match parse(&["remote", "settings", "languages", "--timeout-ms", "500"]) {
        Commands::Remote {
            command,
            timeout_ms,
        } => {
            assert_eq!(command, vec!["settings", "languages"]);
            assert_eq!(timeout_ms, 500);
        }
        other => panic!("{other:?}"),
    }
    assert!(CliArgs::try_parse_from(["AutoCorrect", "remote"]).is_err());
    assert!(CliArgs::try_parse_from(["AutoCorrect", "remote", "a", "b", "c"]).is_err());
}
