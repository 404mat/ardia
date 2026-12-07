use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::bridge_shim;
use super::cleanup_tests::{config, owned};
use super::crx;
use super::extensions::{self, ExtensionHost, Wanted};
use super::extensions_round::{now_ms, path_text};
use super::hardening_tests::run_node;
use super::pillars_tests::{FakeEngine, fake_id};
use super::staging::{self, Journal, Owned, Pending};

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn prev_of(target: &Path) -> PathBuf {
    let name = target.file_name().unwrap().to_string_lossy();
    target.with_file_name(format!("{name}{}", staging::PREV_SUFFIX))
}

fn ok(_: &Path) -> Result<(), String> {
    Ok(())
}

struct OneProfileStuck {
    engine: Arc<FakeEngine>,
    stuck: &'static str,
    answer: String,
    target: PathBuf,
    loaded: Mutex<Vec<(String, String)>>,
}

impl ExtensionHost for OneProfileStuck {
    fn profiles(&self) -> Vec<String> {
        self.engine.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        if service == extensions::RELOAD {
            self.engine
                .calls
                .lock()
                .push((profile.to_owned(), service.to_owned()));
            if profile == self.stuck {
                return Err(self.answer.clone());
            }
            let loaded = read(&self.target.join("c.js"));
            self.loaded.lock().push((profile.to_owned(), loaded));
            return Ok(json!({}));
        }
        self.engine.call(profile, service, args)
    }
}

fn reloads(engine: &FakeEngine, profile: &str) -> usize {
    engine
        .calls
        .lock()
        .iter()
        .filter(|(at, service)| at == profile && service == extensions::RELOAD)
        .count()
}

#[test]
fn a_profile_that_reloaded_goes_back_when_another_profile_fails_or_times_out() {
    let timeout = extensions::no_answer(extensions::RELOAD);
    for (answer, timed_out) in [
        ("the manifest didn't load".to_owned(), false),
        (timeout, true),
    ] {
        let plugin = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        write(
            &plugin.path().join("ext/manifest.json"),
            br#"{"manifest_version":3,"name":"E","version":"1"}"#,
        );
        write(&plugin.path().join("ext/c.js"), b"old");
        let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
        staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
        staging::confirm(&target).unwrap();
        let id = fake_id("loaded");
        let engine = FakeEngine::with_profiles(&["A", "B"]);
        let journal = Mutex::new(Journal::in_memory());
        for profile in ["A", "B"] {
            engine
                .installed
                .lock()
                .insert(profile.into(), vec![(id.clone(), path_text(&target))]);
            journal
                .lock()
                .record(owned("p", "companion", profile, &id))
                .unwrap();
        }
        write(&plugin.path().join("ext/c.js"), b"new");
        staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
        let wanted = vec![Wanted {
            name: "companion".into(),
            digest: staging::digest(&target),
            path: target.clone(),
            crx: false,
        }];
        let host = OneProfileStuck {
            engine: Arc::clone(&engine),
            stuck: "B",
            answer,
            target: target.clone(),
            loaded: Mutex::new(Vec::new()),
        };
        let keep = BTreeSet::new();
        let synced = extensions::sync(&host, &journal, data.path(), "p", &wanted, &keep);
        assert!(synced.reloaded.is_empty(), "{:?}", synced.problems);
        let loaded = |rows: &[(&str, &str)]| -> Vec<(String, String)> {
            rows.iter()
                .map(|(who, disk)| ((*who).to_owned(), (*disk).to_owned()))
                .collect()
        };
        assert_eq!(reloads(&engine, "B"), 1);
        if timed_out {
            assert_eq!(read(&target.join("c.js")), "new", "B may still read it");
            assert_eq!(read(&prev_of(&target).join("c.js")), "old");
            assert_eq!(host.loaded.lock().clone(), loaded(&[("A", "new")]));
            let slot = path_text(&target);
            assert!(journal.lock().flying("B", &slot), "B's rollback waits");
            assert!(extensions::reload_settled(&host, &journal, "B", &slot).is_some());
            assert_eq!(
                reloads(&engine, "B"),
                2,
                "the rollback follows the late reply"
            );
            assert!(extensions::reload_settled(&host, &journal, "B", &slot).is_none());
            assert!(!journal.lock().flying("B", &slot));
        }
        assert_eq!(
            read(&target.join("c.js")),
            "old",
            "the confirmed tree is back"
        );
        assert!(!prev_of(&target).exists());
        assert_eq!(
            host.loaded.lock().clone(),
            loaded(&[("A", "new"), ("A", "old")]),
            "A reloads the candidate, then reloads the restored tree"
        );
        for record in journal.lock().of("p") {
            assert_eq!(
                record.digest, "old",
                "{} stays on the prior version",
                record.profile
            );
        }
        assert!(
            synced
                .problems
                .iter()
                .any(|problem| problem.contains(extensions::ROLLED_BACK))
        );

        staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
        let synced = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &wanted, &keep);
        assert_eq!(synced.reloaded.len(), 2, "{:?}", synced.problems);
        for record in journal.lock().of("p") {
            assert_eq!(record.digest, wanted[0].digest);
        }
        assert_eq!(read(&target.join("c.js")), "new");
    }
}

