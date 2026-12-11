use ac_mcp::agent::{
    AgentHost, AgentOp, AgentServer, Plan, SERVER_INSTRUCTIONS, SUPPORTED_VERSIONS,
};
use ac_service::AppService;
use ac_storage::PortablePaths;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::tempdir;

fn svc() -> (tempfile::TempDir, Arc<AppService>) {
    let d = tempdir().expect("tmp");
    let s = AppService::open(PortablePaths::from_root(d.path())).expect("open");
    (d, s)
}

fn rpc(server: &AgentServer, method: &str, params: Value) -> Value {
    let line = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}).to_string();
    serde_json::from_str(&server.handle(&line).expect("response")).expect("json")
}

fn call(server: &AgentServer, name: &str, args: Value) -> Value {
    let r = rpc(server, "tools/call", json!({"name":name,"arguments":args}));
    r["result"].clone()
}

fn sc(r: &Value) -> &Value {
    &r["structuredContent"]
}

fn mcp_backups(s: &AppService) -> Vec<String> {
    s.list_backups()
        .expect("l")
        .into_iter()
        .filter(|b| b.label.starts_with("mcp:"))
        .map(|b| b.id)
        .collect()
}

#[test]
fn server_describes_itself_for_old_and_new_protocol_revisions() {
    let (_d, s) = svc();
    let server = AgentServer::new(s.as_ref(), "test");
    // legacy handshake: negotiates and delivers instructions
    let r = rpc(
        &server,
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"x","version":"1"}}),
    );
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(r["result"]["instructions"], SERVER_INSTRUCTIONS);
    assert!(r["result"]["instructions"]
        .as_str()
        .expect("s")
        .contains("autocorrect_get_started"));
    // unknown requested version -> server proposes its newest legacy version
    let r = rpc(
        &server,
        "initialize",
        json!({"protocolVersion":"1999-01-01"}),
    );
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
    // stateless 2026 flow
    let r = rpc(&server, "server/discover", json!({}));
    assert_eq!(
        r["result"]["supportedVersions"]
            .as_array()
            .expect("a")
            .len(),
        SUPPORTED_VERSIONS.len()
    );
    assert_eq!(r["result"]["resultType"], "complete");
    assert!(r["result"]["ttlMs"].is_number() && r["result"]["cacheScope"].is_string());
    assert_eq!(
        r["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "winautocorrect"
    );
    // per-request unsupported version -> -32022
    let r = rpc(
        &server,
        "tools/list",
        json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2031-01-01"}}),
    );
    assert_eq!(r["error"]["code"], -32022);
    // notifications get no reply; junk is handled
    assert!(server
        .handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
        .is_none());
    assert_eq!(
        serde_json::from_str::<Value>(&server.handle("not json").expect("r")).expect("j")["error"]
            ["code"],
        -32700
    );
    assert_eq!(
        serde_json::from_str::<Value>(&server.handle("[1,2]").expect("r")).expect("j")["error"]
            ["code"],
        -32600
    );
    assert_eq!(
        rpc(&server, "nope/method", json!({}))["error"]["code"],
        -32601
    );

    // tools: deterministic, annotated, schemas present
    let t1 = rpc(&server, "tools/list", json!({}));
    let t2 = rpc(&server, "tools/list", json!({}));
    assert_eq!(
        t1["result"]["tools"], t2["result"]["tools"],
        "deterministic order"
    );
    let tools = t1["result"]["tools"].as_array().expect("tools");
    assert!(tools.len() >= 13);
    for t in tools {
        assert!(t["description"].as_str().expect("d").len() > 20, "{t}");
        assert_eq!(t["inputSchema"]["type"], "object");
        assert!(
            t["annotations"]["readOnlyHint"].is_boolean()
                && t["annotations"]["destructiveHint"].is_boolean()
        );
    }
    // read-only tools are flagged read-only; mutating ones are not
    let ro = |n: &str| {
        tools.iter().find(|t| t["name"] == n).expect("tool")["annotations"]["readOnlyHint"].clone()
    };
    assert_eq!(ro("autocorrect_get_started"), true);
    assert_eq!(ro("autocorrect_add_words"), false);
    assert_eq!(ro("autocorrect_update_settings"), false);

    // resources: guides are readable; unknown -> -32602
    let res = rpc(&server, "resources/list", json!({}));
    assert!(res["result"]["resources"]
        .as_array()
        .expect("r")
        .iter()
        .any(|r| r["uri"] == "autocorrect://guide/safety"));
    let g = rpc(
        &server,
        "resources/read",
        json!({"uri":"autocorrect://guide/overview"}),
    );
    assert!(g["result"]["contents"][0]["text"]
        .as_str()
        .expect("t")
        .contains("never changing a correct word"));
    assert_eq!(
        rpc(
            &server,
            "resources/read",
            json!({"uri":"autocorrect://nope"})
        )["error"]["code"],
        -32602
    );
    let st = rpc(
        &server,
        "resources/read",
        json!({"uri":"autocorrect://state/status"}),
    );
    assert!(st["result"]["contents"][0]["text"]
        .as_str()
        .expect("t")
        .contains("autocorrect_enabled"));

    // prompts
    let p = rpc(&server, "prompts/list", json!({}));
    assert!(p["result"]["prompts"]
        .as_array()
        .expect("p")
        .iter()
        .any(|x| x["name"] == "update_dictionaries"));
    let g = rpc(
        &server,
        "prompts/get",
        json!({"name":"add_my_vocabulary","arguments":{"words":"Zorblax"}}),
    );
    assert!(g["result"]["messages"][0]["content"]["text"]
        .as_str()
        .expect("t")
        .contains("Zorblax"));

    // get_started carries the whole guide + live state
    let gs = call(&server, "autocorrect_get_started", json!({}));
    assert!(sc(&gs)["safety_rules"]
        .as_str()
        .expect("s")
        .contains("DO NOT"));
    assert!(sc(&gs)["current_status"]["languages"].is_array());
}

