use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_shell::HostModule;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::bridge::{Bridge, BridgeEvent};
use super::bridge_shim::{self, BridgeConfig};
use super::contributions::SCRIPTS_NAME;
use super::env::{Guard, V3Env};
use super::extensions::{self, Wanted};
use super::host::PluginCtx;
use super::lane::{EnvHost, Lane};
use super::manifest::ManifestV3;
use super::scripts::ScriptSet;
use super::staging::{self, Journal, Owned};
use super::themes::{PluginThemes, Themes};

pub const EXTENSIONS_MODULE: &str = "ardia/extensions";
pub const SCRIPTS_MODULE: &str = "ardia/scripts";
pub const MESSAGE: &str = "message";
pub const CONNECTED: &str = "connected";
pub const DISCONNECTED: &str = "disconnected";
pub const CHANGED: &str = "changed";
pub const OVERRIDES: &str = "overrides";
pub const PROFILE_RETRY: Duration = Duration::from_secs(2);
pub const PROFILE_RETRIES: u32 = 30;

pub struct Shared {
    pub data_dir: PathBuf,
    pub env: Arc<dyn V3Env>,
    pub themes: Arc<Themes>,
    pub journal: Arc<Mutex<Journal>>,
    pub lane: Arc<Lane>,
}

impl Shared {
    pub fn new(data_dir: &Path, env: Arc<dyn V3Env>, persist: bool) -> Arc<Shared> {
        let sink_env = Arc::clone(&env);
        let journal = if persist {
            Journal::load(data_dir)
        } else {
            Journal::in_memory()
        };
        Arc::new(Shared {
            data_dir: data_dir.to_path_buf(),
            themes: Themes::new(Arc::new(
                move |overlay: Option<ardia_theme::plugin_overlay::Overlay>| {
                    sink_env.theme_overlay(overlay)
                },
            )),
            env,
            journal: Arc::new(Mutex::new(journal)),
            lane: Lane::new(),
        })
    }

    pub fn reconcile_orphans(self: &Arc<Self>, keep: BTreeSet<String>) {
        self.reconcile_orphans_after(keep, 0);
    }

    fn reconcile_orphans_after(self: &Arc<Self>, keep: BTreeSet<String>, attempt: u32) {
        let shared = Arc::clone(self);
        self.lane.push(Box::new(move || {
            if shared.env.extension_profiles().is_empty() {
                if attempt < PROFILE_RETRIES {
                    let again = Arc::clone(&shared);
                    crate::counted::schedule_under(
                        "ardia-plugins-v3-orphans",
                        PROFILE_RETRY,
                        move || again.reconcile_orphans_after(keep, attempt + 1),
                    );
                }
                return;
            }
            let host = EnvHost(Arc::clone(&shared.env));
            let done =
                extensions::reconcile_orphans(&host, &shared.journal, &shared.data_dir, &keep);
            for problem in done.problems {
                log::warn!(target: "ardia_app::plugins::v3", "plugin extension cleanup: {problem}");
            }
        }));
    }
}

pub fn wanted(manifest: &ManifestV3) -> bool {
    let caps = &manifest.capabilities;
    caps.extensions || caps.scripts.is_some() || manifest.needs_ui_overrides()
}

fn needs_bridge(manifest: &ManifestV3) -> bool {
    let contributions = &manifest.contributions;
    contributions.extensions.iter().any(|decl| !decl.crx) || manifest.capabilities.scripts.is_some()
}

pub struct Pillars {
    pub id: String,
    name: String,
    dir: PathBuf,
    manifest: ManifestV3,
    ui_overrides: bool,
    shared: Arc<Shared>,
    bridge: Option<Arc<Bridge>>,
    pub scripts: Mutex<ScriptSet>,
    problems: Mutex<Vec<String>>,
    queued: AtomicBool,
    force: AtomicBool,
    retired: AtomicBool,
    waits: AtomicU32,
    watch: Mutex<Option<Guard>>,
    profiles_seen: Mutex<Option<String>>,
    ctx: Weak<PluginCtx>,
}

fn emit(ctx: &Weak<PluginCtx>, module: &str, event: &str, payload: &Value) {
    if let Some(ctx) = ctx.upgrade() {
        ctx.emit(module, event, payload);
    }
}

