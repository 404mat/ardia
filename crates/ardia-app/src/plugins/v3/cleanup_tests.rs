use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ardia_state::{Action, TabId};
use ardia_ui::plugins::disclosure::AccessToggle;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::bridge_shim::{self, BridgeConfig};
use super::crx;
use super::env::{DevtoolsOp, Done, Guard, V3Env, Watcher};
use super::extensions::{self, ExtensionHost, Wanted};
use super::manager::{Manager, ManagerConfig};
use super::pillars::Shared;
use super::pillars_tests::{FakeEngine, fake_id};
use super::scripts::{ScriptSet, parse_script};
use super::staging::{self, Journal, Owned};
use super::themes::{Themes, parse_override};
use super::ui::{UiOp, UiSink};

pub const WAIT: Duration = Duration::from_secs(20);

pub struct EngineEnv {
    pub engine: Arc<FakeEngine>,
}

impl V3Env for EngineEnv {
    fn state(&self) -> Option<Arc<ardia_state::BrowserState>> {
        None
    }

    fn watch(&self, _changed: Watcher) -> Option<Guard> {
        None
    }

    fn dispatch(&self, _action: Action) -> Result<Option<TabId>, String> {
        Err("no browser in tests".into())
    }

    fn control(&self, method: &str, _params: Value, done: Done) {
        done(Err(format!("{method} isn't served in tests")));
    }

    fn devtools(&self, _op: DevtoolsOp, done: Done) {
        done(Err("no DevTools in tests".into()));
    }

    fn changed(&self) {}

    fn toast(&self, _title: &str, _message: &str) {}

    fn engine_call(&self, profile: &str, service: &str, args: Value, done: Done) {
        done(self.engine.answer(profile, service, &args));
    }

    fn extension_profiles(&self) -> Vec<String> {
        self.engine.profiles.lock().clone()
    }
}

pub struct Quiet;

impl UiSink for Quiet {
    fn send(&self, _op: UiOp) {}
}

pub fn owned(plugin: &str, name: &str, profile: &str, id: &str) -> Owned {
    Owned {
        plugin: plugin.into(),
        name: name.into(),
        profile: profile.into(),
        id: id.into(),
        digest: "old".into(),
        crx: false,
        version: String::new(),
        ..Default::default()
    }
}

pub fn config() -> BridgeConfig {
    BridgeConfig {
        port: 4242,
        token: "a".repeat(64),
        plugin_id: "p".into(),
    }
}

#[test]
fn main_world_scripts_get_no_bridge_and_no_window_relay() {
    let declared = vec![
        "https://a.example/*".to_owned(),
        "https://b.example/*".to_owned(),
    ];
    let mut set = ScriptSet::default();
    for (id, site, world) in [
        ("main", "https://a.example/*", "MAIN"),
        ("iso", "https://b.example/*", "ISOLATED"),
    ] {
        let spec = json!({ "id": id, "matches": [site], "code": "1", "world": world });
        set.put_script(parse_script(&spec, Some(declared.as_slice()), id.into()).unwrap())
            .unwrap();
    }
    let files: BTreeMap<String, String> = set
        .synthesize("p", "Sink", Some(&config()))
        .into_iter()
        .collect();
    let manifest: Value = serde_json::from_str(&files["manifest.json"]).unwrap();
    let entries = manifest["content_scripts"].as_array().unwrap();
    let on = |file: &str| -> Vec<Value> {
        entries
            .iter()
            .filter(|entry| entry["js"].as_array().unwrap().iter().any(|js| js == file))
            .map(|entry| entry["matches"].clone())
            .collect()
    };
    assert_eq!(
        on(bridge_shim::CONTENT_FILE),
        vec![json!(["https://b.example/*"])]
    );
    let main = entries
        .iter()
        .find(|entry| entry["world"] == "MAIN")
        .unwrap();
    assert_eq!(main["js"], json!(["js/main/0.js"]));
    assert_eq!(entries.len(), 2, "no relay entry is added");
    assert!(
        !files
            .keys()
            .any(|file| file.contains("relay") || file.contains("main.js"))
    );
    for shim in [
        &files[bridge_shim::CONTENT_FILE],
        &files[bridge_shim::BACKGROUND_FILE],
    ] {
        assert!(!shim.contains("addEventListener(\"message\""));
        assert!(!shim.contains("window.postMessage"));
        assert!(!shim.contains("\"main\""));
    }

    let mut bundled = serde_json::from_str::<serde_json::Map<String, Value>>(
        r#"{"manifest_version":3,"content_scripts":[{"matches":["https://a.example/*"],"js":["m.js"],"world":"MAIN"},{"matches":["https://b.example/*"],"js":["c.js"]}]}"#,
    )
    .unwrap();
    let shims: BTreeMap<String, String> =
        bridge_shim::patch_manifest(&mut bundled, "p", "companion")
            .unwrap()
            .into_iter()
            .collect();
    let scripts = bundled["content_scripts"].as_array().unwrap();
    assert_eq!(scripts[0]["js"], json!(["m.js"]));
    assert_eq!(scripts[1]["js"], json!([bridge_shim::CONTENT_FILE, "c.js"]));
    assert_eq!(scripts.len(), 2);
    assert_eq!(
        shims.keys().cloned().collect::<Vec<_>>(),
        vec![
            bridge_shim::CONTENT_FILE.to_owned(),
            bridge_shim::WORKER_FILE.to_owned()
        ]
    );
    let exposing = r#"{"manifest_version":3,"web_accessible_resources":[{"resources":["__ardia/content.js"],"matches":["<all_urls>"]}]}"#;
    let mut exposing = serde_json::from_str::<serde_json::Map<String, Value>>(exposing).unwrap();
    assert!(bridge_shim::patch_manifest(&mut exposing, "p", "companion").is_err());
}