#[test]
fn additive_changes_back_up_first_noops_do_not_and_retention_is_rolling() {
    let (_d, s) = svc();
    let server = AgentServer::new(s.as_ref(), "test");
    assert_eq!(
        s.config.read().mcp.backups_to_keep,
        4,
        "default retention is 4"
    );
    s.add_user_word("existingword").expect("w");

    let r = call(
        &server,
        "autocorrect_add_words",
        json!({"words":["Zorblax","existingword","a@b.com"]}),
    );
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(sc(&r)["applied"], true);
    let backup_id = sc(&r)["backup_id"].as_str().expect("id").to_string();
    assert!(backup_id.starts_with("manual_"));
    assert_eq!(
        sc(&r)["result"]["added"],
        json!(["zorblax"]),
        "existing skipped, e-mail rejected"
    );
    assert_eq!(mcp_backups(&s).len(), 1);
    let (words, exc) = s.personal_dictionary();
    assert!(words.contains(&"zorblax".to_string()) && exc.contains(&"zorblax".to_string()));
    assert!(
        words.contains(&"existingword".to_string()),
        "pre-existing data intact"
    );

    // no-op call: nothing changes, NO new backup (agent loops cannot evict real backups)
    let r = call(
        &server,
        "autocorrect_add_words",
        json!({"words":["zorblax"]}),
    );
    assert_eq!(sc(&r)["changes"], 0);
    assert_eq!(mcp_backups(&s).len(), 1);

    // rolling retention: 8 more real changes keep only the newest 4 MCP backups
    for i in 0..8 {
        let w = format!("vocab{}", "x".repeat(i + 1));
        let r = call(&server, "autocorrect_add_words", json!({"words":[w]}));
        assert_eq!(sc(&r)["applied"], true, "{r}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let kept = mcp_backups(&s);
    assert_eq!(kept.len(), 4, "{kept:?}");
    assert!(!kept.contains(&backup_id), "oldest backup was removed");

    // user-configurable: lower the limit through the settings tool -> pruned on next change
    let r = call(
        &server,
        "autocorrect_update_settings",
        json!({"changes":{"mcp.backups_to_keep":2},"apply":true}),
    );
    assert_eq!(sc(&r)["applied"], true, "{r}");
    assert_eq!(mcp_backups(&s).len(), 2);

    // one-click style restore returns to the state before the latest agent change
    let latest = s
        .list_backups()
        .expect("l")
        .into_iter()
        .find(|b| b.label.starts_with("mcp:"))
        .expect("b");
    let r = call(
        &server,
        "autocorrect_restore_backup",
        json!({"backup_id": latest.id.clone()}),
    );
    assert_eq!(sc(&r)["applied"], false, "restore previews by default");
    let r = call(
        &server,
        "autocorrect_restore_backup",
        json!({"backup_id": latest.id,"apply":true}),
    );
    assert_eq!(sc(&r)["applied"], true, "{r}");
    assert_eq!(
        s.config.read().mcp.backups_to_keep,
        4,
        "settings restored to before the change"
    );
}

#[test]
fn settings_preview_by_default_protected_keys_rejected_and_custom_settings_preserved() {
    let (_d, s) = svc();
    let server = AgentServer::new(s.as_ref(), "test");
    // a custom user setting the agent knows nothing about
    let mut cfg = s.config.read().clone();
    cfg.resources.memory_threshold_percent = 61;
    cfg.engine.min_fuzzy_word_len = 6;
    s.apply_config(cfg).expect("custom");
    let before = s.config.read().clone();

    let r = call(
        &server,
        "autocorrect_update_settings",
        json!({"changes":{"aggressiveness":"aggressive"}}),
    );
    assert_eq!(sc(&r)["applied"], false);
    assert_eq!(sc(&r)["preview"]["will_change"][0]["after"], "aggressive");
    assert_eq!(*s.config.read(), before, "preview changes nothing");
    assert_eq!(mcp_backups(&s).len(), 0, "preview takes no backup");

    // protected / unknown / invalid keys are rejected loudly (never silently ignored)
    for bad in [
        json!({"updates.manifest_url":"https://evil.example/m.json"}),
        json!({"updates.trusted_public_keys":["AAAA"]}),
        json!({"compatibility.anything":true}),
        json!({"resources.memory_threshold_percent":5}),
        json!({"aggressiveness":"reckless"}),
        json!({"enabled":"yes"}),
    ] {
        let r = call(
            &server,
            "autocorrect_update_settings",
            json!({"changes":bad,"apply":true}),
        );
        assert_eq!(r["isError"], true, "{bad}");
    }
    assert_eq!(*s.config.read(), before);
    assert_eq!(mcp_backups(&s).len(), 0);

    let r = call(
        &server,
        "autocorrect_update_settings",
        json!({"changes":{"aggressiveness":"aggressive","learning.learn_from_undo":true},"apply":true}),
    );
    assert_eq!(sc(&r)["applied"], true, "{r}");
    let after = s.config.read().clone();
    assert_eq!(
        after.engine.aggressiveness,
        ac_core::Aggressiveness::Aggressive
    );
    assert!(after.learning.learn_from_undo);
    // the user's other customisations survived the patch
    assert_eq!(after.resources.memory_threshold_percent, 61);
    assert_eq!(after.compatibility, before.compatibility);
    assert_eq!(mcp_backups(&s).len(), 1);
}

#[test]
fn rules_merge_without_overwriting_and_never_shadow_valid_words() {
    let (_d, s) = svc();
    let server = AgentServer::new(s.as_ref(), "test");
    s.add_user_rule(ac_core::CorrectionRule::new("u1", "omw", "on my way"))
        .expect("rule");
    let r = call(
        &server,
        "autocorrect_add_rules",
        json!({"rules":[
            {"from":"omw","to":"oh my word"},      // conflicts with the user's rule
            {"from":"house","to":"home"},          // valid word: would damage correct text
            {"from":"btw","to":"by the way"},      // fine
            {"from":"btw2","to":"btw2"}            // identity
        ]}),
    );
    assert_eq!(r["isError"], false, "{r}");
    let res = &sc(&r)["result"];
    assert_eq!(res["added"], json!(["btw"]));
    assert_eq!(res["skipped_or_conflicting"][0]["from"], "omw");
    let rule = s
        .engine
        .read()
        .dictionary
        .user_rules
        .iter()
        .find(|r| r.source == "omw")
        .cloned()
        .expect("kept");
    assert_eq!(
        rule.replacement, "on my way",
        "existing user rule is never overwritten"
    );
    assert!(!s
        .engine
        .read()
        .dictionary
        .user_rules
        .iter()
        .any(|r| r.source == "house"));
}

/// Host wrapper to prove fail-closed and automatic rollback behaviour.
struct Flaky<'a> {
    inner: &'a AppService,
    fail_backup: bool,
    fail_apply: bool,
}
impl AgentHost for Flaky<'_> {
    fn status(&self) -> Value {
        AgentHost::status(self.inner)
    }
    fn settings(&self) -> Value {
        AgentHost::settings(self.inner)
    }
    fn check_text(&self, t: &str) -> Value {
        self.inner.check_text(t)
    }
    fn personal_dictionary(&self) -> Value {
        AgentHost::personal_dictionary(self.inner)
    }
    fn list_backups(&self) -> Value {
        AgentHost::list_backups(self.inner)
    }
    fn plan(&self, op: &AgentOp) -> Result<Plan, String> {
        self.inner.plan(op)
    }
    fn backup_before(&self, tool: &str) -> Result<String, String> {
        if self.fail_backup {
            Err("disk full".into())
        } else {
            self.inner.backup_before(tool)
        }
    }
    fn apply(&self, op: &AgentOp) -> Result<Value, String> {
        if self.fail_apply {
            // simulate a half-finished change, then fail
            self.inner
                .add_user_word("halfdone")
                .map_err(|e| e.to_string())?;
            Err("simulated failure".into())
        } else {
            self.inner.apply(op)
        }
    }
    fn restore(&self, id: &str) -> Result<(), String> {
        self.inner.restore(id)
    }
}