impl Pillars {
    pub fn new(ctx: &Arc<PluginCtx>, shared: &Arc<Shared>) -> Result<Arc<Pillars>, String> {
        let manifest = ctx.manifest.clone();
        let scripts = ScriptSet::from_contributions(&ctx.dir, &manifest.contributions)
            .map_err(|problems| problems.join("; "))?;
        let bridge = if needs_bridge(&manifest) {
            let weak = Arc::downgrade(ctx);
            let events: super::bridge::Events = Arc::new(move |event: BridgeEvent| {
                let name = match &event {
                    BridgeEvent::Connected { .. } => CONNECTED,
                    BridgeEvent::Message { .. } => MESSAGE,
                    BridgeEvent::Disconnected { .. } => DISCONNECTED,
                };
                emit(&weak, EXTENSIONS_MODULE, name, &event.to_json());
            });
            Some(Bridge::start(&ctx.id, events)?)
        } else {
            None
        };
        Ok(Arc::new(Pillars {
            id: ctx.id.clone(),
            name: manifest.name.clone(),
            dir: ctx.dir.clone(),
            ui_overrides: ctx.effective.ui_overrides,
            manifest,
            shared: Arc::clone(shared),
            bridge,
            scripts: Mutex::new(scripts),
            problems: Mutex::new(Vec::new()),
            queued: AtomicBool::new(false),
            force: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            waits: AtomicU32::new(0),
            watch: Mutex::new(None),
            profiles_seen: Mutex::new(None),
            ctx: Arc::downgrade(ctx),
        }))
    }

    pub fn owner(&self) -> String {
        super::host::owner_of(&self.id)
    }

    pub fn bridge(&self) -> Option<&Arc<Bridge>> {
        self.bridge.as_ref()
    }

    pub fn bridge_config(&self) -> Option<BridgeConfig> {
        self.bridge.as_ref().map(|bridge| bridge.config())
    }

    pub fn themes(&self) -> &Arc<Themes> {
        &self.shared.themes
    }

    pub fn manifest(&self) -> &ManifestV3 {
        &self.manifest
    }

    pub fn ui_overrides(&self) -> bool {
        self.ui_overrides
    }

    pub fn is_retired(&self) -> bool {
        self.retired.load(Ordering::Acquire)
    }

    pub fn modules(self: &Arc<Self>) -> Vec<HostModule> {
        let mut out = Vec::new();
        if self.bridge.is_some() || !self.manifest.contributions.extensions.is_empty() {
            out.push(super::host::extensions::module(self));
        }
        if self.manifest.capabilities.scripts.is_some() {
            out.push(super::host::scripts::module(self));
        }
        out
    }

    pub fn start(self: &Arc<Self>) {
        if self.ui_overrides {
            let ctx = self.ctx.clone();
            let themes = Arc::clone(&self.shared.themes);
            let id = self.id.clone();
            let listener: super::themes::Listener = Arc::new(move |_: &Value| {
                emit(
                    &ctx,
                    super::host::theme::MODULE,
                    OVERRIDES,
                    &themes.describe(&id),
                );
            });
            self.shared.themes.listen(&self.id, Some(listener));
            self.shared.themes.replace(
                &self.id,
                PluginThemes::from_contributions(&self.manifest.contributions.themes),
            );
        }
        self.publish_webkit();
        let weak = Arc::downgrade(self);
        let guard = self.shared.env.watch(Box::new(move |state| {
            if let Some(me) = weak.upgrade() {
                me.state_changed(&state);
            }
        }));
        if let Some(state) = self.shared.env.state() {
            self.state_changed(&state);
        }
        *self.watch.lock() = guard;
        self.schedule_sync();
    }

    fn state_changed(self: &Arc<Self>, state: &ardia_state::BrowserState) {
        if self.is_retired() {
            return;
        }
        if self.ui_overrides {
            let host = super::host::browser::active_tab(state, false)
                .and_then(|tab| super::themes::web_host(&tab.url));
            self.shared.themes.set_host(host);
        }
        let profiles: Vec<&str> = state
            .profile_order
            .iter()
            .filter(|id| !id.is_incognito())
            .map(|id| id.as_str())
            .collect();
        let seen = profiles.join("\n");
        let changed = {
            let mut last = self.profiles_seen.lock();
            let changed = last.as_ref().is_some_and(|last| *last != seen);
            *last = Some(seen);
            changed
        };
        if changed {
            self.schedule_sync();
        }
    }

    fn publish_webkit(&self) {
        let scripts = if self.is_retired() {
            Vec::new()
        } else {
            self.scripts.lock().webkit()
        };
        self.shared.env.webkit_scripts(&self.owner(), scripts);
    }

    pub fn scripts_changed(self: &Arc<Self>) {
        self.publish_webkit();
        self.schedule_sync();
    }

    pub fn reload(self: &Arc<Self>) {
        self.force.store(true, Ordering::Release);
        self.schedule_sync();
    }