#[test]
fn an_extension_that_failed_to_restage_stays_installed() {
    let data = tempfile::tempdir().unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let id = fake_id("working copy");
    let staged = staging::staged_dir(data.path(), "p", "companion").unwrap();
    engine.installed.lock().insert(
        "Default".into(),
        vec![(id.clone(), staged.display().to_string())],
    );
    let journal = Mutex::new(Journal::in_memory());
    journal
        .lock()
        .record(owned("p", "companion", "Default", &id))
        .unwrap();
    let keep: BTreeSet<String> = ["companion".to_owned()].into();
    let kept = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &[], &keep);
    assert!(kept.removed.is_empty());
    assert_eq!(engine.ids("Default"), vec![id]);
    let gone = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &[],
        &BTreeSet::new(),
    );
    assert_eq!(
        gone.removed.len(),
        1,
        "a name dropped from the manifest goes"
    );
    assert!(engine.ids("Default").is_empty());
}

struct Lying(Arc<FakeEngine>);

impl ExtensionHost for Lying {
    fn profiles(&self) -> Vec<String> {
        self.0.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        if service == extensions::INSTALL_CRX {
            let id = fake_id("something else");
            self.0
                .installed
                .lock()
                .entry(profile.into())
                .or_default()
                .push((id.clone(), "x".into()));
            return Ok(json!({ "id": id }));
        }
        self.0.call(profile, service, args)
    }
}

fn crx_wanted(data: &Path, raw: &[u8; 16]) -> Wanted {
    let target = staging::staged_dir(data, "p", "tool")
        .unwrap()
        .with_extension("crx");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, crx::package(raw, b"zip")).unwrap();
    Wanted {
        name: "tool".into(),
        digest: staging::digest(&target),
        path: target,
        crx: true,
    }
}

#[test]
fn a_crx_with_another_id_is_refused_before_install_and_rolled_back_after() {
    let data = tempfile::tempdir().unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let first = [1u8; 16];
    let journal = Mutex::new(Journal::in_memory());
    let keep = BTreeSet::new();
    let want = vec![crx_wanted(data.path(), &first)];
    let synced = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &want, &keep);
    assert!(synced.problems.is_empty(), "{:?}", synced.problems);
    assert_eq!(journal.lock().of("p")[0].id, crx::encode_id(&first));

    engine.calls.lock().clear();
    let swapped = vec![crx_wanted(data.path(), &[2u8; 16])];
    let refused = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &swapped, &keep);
    assert!(refused.problems[0].contains(extensions::OTHER_ID));
    assert!(
        !engine
            .calls
            .lock()
            .iter()
            .any(|(_, service)| service == extensions::INSTALL_CRX)
    );
    assert_eq!(engine.ids("Default"), vec![crx::encode_id(&first)]);

    let fresh = FakeEngine::with_profiles(&["Default"]);
    let lying = Lying(Arc::clone(&fresh));
    let journal = Mutex::new(Journal::in_memory());
    let rolled = extensions::sync(&lying, &journal, data.path(), "p", &want, &keep);
    assert_eq!(rolled.problems.len(), 1, "{:?}", rolled.problems);
    assert!(journal.lock().of("p").is_empty());
    assert!(
        fresh.ids("Default").is_empty(),
        "the stray install is removed"
    );
}