#[test]
fn a_crash_before_confirmation_brings_back_the_confirmed_tree() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    let prev = prev_of(&target);
    write(&plugin.path().join("ext/c.js"), b"confirmed");
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    staging::confirm(&target).unwrap();
    write(&plugin.path().join("ext/c.js"), b"unconfirmed");
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    assert!(prev.is_dir(), "the app stops with both trees on disk");

    staging::recover(&target).unwrap();
    assert_eq!(read(&target.join("c.js")), "confirmed");
    assert!(!prev.exists());

    write(&plugin.path().join("ext/c.js"), b"unconfirmed");
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    write(&plugin.path().join("ext/c.js"), b"next");
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    assert_eq!(read(&target.join("c.js")), "next");
    assert_eq!(
        read(&prev.join("c.js")),
        "confirmed",
        "the copy kept for rollback is the last confirmed one"
    );
}

struct InstallHangs(Arc<FakeEngine>);

impl ExtensionHost for InstallHangs {
    fn profiles(&self) -> Vec<String> {
        self.0.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        if service == extensions::INSTALL_CRX {
            self.0
                .calls
                .lock()
                .push((profile.to_owned(), service.to_owned()));
            return Err(extensions::no_answer(service));
        }
        self.0.call(profile, service, args)
    }
}

fn installs(engine: &FakeEngine) -> usize {
    engine
        .calls
        .lock()
        .iter()
        .filter(|(_, service)| service == extensions::INSTALL_CRX)
        .count()
}

fn crx_target(data: &Path) -> PathBuf {
    staging::staged_dir(data, "p", "tool")
        .unwrap()
        .with_extension("crx")
}

fn store_path(id: &str) -> String {
    format!("/Users/me/Library/Application Support/Ardia/Default/Extensions/{id}/1.0_0")
}

#[test]
fn a_sync_during_an_unanswered_crx_refresh_waits_and_the_late_reply_is_adopted() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let raw = [3u8; crx::ID_BYTES];
    let id = crx::encode_id(&raw);
    let target = crx_target(data.path());
    let path = path_text(&target);
    write(&plugin.path().join("tool.crx"), &crx::package(&raw, b"v1"));
    staging::stage_prepared(plugin.path(), "tool.crx", &target, ok).unwrap();
    staging::confirm(&target).unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    engine
        .installed
        .lock()
        .insert("Default".into(), vec![(id.clone(), store_path(&id))]);
    let journal = Mutex::new(Journal::in_memory());
    journal
        .lock()
        .record(Owned {
            crx: true,
            ..owned("p", "tool", "Default", &id)
        })
        .unwrap();
    write(&plugin.path().join("tool.crx"), &crx::package(&raw, b"v2"));
    let restage = || {
        staging::stage_prepared(plugin.path(), "tool.crx", &target, ok).unwrap();
        vec![Wanted {
            name: "tool".into(),
            digest: staging::digest(&target),
            path: target.clone(),
            crx: true,
        }]
    };
    let wanted = restage();
    let keep = BTreeSet::new();
    let hangs = InstallHangs(Arc::clone(&engine));
    let first = extensions::sync(&hangs, &journal, data.path(), "p", &wanted, &keep);
    assert_eq!(first.failed, vec!["tool".to_owned()]);
    assert!(journal.lock().flying("Default", &path));

    let again = extensions::sync(&hangs, &journal, data.path(), "p", &wanted, &keep);
    assert!(again.reloaded.is_empty());
    assert_eq!(installs(&engine), 1, "no second install starts");
    {
        let journal = journal.lock();
        assert!(journal.flying("Default", &path));
        assert_eq!(journal.pending().len(), 1, "the in-flight record stays");
        assert_eq!(journal.pending()[0].digest, wanted[0].digest);
        assert_eq!(journal.of("p")[0].digest, "old");
    }

    journal
        .lock()
        .landed_late("Default", &path, Some(&id))
        .unwrap();
    let wanted = restage();
    let adopted = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &wanted, &keep);
    assert_eq!(adopted.reloaded.len(), 1, "{:?}", adopted.problems);
    assert_eq!(installs(&engine), 1, "the late success needs no reinstall");
    let journal = journal.lock();
    assert!(journal.pending().is_empty());
    assert_eq!(journal.of("p")[0].digest, wanted[0].digest);
    assert!(!prev_of(&target).exists());
}