#[test]
fn backup_failure_is_fail_closed_and_failed_apply_is_rolled_back() {
    let (_d, s) = svc();
    {
        let h = Flaky {
            inner: &s,
            fail_backup: true,
            fail_apply: false,
        };
        let server = AgentServer::new(&h, "test");
        let r = call(
            &server,
            "autocorrect_add_words",
            json!({"words":["neverwritten"]}),
        );
        assert_eq!(r["isError"], true);
        assert!(
            !s.personal_dictionary()
                .0
                .contains(&"neverwritten".to_string()),
            "no backup => no change"
        );
    }
    {
        let h = Flaky {
            inner: &s,
            fail_backup: false,
            fail_apply: true,
        };
        let server = AgentServer::new(&h, "test");
        let r = call(
            &server,
            "autocorrect_add_words",
            json!({"words":["trigger"]}),
        );
        assert_eq!(r["isError"], true);
        assert_eq!(sc(&r)["rolled_back_automatically"], true, "{r}");
        assert!(
            !s.personal_dictionary().0.contains(&"halfdone".to_string()),
            "half-applied change was undone"
        );
    }
}

#[test]
fn dictionary_update_needs_configuration_and_explicit_network_consent() {
    let (_d, s) = svc();
    let server = AgentServer::new(s.as_ref(), "test");
    // not configured: clear guidance, never an invented URL
    let r = call(&server, "autocorrect_update_dictionaries", json!({}));
    assert_eq!(r["isError"], true);
    assert!(sc(&r)["error"]
        .as_str()
        .expect("e")
        .contains("not configured"));

    let mut cfg = s.config.read().clone();
    cfg.updates.manifest_url = "https://updates.example.org/manifest.json".into();
    cfg.updates.trusted_public_keys = vec!["AAAA".into()];
    s.apply_config(cfg).expect("cfg");
    let r = call(&server, "autocorrect_update_dictionaries", json!({}));
    assert_eq!(sc(&r)["applied"], false);
    assert_eq!(sc(&r)["preview"]["will_contact"], "updates.example.org");
    // apply without consent flag is refused
    let r = call(
        &server,
        "autocorrect_update_dictionaries",
        json!({"apply":true}),
    );
    assert_eq!(r["isError"], true);
    assert!(sc(&r)["error"]
        .as_str()
        .expect("e")
        .contains("confirm_network"));
    assert_eq!(mcp_backups(&s).len(), 0);
}

#[test]
fn agent_guide_lists_exactly_the_keys_the_server_allows() {
    // The guide agents read must never promise (or hide) an editable setting.
    let guide = include_str!("../../ac-mcp/guide/settings.md");
    let mut documented: Vec<&str> = guide
        .lines()
        .filter_map(|l| l.strip_prefix("| `"))
        .filter_map(|l| l.split('`').next())
        .collect();
    let mut enforced: Vec<&str> = ac_service::agent_host::EDITABLE_KEYS
        .iter()
        .map(|(k, _, _)| *k)
        .collect();
    documented.sort_unstable();
    enforced.sort_unstable();
    assert_eq!(documented, enforced);
    // and every protected area named in the guide is actually refused
    let (_d, s) = svc();
    let server = AgentServer::new(s.as_ref(), "test");
    for key in [
        "disabled_optional_packs",
        "disabled_languages",
        "updates.manifest_url",
        "updates.trusted_public_keys",
        "compatibility.exclude_terminals",
    ] {
        let r = call(
            &server,
            "autocorrect_update_settings",
            json!({"changes":{key:"x"},"apply":true}),
        );
        assert_eq!(r["isError"], true, "{key} must be refused");
    }
}