    pub fn schedule_sync(self: &Arc<Self>) {
        if self.is_retired() || self.queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let me = Arc::clone(self);
        if !self.shared.lane.push(Box::new(move || {
            me.queued.store(false, Ordering::Release);
            me.sync_now();
        })) {
            self.queued.store(false, Ordering::Release);
        }
    }

    fn stage_all(&self, config: Option<&BridgeConfig>, problems: &mut Vec<String>) -> Vec<Wanted> {
        let data_dir = &self.shared.data_dir;
        let mut wanted = Vec::new();
        for decl in &self.manifest.contributions.extensions {
            let Some(folder) = staging::staged_dir(data_dir, &self.id, &decl.name) else {
                continue;
            };
            let target = if decl.crx {
                folder.with_extension("crx")
            } else {
                folder
            };
            let staged =
                staging::stage(&self.dir, &decl.path, &target).and_then(|()| match config {
                    Some(config) if !decl.crx => bridge_shim::inject(&target, config),
                    _ => Ok(()),
                });
            match staged {
                Ok(()) => wanted.push(Wanted {
                    name: decl.name.clone(),
                    digest: staging::digest(&target),
                    path: target,
                    crx: decl.crx,
                }),
                Err(problem) => problems.push(format!("{}: {problem}", decl.name)),
            }
        }
        let set = self.scripts.lock().clone();
        if !set.is_empty()
            && let Some(target) = staging::staged_dir(data_dir, &self.id, SCRIPTS_NAME)
        {
            match staging::write_tree(&target, &set.synthesize(&self.name, config)) {
                Ok(()) => wanted.push(Wanted {
                    name: SCRIPTS_NAME.to_owned(),
                    digest: staging::digest(&target),
                    path: target,
                    crx: false,
                }),
                Err(problem) => problems.push(format!("page scripts: {problem}")),
            }
        }
        wanted
    }

    pub fn sync_now(self: &Arc<Self>) {
        if self.is_retired() {
            return;
        }
        let nothing = self.manifest.contributions.extensions.is_empty()
            && self.scripts.lock().is_empty()
            && self.owned().is_empty();
        if nothing {
            return;
        }
        if self.shared.env.extension_profiles().is_empty() {
            if self.waits.fetch_add(1, Ordering::AcqRel) < PROFILE_RETRIES {
                let me = Arc::clone(self);
                crate::counted::schedule_under("ardia-plugins-v3-sync", PROFILE_RETRY, move || {
                    me.schedule_sync()
                });
            }
            return;
        }
        self.waits.store(0, Ordering::Release);
        let mut problems = Vec::new();
        let config = self.bridge_config();
        let wanted = self.stage_all(config.as_ref(), &mut problems);
        if self.force.swap(false, Ordering::AcqRel)
            && let Err(problem) = self.shared.journal.lock().clear_digests(&self.id)
        {
            problems.push(problem);
        }
        let host = EnvHost(Arc::clone(&self.shared.env));
        let synced = extensions::sync(
            &host,
            &self.shared.journal,
            &self.shared.data_dir,
            &self.id,
            &wanted,
        );
        problems.extend(synced.problems);
        for problem in &problems {
            log::warn!(target: "ardia_app::plugins::v3", "{}: {problem}", self.id);
        }
        *self.problems.lock() = problems;
        emit(&self.ctx, EXTENSIONS_MODULE, CHANGED, &self.status());
    }

    pub fn owned(&self) -> Vec<Owned> {
        self.shared.journal.lock().of(&self.id)
    }

    pub fn status(&self) -> Value {
        let problems = self.problems.lock().clone();
        json!({
            "extensions": super::lane::owned_json(&self.owned()),
            "clients": self.bridge.as_ref().map(|bridge| bridge.clients()).unwrap_or_default(),
            "problems": problems,
        })
    }

    fn stop_live(&self) {
        self.watch.lock().take();
        self.shared.themes.clear(&self.id);
        self.shared.env.webkit_scripts(&self.owner(), Vec::new());
        if let Some(bridge) = &self.bridge {
            bridge.close();
        }
    }

    pub fn retire(&self) {
        if self.retired.swap(true, Ordering::AcqRel) {
            return;
        }
        self.stop_live();
        let shared = Arc::clone(&self.shared);
        let id = self.id.clone();
        let lane = Arc::clone(&shared.lane);
        lane.push(Box::new(move || {
            let host = EnvHost(Arc::clone(&shared.env));
            let done = extensions::remove_all(&host, &shared.journal, &shared.data_dir, &id);
            for problem in done.problems {
                log::warn!(target: "ardia_app::plugins::v3", "{id}: {problem}");
            }
        }));
    }

    pub fn park(&self) {
        if self.retired.swap(true, Ordering::AcqRel) {
            return;
        }
        self.stop_live();
    }
}
