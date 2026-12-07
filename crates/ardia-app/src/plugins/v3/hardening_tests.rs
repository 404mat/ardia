use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::bridge_shim;
use super::cleanup_tests::owned;
use super::crx;
use super::extensions::{self, ExtensionHost, Wanted};
use super::journal::TOO_LARGE;
use super::pillars_tests::{FakeEngine, fake_id};
use super::scripts::{ScriptSet, parse_script, parse_style};
use super::staging::{self, Journal, Pending};
use super::style_shim;
use super::webkit_bridge::{FrameBook, tracks_frames};

pub fn run_node(program: &str, args: &[&Path]) -> String {
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(program)
        .args(args)
        .output()
        .expect("node runs the generated scripts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

const PAGE_RUN: &str = r#"
const vm = require("node:vm");
const fs = require("node:fs");
const plan = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
const posted = [];
const listeners = [];
const connected = [];
const world = (chrome) => {
  const context = vm.createContext({ setTimeout, console, chrome });
  context.postMessage = (data) => posted.push(JSON.parse(JSON.stringify(data)));
  context.addEventListener = (kind) => listeners.push(kind);
  vm.runInContext("globalThis.window = globalThis;", context);
  return context;
};
const page = world(undefined);
const seen = [];
page.report = (value) => seen.push(value);
for (const step of plan.page) vm.runInContext(step.source, page, { filename: step.file });
const isolated = [];
for (const step of plan.isolated) {
  const port = { onMessage: { addListener() {} }, onDisconnect: { addListener() {} }, postMessage: (message) => connected.push({ scope: step.scope, message }) };
  const chrome = { runtime: { id: step.scope, connect: () => port } };
  const context = world(chrome);
  vm.runInContext(step.source, context, { filename: step.file });
  vm.runInContext("ardiaPluginBridge.send('hello', 1)", context);
  isolated.push(vm.runInContext("ardiaPluginBridge.pluginId", context));
}
setTimeout(() => process.stdout.write(JSON.stringify({ seen, posted, listeners, connected, isolated })), 30);
"#;

fn run_worlds(page: &[(String, String)], isolated: &[(String, String)]) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plan.json");
    let steps = |list: &[(String, String)]| -> Vec<Value> {
        list.iter()
            .map(|(scope, source)| json!({ "file": format!("{scope}.js"), "scope": scope, "source": source }))
            .collect()
    };
    let plan = json!({ "page": steps(page), "isolated": steps(isolated) });
    std::fs::write(&file, plan.to_string()).unwrap();
    serde_json::from_str(&run_node(PAGE_RUN, &[&file])).unwrap()
}

#[test]
fn main_world_scripts_never_reach_a_plugin_bridge_in_any_order() {
    let manifest = r#"{"manifest_version":3,"content_scripts":[{"matches":["https://example.com/*"],"js":["m.js"],"world":"MAIN"},{"matches":["https://example.com/*"],"js":["c.js"]}]}"#;
    let probe = r#"report([typeof globalThis.ardiaPluginBridge, typeof window.__ardiaPlugin, Object.getOwnPropertySymbols(window).filter((key) => String(key.description).includes("ardia")).length]);"#;
    let mut main = Vec::new();
    let mut isolated = Vec::new();
    for scope in ["alpha", "beta"] {
        let mut parsed = serde_json::from_str::<serde_json::Map<String, Value>>(manifest).unwrap();
        let shims: BTreeMap<String, String> = bridge_shim::patch_manifest(&mut parsed, "p", scope)
            .unwrap()
            .into_iter()
            .collect();
        let scripts = parsed["content_scripts"].as_array().unwrap();
        assert_eq!(scripts[0]["js"], json!(["m.js"]), "{scope}");
        let page: Vec<(String, String)> = scripts[0]["js"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| {
                let file = file.as_str().unwrap();
                let source = shims.get(file).cloned().unwrap_or_else(|| probe.to_owned());
                (format!("{scope}-{file}"), source)
            })
            .collect();
        main.push(page);
        isolated.push((scope.to_owned(), shims[bridge_shim::CONTENT_FILE].clone()));
    }
    let attack = "window.postMessage({ type: 'request', topic: 'steal' }, '*');".to_owned();
    for order in [[0, 1], [1, 0]] {
        let mut page: Vec<(String, String)> = Vec::new();
        for index in order {
            page.extend(main[index].iter().cloned());
        }
        page.push(("page".into(), attack.clone()));
        page.push(("page-probe".into(), probe.to_owned()));
        let ran = run_worlds(&page, &isolated);
        assert_eq!(ran["seen"].as_array().unwrap().len(), 3, "{ran}");
        for seen in ran["seen"].as_array().unwrap() {
            assert_eq!(seen, &json!(["undefined", "undefined", 0]), "{ran}");
        }
        assert_eq!(
            ran["listeners"],
            json!([]),
            "no window relay listens: {ran}"
        );
        assert_eq!(
            ran["posted"].as_array().unwrap().len(),
            1,
            "only the page's own post: {ran}"
        );
        assert_eq!(ran["isolated"], json!(["p", "p"]));
        let connected = ran["connected"].as_array().unwrap();
        assert_eq!(connected.len(), 2, "{ran}");
        for (sent, scope) in connected.iter().zip(["alpha", "beta"]) {
            assert_eq!(sent["scope"], scope, "{ran}");
            assert_eq!(sent["message"]["source"], "content", "{ran}");
            assert_ne!(sent["message"]["topic"], "steal", "{ran}");
        }
    }
}

#[test]
fn a_journal_write_over_the_load_cap_is_refused_and_nothing_is_lost() {
    let data = tempfile::tempdir().unwrap();
    let mut journal = Journal::load(data.path());
    journal
        .record(owned("p", "companion", "Default", &fake_id("kept")))
        .unwrap();
    let long = "x".repeat(staging::MAX_PENDING_PATH);
    let mut refused = None;
    for index in 0..1000 {
        let entry = Pending {
            plugin: "p".into(),
            name: format!("n{index}"),
            profile: "Default".into(),
            expected_id: None,
            path: long.clone(),
            crx: false,
            discard: false,
            since_ms: 0,
            digest: String::new(),
            landed: false,
        };
        if let Err(problem) = journal.begin(entry) {
            refused = Some((index, problem));
            break;
        }
    }
    let (index, problem) = refused.expect("the journal stops growing at its cap");
    assert_eq!(problem, TOO_LARGE);
    assert_eq!(
        journal.pending().len(),
        index,
        "the refused entry isn't kept"
    );
    let file = staging::root(data.path()).join(staging::JOURNAL_FILE);
    assert!(std::fs::metadata(&file).unwrap().len() <= staging::MAX_JOURNAL_BYTES);
    let reloaded = Journal::load(data.path());
    assert_eq!(reloaded.pending().len(), index, "the file still loads");
    assert_eq!(reloaded.of("p").len(), 1);
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn vet(
    target: &Path,
    journaled: &BTreeSet<String>,
    foreign: &extensions::Foreign,
) -> impl Fn(&Path) -> Result<(), String> {
    let target = target.to_path_buf();
    let journaled = journaled.clone();
    let foreign = foreign.clone();
    move |next| extensions::vet(next, &target, false, &journaled, &foreign)
}

const KEY: &str =
    "-----BEGIN PUBLIC KEY-----\nc2FtcGxlLXB1YmxpYy1rZXktYnl0ZXM=\n-----END PUBLIC KEY-----";

#[test]
fn a_candidate_with_another_identity_never_replaces_the_active_tree() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let manifest = json!({ "manifest_version": 3, "name": "E", "version": "1" });
    write(
        &plugin.path().join("ext/manifest.json"),
        &manifest.to_string(),
    );
    write(&plugin.path().join("ext/c.js"), "1");
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    let journaled = BTreeSet::from([crx::id_for_path(&target).unwrap()]);
    let none = extensions::Foreign::new();
    staging::stage_prepared(
        plugin.path(),
        "ext",
        &target,
        vet(&target, &journaled, &none),
    )
    .unwrap();
    staging::confirm(&target).unwrap();
    let working = std::fs::read_to_string(target.join("manifest.json")).unwrap();

    let mut keyed = manifest;
    keyed["key"] = json!(KEY);
    write(&plugin.path().join("ext/manifest.json"), &keyed.to_string());
    write(&plugin.path().join("ext/c.js"), "2");
    let keyed_id = crx::id_from_manifest_key(&plugin.path().join("ext"))
        .unwrap()
        .unwrap();
    let foreign = extensions::Foreign::from([("Default".to_owned(), BTreeSet::from([keyed_id]))]);
    let unjournaled = BTreeSet::new();
    for (journaled, foreign, reason) in [
        (&journaled, &none, extensions::OTHER_ID),
        (&unjournaled, &foreign, extensions::ALREADY_HAD),
    ] {
        let refused = staging::stage_prepared(
            plugin.path(),
            "ext",
            &target,
            vet(&target, journaled, foreign),
        );
        assert_eq!(refused, Err(reason.to_owned()));
        assert_eq!(
            std::fs::read_to_string(target.join("manifest.json")).unwrap(),
            working
        );
        assert_eq!(std::fs::read_to_string(target.join("c.js")).unwrap(), "1");
        let parent = target.parent().unwrap();
        let names: Vec<String> = std::fs::read_dir(parent)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["companion".to_owned()], "nothing else is left");
    }
}