#[test]
fn an_unpacked_extension_with_a_users_manifest_key_is_refused_before_install() {
    let data = tempfile::tempdir().unwrap();
    let staged = staging::staged_dir(data.path(), "p", "pinned").unwrap();
    std::fs::create_dir_all(&staged).unwrap();
    let pem =
        "-----BEGIN PUBLIC KEY-----\nc2FtcGxlLXB1YmxpYy1rZXktYnl0ZXM=\n-----END PUBLIC KEY-----";
    std::fs::write(
        staged.join("manifest.json"),
        json!({ "manifest_version": 3, "name": "Pinned", "version": "1.0", "key": pem })
            .to_string(),
    )
    .unwrap();
    let expected = crx::id_from_manifest_key(&staged).unwrap().unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    engine.installed.lock().insert(
        "Default".into(),
        vec![(expected.clone(), "/user/ext".into())],
    );
    let journal = Mutex::new(Journal::in_memory());
    let want = vec![Wanted {
        name: "pinned".into(),
        digest: staging::digest(&staged),
        path: staged,
        crx: false,
    }];
    let synced = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &want,
        &BTreeSet::new(),
    );
    assert!(synced.problems[0].contains(extensions::ALREADY_HAD));
    assert!(
        !engine
            .calls
            .lock()
            .iter()
            .any(|(_, service)| service == extensions::INSTALL)
    );
    assert!(journal.lock().of("p").is_empty());
    assert_eq!(engine.ids("Default"), vec![expected]);
}

#[test]
fn cleanup_waits_for_late_profiles_and_finishes_when_one_loads() {
    let data = tempfile::tempdir().unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let late = fake_id("late");
    let staged = staging::staged_dir(data.path(), "old", "companion").unwrap();
    engine.installed.lock().insert(
        "Later".into(),
        vec![(late.clone(), staged.display().to_string())],
    );
    let env = Arc::new(EngineEnv {
        engine: Arc::clone(&engine),
    });
    let shared = Shared::new(data.path(), env, false);
    shared
        .journal
        .lock()
        .record(owned("old", "companion", "Later", &late))
        .unwrap();
    shared
        .journal
        .lock()
        .record(owned("gone", "companion", "Later", &fake_id("g")))
        .unwrap();
    shared.reconcile_orphans(BTreeSet::from(["gone".to_owned()]));
    assert!(shared.lane.settle(WAIT));
    assert_eq!(shared.journal.lock().of("old").len(), 1);
    assert_eq!(shared.pending(), BTreeSet::from(["old".to_owned()]));
    shared.retire_plugin("gone", super::pillars::latest_generation());
    assert!(shared.lane.settle(WAIT));
    assert_eq!(shared.pending().len(), 2);

    engine.profiles.lock().push("Later".into());
    shared.profiles_changed();
    assert!(shared.lane.settle(WAIT));
    assert!(
        engine.ids("Later").is_empty(),
        "the late profile is cleaned"
    );
    assert!(shared.journal.lock().all().is_empty());
    assert!(shared.pending().is_empty());
    shared.stop();
}

#[test]
fn a_radius_only_applies_in_the_mode_its_theme_names() {
    let applied: Arc<Mutex<Vec<Option<ardia_theme::plugin_overlay::Overlay>>>> = Arc::default();
    let seen = Arc::clone(&applied);
    let themes = Themes::new(Arc::new(move |overlay| seen.lock().push(overlay)));
    let dark_only = parse_override(&json!({ "mode": "dark", "tokens": { "radius": 3 } })).unwrap();
    assert!(dark_only.radii.light.is_empty() && !dark_only.radii.dark.is_empty());
    assert!(themes.set_base("p", None, "dark", Some(dark_only)));
    assert!(
        themes
            .applied()
            .unwrap()
            .radii
            .iter()
            .any(|(_, radius)| *radius == 3.0)
    );
    assert!(themes.set_dark(false));
    assert!(themes.applied().is_none(), "nothing leaks into light mode");
    assert!(!themes.set_dark(false));
    let any = parse_override(&json!({ "tokens": { "radius": 5 } })).unwrap();
    assert!(themes.set_base("q", None, "any", Some(any)));
    assert!(
        themes
            .applied()
            .unwrap()
            .radii
            .iter()
            .all(|(_, radius)| *radius <= 5.0)
    );
    themes.set_dark(true);
    assert!(!themes.set_dark(true), "the same mode changes nothing");
    assert!(
        themes
            .applied()
            .unwrap()
            .radii
            .iter()
            .any(|(_, radius)| *radius == 5.0)
    );
}