#[test]
fn an_unconfirmed_crx_record_never_adopts_the_users_own_copy() {
    for stale in [true, false] {
        let data = tempfile::tempdir().unwrap();
        let raw = [5u8; crx::ID_BYTES];
        let id = crx::encode_id(&raw);
        let target = crx_target(data.path());
        write(&target, &crx::package(&raw, b"zip"));
        let engine = FakeEngine::with_profiles(&["Default"]);
        engine
            .installed
            .lock()
            .insert("Default".into(), vec![(id.clone(), store_path(&id))]);
        let journal = Mutex::new(Journal::in_memory());
        let since_ms = if stale {
            now_ms() - staging::PENDING_TTL_MS - 1
        } else {
            now_ms()
        };
        journal
            .lock()
            .begin(Pending {
                plugin: "p".into(),
                name: "tool".into(),
                profile: "Default".into(),
                expected_id: Some(id.clone()),
                path: path_text(&target),
                crx: true,
                discard: false,
                since_ms,
                digest: "d".into(),
                landed: false,
            })
            .unwrap();
        let wanted = vec![Wanted {
            name: "tool".into(),
            digest: "d".into(),
            path: target,
            crx: true,
        }];
        let keep = BTreeSet::new();
        let synced = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &wanted, &keep);
        assert!(synced.installed.is_empty(), "{:?}", synced.problems);
        assert!(!journal.lock().owns("Default", &id), "stale: {stale}");
        assert_eq!(journal.lock().pending().is_empty(), stale);
        extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
        assert_eq!(engine.ids("Default"), vec![id], "the user's copy stays");
        assert!(
            !engine
                .calls
                .lock()
                .iter()
                .any(|(_, service)| service == extensions::UNINSTALL
                    || service == extensions::INSTALL_CRX)
        );
    }
}

const SOCKET_RUN: &str = r#"
const vm = require("node:vm");
const fs = require("node:fs");
const source = fs.readFileSync(process.argv[1], "utf8");
const sockets = [];
class WebSocket { constructor() { this.sent = []; sockets.push(this); } send(text) { this.sent.push(JSON.parse(text)); } }
const timers = [];
const chrome = { runtime: { id: "x", onConnect: { addListener() {} } } };
const context = vm.createContext({ console, WebSocket, chrome, setTimeout: (run) => timers.push(run) });
vm.runInContext(source, context);
const bridge = context.ardiaPluginBridge;
const outcome = (promise) => promise.then((value) => ["resolved", value], (error) => ["rejected", error.message]);
const queuedBeforeReady = outcome(bridge.request("t", 1));
const first = sockets[0];
first.onopen();
first.onmessage({ data: JSON.stringify({ type: "ready" }) });
const sentAfterReady = outcome(bridge.request("t", 2));
first.onclose();
first.onmessage({ data: JSON.stringify({ type: "response", id: 1, ok: true, payload: "late" }) });
const flood = [];
for (let index = 0; index < 257; index += 1) flood.push(bridge.request("t", index));
const settled = flood.map(outcome);
const overflow = settled[256];
const dropped = settled[0];
timers.shift()();
sockets[1].onclose();
timers.shift()();
const third = sockets[2];
third.onopen();
third.onmessage({ data: JSON.stringify({ type: "ready" }) });
Promise.all([queuedBeforeReady, sentAfterReady, overflow, dropped]).then((results) => {
  process.stdout.write(JSON.stringify({ results, resent: third.sent.filter((frame) => frame.type === "request").length }));
});
"#;

#[test]
fn bridge_requests_fail_when_the_socket_drops_or_the_queue_is_full() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("background.js");
    std::fs::write(&file, bridge_shim::background_js(&config())).unwrap();
    let report: Value = serde_json::from_str(&run_node(SOCKET_RUN, &[&file])).unwrap();
    let disconnected = json!(["rejected", "the plugin bridge disconnected"]);
    assert_eq!(report["results"][0], disconnected);
    assert_eq!(report["results"][1], disconnected);
    assert_eq!(
        report["results"][2],
        json!(["rejected", "the plugin bridge queue is full"])
    );
    assert_eq!(report["results"][3], disconnected);
    assert_eq!(
        report["resent"], 0,
        "a rejected request is never sent later"
    );
}

#[test]
fn a_stopped_generation_never_puts_its_theme_back() {
    use super::themes::{PluginThemes, Themes, parse_override};
    let themes = Themes::new(Arc::new(|_| {}));
    let look =
        parse_override(&json!({ "mode": "dark", "tokens": { "surface": "#0d1117" } })).unwrap();
    themes.open("p", 1);
    assert!(themes.set_base("p", Some(1), "look", Some(look.clone())));
    assert!(themes.clear("p"), "disabling clears the theme");
    assert!(!themes.set_base("p", Some(1), "look", Some(look.clone())));
    assert_eq!(
        themes.set_site("p", Some(1), "github.com", "gh", Some(look.clone())),
        Ok(false)
    );
    assert!(!themes.replace("p", Some(1), PluginThemes::default()));
    assert!(
        themes.applied().is_none(),
        "the stopped plugin's call lands late"
    );

    themes.open("p", 2);
    assert!(!themes.set_base("p", Some(1), "look", Some(look.clone())));
    assert!(
        themes.applied().is_none(),
        "a reloaded plugin's old generation is shut out"
    );
    assert!(themes.set_base("p", Some(2), "look", Some(look)));
    assert!(themes.applied().is_some());
}