#[test]
fn an_invalid_or_foreign_crx_is_refused_before_it_replaces_the_package() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let raw = [3u8; 16];
    let good = crx::package(&raw, b"zip");
    std::fs::create_dir_all(plugin.path()).unwrap();
    std::fs::write(plugin.path().join("tool.crx"), &good).unwrap();
    let target = staging::staged_dir(data.path(), "p", "tool")
        .unwrap()
        .with_extension("crx");
    let journaled = BTreeSet::from([crx::encode_id(&raw)]);
    let none = extensions::Foreign::new();
    let vet = |next: &Path| extensions::vet(next, &target, true, &journaled, &none);
    staging::stage_prepared(plugin.path(), "tool.crx", &target, vet).unwrap();
    for broken in [b"not a package".to_vec(), crx::package(&[4u8; 16], b"zip")] {
        std::fs::write(plugin.path().join("tool.crx"), &broken).unwrap();
        assert!(staging::stage_prepared(plugin.path(), "tool.crx", &target, vet).is_err());
        assert_eq!(
            std::fs::read(&target).unwrap(),
            good,
            "the last package stays"
        );
    }
}

struct ReloadFails(Arc<FakeEngine>);

impl ExtensionHost for ReloadFails {
    fn profiles(&self) -> Vec<String> {
        self.0.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        if service == extensions::RELOAD {
            return Err("the manifest didn't load".into());
        }
        self.0.call(profile, service, args)
    }
}