pub const PLUGIN: &str = "ext-only";

pub fn plugin(data: &Path, extra: Value) {
    let dir = data.join("Plugins").join(PLUGIN);
    std::fs::create_dir_all(dir.join("ext")).unwrap();
    let mut caps = json!({ "extensions": true });
    if let (Some(caps), Some(extra)) = (caps.as_object_mut(), extra.as_object()) {
        caps.extend(extra.clone());
    }
    let manifest = json!({
        "manifest": 3, "id": PLUGIN, "name": "Ext Only", "main": "main.ts", "capabilities": caps,
        "contributes": { "extensions": [{ "name": "companion", "path": "ext" }] },
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("main.ts"), "export {};\n").unwrap();
    std::fs::write(
        dir.join("ext/manifest.json"),
        r#"{"manifest_version":3,"name":"E","version":"1","background":{"service_worker":"bg.js"}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("ext/bg.js"), "1").unwrap();
}

pub fn manager(
    data: &Path,
    config: &Path,
    engine: &Arc<FakeEngine>,
    persist: bool,
) -> Arc<Manager> {
    Manager::new(
        ManagerConfig {
            data_dir: data.to_path_buf(),
            config_dir: config.to_path_buf(),
            isolated: true,
            persist_grants: persist,
        },
        Arc::new(EngineEnv {
            engine: Arc::clone(engine),
        }),
        Arc::new(Quiet),
    )
}

#[test]
fn a_reload_that_cannot_start_removes_the_parked_extensions() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    manager.discover();
    assert_eq!(
        manager.set_grant(PLUGIN, AccessToggle::Enabled, true),
        Ok(true)
    );
    manager.enable(PLUGIN).expect("it starts");
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(engine.total(), 1);

    plugin(data.path(), json!({ "tabs": true }));
    assert!(
        manager.reload(PLUGIN).is_err(),
        "new access needs a fresh review"
    );
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(
        engine.total(),
        0,
        "nothing stays installed without a running plugin"
    );
    assert!(!manager.is_running(PLUGIN));
    assert_eq!(manager.shutdown(), 0);
}

#[test]
fn disabling_a_stopped_plugin_still_removes_what_it_left_installed() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let left = fake_id("left behind");
    let staged = staging::staged_dir(data.path(), PLUGIN, "companion").unwrap();
    engine.installed.lock().insert(
        "Default".into(),
        vec![(left.clone(), staged.display().to_string())],
    );
    let mut journal = Journal::load(data.path());
    journal
        .record(owned(PLUGIN, "companion", "Default", &left))
        .unwrap();
    let manager = manager(data.path(), config.path(), &engine, true);
    manager.discover();
    assert!(!manager.disable(PLUGIN), "it wasn't running");
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(engine.total(), 0);
    assert!(Journal::load(data.path()).of(PLUGIN).is_empty());
    assert_eq!(manager.shutdown(), 0);
}

#[test]
fn a_crx_the_user_already_had_is_never_adopted_or_removed() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let raw = [7u8; 16];
    std::fs::create_dir_all(plugin.path()).unwrap();
    std::fs::write(plugin.path().join("tool.crx"), crx::package(&raw, b"zip")).unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let theirs = crx::encode_id(&raw);
    engine.installed.lock().insert(
        "Default".into(),
        vec![(theirs.clone(), "/chromium/Extensions/x".into())],
    );
    let target = staging::staged_dir(data.path(), "p", "tool")
        .unwrap()
        .with_extension("crx");
    staging::stage(plugin.path(), "tool.crx", &target).unwrap();
    let journal = Mutex::new(Journal::in_memory());
    let want = vec![Wanted {
        name: "tool".into(),
        digest: staging::digest(&target),
        path: target,
        crx: true,
    }];
    let synced = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &want,
        &BTreeSet::new(),
    );
    assert!(synced.installed.is_empty());
    assert_eq!(synced.problems.len(), 1);
    assert!(synced.problems[0].contains(extensions::ALREADY_HAD));
    assert!(
        !engine
            .calls
            .lock()
            .iter()
            .any(|(_, service)| service == extensions::INSTALL_CRX),
        "the package is refused before the engine installs anything"
    );
    assert!(journal.lock().of("p").is_empty());
    extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
    assert_eq!(engine.ids("Default"), vec![theirs]);
}
