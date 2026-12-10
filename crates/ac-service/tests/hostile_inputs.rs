//! Hostile-input tests across the untrusted boundaries: the local MCP socket and import files.
//! Required behaviour: never panic, never hang, never mutate state on rejected input.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use ac_service::AppService;
use ac_storage::{ExportScope, PortablePaths};
use tempfile::tempdir;

fn send_raw(addr: &str, payload: &[u8]) -> String {
    let mut s = TcpStream::connect(addr).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(8))).ok();
    s.set_write_timeout(Some(Duration::from_secs(8))).ok();
    // The server may close early on oversized input; ignore write errors (reset by peer).
    let _ = s.write_all(payload);
    let _ = s.flush();
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn mcp_survives_oversized_malformed_unauthenticated_and_binary_requests() {
    let dir = tempdir().expect("tmp");
    let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");
    let limit = svc.config.read().mcp.max_request_bytes;
    let (addr, token) = svc.start_mcp().expect("start");

    // 1. Oversized line (limit + 4 KiB) is refused with a size error.
    let mut big = vec![b'a'; limit + 4096];
    big.push(b'\n');
    let r = send_raw(&addr, &big);
    assert!(
        r.is_empty() || r.contains("exceeded"),
        "oversized request must be refused, got: {r:.120}"
    );

    // 2. Malformed JSON.
    let r = send_raw(&addr, b"{ this is not json\n");
    assert!(r.is_empty() || r.contains("\"ok\":false"), "{r:.120}");

    // 3. Well-formed request with the WRONG token must be rejected and not close the session.
    let bad =
        serde_json::json!({"token": "not-the-token", "request": {"method": "dict_finish_session"}});
    let r = send_raw(&addr, format!("{bad}\n").as_bytes());
    assert!(r.contains("\"ok\":false"), "{r:.200}");
    assert!(!r.contains("\"session_closed\":true"), "{r:.200}");
    assert!(
        svc.status().mcp_running,
        "bad token must not end the session"
    );

    // 4. Empty token, missing fields, wrong types, deeply nested JSON.
    for payload in [
        "{\"token\":\"\",\"request\":{\"method\":\"dict_finish_session\"}}\n".to_string(),
        "{}\n".to_string(),
        "[]\n".to_string(),
        "null\n".to_string(),
        "{\"token\":42,\"request\":\"x\"}\n".to_string(),
        format!("{}{}\n", "[".repeat(50_000), "]".repeat(50_000)),
    ] {
        let r = send_raw(&addr, payload.as_bytes());
        assert!(!r.contains("\"session_closed\":true"), "{r:.200}");
    }

    // 5. Binary garbage / invalid UTF-8.
    let _ = send_raw(&addr, &[0xFF, 0xFE, 0x00, 0x80, 0xC3, 0x28, b'\n']);
    let _ = send_raw(&addr, &[0u8; 2048]);

    // 6. Connect-and-close without sending anything.
    drop(TcpStream::connect(&addr).expect("connect"));
    assert!(svc.status().mcp_running, "server must still be alive");

    // 7. After all abuse, a legitimate finish-session still works.
    let good = serde_json::json!({"token": token, "request": {"method": "dict_finish_session"}});
    let r = send_raw(&addr, format!("{good}\n").as_bytes());
    assert!(r.contains("\"session_closed\":true"), "{r:.200}");
    let _ = svc.stop_mcp();
}

fn state_fingerprint(svc: &AppService) -> (usize, usize, usize, String) {
    let st = svc.status();
    (
        st.user_words_count,
        st.user_rules_count,
        st.user_exceptions_count,
        serde_json::to_string(&*svc.config.read()).expect("cfg json"),
    )
}

#[test]
fn garbage_import_files_are_rejected_atomically_without_panics() {
    let dir = tempdir().expect("tmp");
    let svc = AppService::open(PortablePaths::from_root(dir.path())).expect("open");
    svc.add_user_word("keepme").expect("word");
    let before = state_fingerprint(&svc);

    // A valid export to truncate/corrupt.
    let good = dir.path().join("good.json");
    svc.export_bundle(
        &good,
        ExportScope {
            include_settings: true,
            include_user_words: true,
            include_user_rules: true,
            include_app_rules: true,
            include_exceptions: true,
        },
        None,
    )
    .expect("export");
    let good_bytes = std::fs::read(&good).expect("read");

    let mut cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", vec![]),
        (
            "random bytes",
            (0..4096u32)
                .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
                .collect(),
        ),
        ("not json", b"hello world".to_vec()),
        ("wrong schema", br#"{"foo": 1}"#.to_vec()),
        ("json array", b"[1,2,3]".to_vec()),
        (
            "deep nesting",
            format!("{}{}", "[".repeat(100_000), "]".repeat(100_000)).into_bytes(),
        ),
        (
            "truncated export",
            good_bytes[..good_bytes.len() / 2].to_vec(),
        ),
        ("utf8 bom only", vec![0xEF, 0xBB, 0xBF]),
    ];
    // Every 17th truncation point of the valid export.
    for cut in (1..good_bytes.len()).step_by(17) {
        cases.push(("truncation", good_bytes[..cut].to_vec()));
    }
    for (name, bytes) in cases {
        let p = dir.path().join("bad.json");
        std::fs::write(&p, &bytes).expect("write");
        // A truncated export can only be accepted if it is still a complete valid document.
        let preview = svc.preview_import_file(&p, None);
        let applied = svc.apply_import_file(&p, None);
        if preview.is_err() {
            assert!(
                applied.is_err(),
                "{name}: apply must fail when preview fails"
            );
            assert_eq!(
                state_fingerprint(&svc),
                before,
                "{name}: state must be untouched"
            );
        }
    }

    // Oversized file (over the bounded-read limit) is refused without loading it fully.
    let huge = dir.path().join("huge.json");
    {
        let mut f = std::fs::File::create(&huge).expect("create");
        let chunk = vec![b' '; 1 << 20];
        for _ in 0..40 {
            f.write_all(&chunk).expect("write");
        }
    }
    assert!(svc.preview_import_file(&huge, None).is_err());
    assert_eq!(state_fingerprint(&svc), before);

    // Missing file and a directory path.
    assert!(svc
        .preview_import_file(&dir.path().join("nope.json"), None)
        .is_err());
    assert!(svc.preview_import_file(dir.path(), None).is_err());
}