#[test]
fn a_reload_chromium_refuses_puts_the_last_working_tree_back() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let manifest = r#"{"manifest_version":3,"name":"E","version":"1"}"#;
    write(&plugin.path().join("ext/manifest.json"), manifest);
    write(&plugin.path().join("ext/c.js"), "1");
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    let ok = |_: &Path| Ok(());
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    staging::confirm(&target).unwrap();
    let id = fake_id("loaded");
    let engine = FakeEngine::with_profiles(&["Default"]);
    engine.installed.lock().insert(
        "Default".into(),
        vec![(id.clone(), target.display().to_string())],
    );
    let journal = Mutex::new(Journal::in_memory());
    journal
        .lock()
        .record(owned("p", "companion", "Default", &id))
        .unwrap();
    let prev = target.with_file_name(format!("companion{}", staging::PREV_SUFFIX));
    let restage = |text: &str| {
        write(&plugin.path().join("ext/c.js"), text);
        staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
        assert!(prev.is_dir(), "the last tree waits for the engine");
        Wanted {
            name: "companion".into(),
            digest: staging::digest(&target),
            path: target.clone(),
            crx: false,
        }
    };
    let keep = BTreeSet::new();
    let wanted = vec![restage("2")];
    let failing = ReloadFails(Arc::clone(&engine));
    let synced = extensions::sync(&failing, &journal, data.path(), "p", &wanted, &keep);
    assert_eq!(synced.failed, vec!["companion".to_owned()]);
    extensions::finish_staging(&wanted, &synced);
    assert_eq!(std::fs::read_to_string(target.join("c.js")).unwrap(), "1");
    assert!(!prev.exists());
    assert_eq!(journal.lock().of("p")[0].digest, "old");

    let wanted = vec![restage("3")];
    let synced = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &wanted, &keep);
    assert_eq!(synced.reloaded.len(), 1, "{:?}", synced.problems);
    extensions::finish_staging(&wanted, &synced);
    assert_eq!(std::fs::read_to_string(target.join("c.js")).unwrap(), "3");
    assert!(!prev.exists());
}

const WORKER_RUN: &str = r#"
const vm = require("node:vm");
const fs = require("node:fs");
const source = fs.readFileSync(process.argv[1], "utf8");
const calls = [];
let installed = null;
const chrome = {
  runtime: { id: "x", onConnect: { addListener() {} }, onInstalled: { addListener(listener) { installed = listener; } } },
  tabs: { query: async (filter) => { calls.push({ query: filter }); return [{ id: 1 }]; } },
  webNavigation: {
    getAllFrames: async ({ tabId }) => [
      { frameId: 0, url: "https://host.example/page" },
      { frameId: 7, url: "https://iframe.example/embed#part" },
      { frameId: 9, url: "https://other.example/" },
    ],
  },
  scripting: { executeScript: async (details) => { calls.push(details); } },
};
vm.runInContext(source, vm.createContext({ chrome, console, URL }));
installed();
setTimeout(() => process.stdout.write(JSON.stringify(calls)), 50);
"#;

fn style_set() -> ScriptSet {
    let declared = vec![
        "https://host.example/*".to_owned(),
        "https://iframe.example/*".to_owned(),
    ];
    let mut set = ScriptSet::default();
    for (id, site, frames) in [
        ("frames", "https://iframe.example/*", true),
        ("top", "https://host.example/*", false),
        ("toponly", "https://iframe.example/*", false),
    ] {
        let spec = json!({ "matches": [site], "css": format!("/*{id}*/"), "allFrames": frames });
        set.put_style(parse_style(&spec, Some(declared.as_slice()), id.into()).unwrap())
            .unwrap();
    }
    set
}

#[test]
fn chromium_live_styles_reach_matching_iframes_inside_other_sites() {
    let files: BTreeMap<String, String> = style_set()
        .synthesize("p", "Sink", None)
        .into_iter()
        .collect();
    let manifest: Value = serde_json::from_str(&files["manifest.json"]).unwrap();
    assert_eq!(
        manifest["permissions"],
        json!(style_shim::STYLE_PERMISSIONS)
    );
    let dir = tempfile::tempdir().unwrap();
    let worker = dir.path().join("styles.js");
    std::fs::write(&worker, &files[style_shim::STYLE_WORKER_FILE]).unwrap();
    let calls: Vec<Value> = serde_json::from_str(&run_node(WORKER_RUN, &[&worker])).unwrap();
    assert_eq!(calls[0], json!({ "query": {} }), "every tab is checked");
    let injected: Vec<(Value, Value)> = calls[1..]
        .iter()
        .map(|call| (call["target"].clone(), call["files"][1].clone()))
        .collect();
    assert_eq!(
        injected,
        vec![
            (
                json!({ "tabId": 1, "frameIds": [7] }),
                json!(style_shim::style_file("frames"))
            ),
            (
                json!({ "tabId": 1, "frameIds": [0] }),
                json!(style_shim::style_file("top"))
            ),
        ]
    );
}

#[test]
fn webkit_tracks_frames_before_the_first_style_and_after_the_last() {
    let empty = ScriptSet::default();
    assert!(empty.webkit("plugin:p", None).is_empty());
    let tracked = empty.webkit_tracking("plugin:p", None, true);
    assert!(
        tracks_frames(&tracked),
        "views register frames with no styles yet"
    );
    assert!(
        tracked
            .iter()
            .all(|script| script.all_frames && !script.style)
    );
    assert!(tracks_frames(&style_set().webkit("plugin:p", None)));

    let alive: Arc<Mutex<BTreeSet<&str>>> = Arc::new(Mutex::new(BTreeSet::from(["iframe"])));
    let living = |frame: &&str| alive.lock().contains(frame);
    let mut book: FrameBook<&str> = FrameBook::default();
    book.note("plugin:p", "iframe", false, living);
    book.keep("plugin:p", tracks_frames(&tracked));
    assert_eq!(
        book.live("plugin:p", living),
        vec!["iframe"],
        "the first addStyle finds it"
    );
    let unstyled = empty.webkit_tracking("plugin:p", None, true);
    book.keep("plugin:p", tracks_frames(&unstyled));
    assert_eq!(
        book.live("plugin:p", living),
        vec!["iframe"],
        "removing the last style keeps the frame for the next one"
    );
    alive.lock().clear();
    assert!(
        book.live("plugin:p", living).is_empty(),
        "closed frames drop out"
    );
    alive.lock().insert("iframe");
    book.note("plugin:p", "iframe", false, living);
    book.keep("plugin:p", false);
    assert!(
        book.live("plugin:p", living).is_empty(),
        "a stopped plugin forgets"
    );
}

const FRAME_RUN: &str = r#"
const vm = require("node:vm");
const fs = require("node:fs");
const sources = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
const posted = [];
const told = [];
const frames = { postMessage: (signal) => { posted.push(signal); return Promise.resolve(); } };
const frame = vm.createContext({
  URL,
  location: { href: "https://example.com/widget" },
  top: {},
  webkit: { messageHandlers: { ardiaPluginFrames: frames } },
  report: (value) => told.push(value),
});
for (const source of sources) vm.runInContext(source, frame);
console.log(JSON.stringify({ posted, told }));
"#;

#[test]
fn a_plugin_script_that_declares_global_this_runs_beside_the_bridge_registration() {
    let matches = vec!["https://example.com/*".to_owned()];
    let code = "const globalThis = 1;\nreport(typeof globalThis);";
    let spec = json!({ "matches": matches, "code": code, "allFrames": true });
    let mut set = ScriptSet::default();
    set.put_script(parse_script(&spec, Some(matches.as_slice()), "shadow".into()).unwrap())
        .unwrap();
    let register = style_shim::bridge_register_js();
    let sources: Vec<String> = set
        .webkit("plugin:p", Some("p"))
        .into_iter()
        .map(|script| script.source)
        .filter(|source| source.contains(&register) || source.contains("report("))
        .collect();
    assert_eq!(sources.len(), 2, "the registration is its own script");
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sources.json");
    std::fs::write(&file, serde_json::to_vec(&sources).unwrap()).unwrap();
    let ran: Value = serde_json::from_str(run_node(FRAME_RUN, &[&file]).trim()).unwrap();
    assert_eq!(
        ran,
        json!({ "posted": [style_shim::BRIDGE_SIGNAL], "told": ["number"] })
    );
}
