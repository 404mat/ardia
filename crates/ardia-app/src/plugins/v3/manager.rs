use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_shell::{DirectorySource, MountSpec, RuntimeConfig, ShellRuntime, ThemePalette};
use ardia_telemetry::plugins_v3::{self as telemetry, Event, Failure, Timing};
use ardia_ui::chrome_slots::SlotId;
use ardia_ui::plugins::disclosure::{AccessDisclosure, AccessToggle};
use ardia_ui::shell_widgets::{WidgetPolicy, plugin_widgets};
use parking_lot::{Mutex, RwLock};
use serde_json::json;

use super::discovery::{self, Found, Source};
use super::env::V3Env;
use super::grants::{self, GrantBook};
use super::host::{self, CtxParts, PluginCtx, ThemeInfo};
use super::manifest::{MANIFEST_FILE, ManifestV3, valid_id};
use super::ui::{DockMount, ShortcutBind, SlotMount, UiOp, UiSink, ViewMount};

pub const LOAD_TIMEOUT: Duration = Duration::from_secs(10);
pub const STOP_TIMEOUT: Duration = Duration::from_secs(2);
pub const SHUTDOWN_BUDGET: Duration = Duration::from_secs(4);
pub const MAX_INSTALL_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_INSTALL_FILES: usize = 4096;

pub struct ManagerConfig {
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
    pub isolated: bool,
    pub persist_grants: bool,
}

struct Running {
    ctx: Arc<PluginCtx>,
    runtime: ShellRuntime,
}

struct Entry {
    found: Found,
    running: Option<Running>,
    problems: Vec<String>,
    announced: bool,
}

pub struct Manager {
    config: ManagerConfig,
    env: Arc<dyn V3Env>,
    ui: Arc<dyn UiSink>,
    theme: Arc<RwLock<ThemeInfo>>,
    palette: RwLock<Option<ThemePalette>>,
    book: Mutex<GrantBook>,
    plugins: Mutex<BTreeMap<String, Entry>>,
    lifecycle: Mutex<()>,
    stopped: AtomicBool,
    cdp_routes: Arc<host::cdp::Routes>,
}

fn hex(color: gpui::Hsla) -> String {
    let rgba = gpui::Rgba::from(color);
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        byte(rgba.r),
        byte(rgba.g),
        byte(rgba.b),
        byte(rgba.a)
    )
}

pub fn theme_info(palette: &ThemePalette, dark: bool, revision: u64) -> ThemeInfo {
    let mut tokens: Vec<(String, String)> = palette
        .names()
        .filter_map(|name| palette.get(name).map(|color| (name.to_owned(), hex(color))))
        .collect();
    tokens.sort();
    ThemeInfo {
        dark,
        tokens,
        revision,
    }
}

impl Manager {
    pub fn new(config: ManagerConfig, env: Arc<dyn V3Env>, ui: Arc<dyn UiSink>) -> Arc<Manager> {
        let book = if config.persist_grants {
            GrantBook::load(&config.data_dir)
        } else {
            GrantBook::in_memory()
        };
        Arc::new(Manager {
            config,
            env,
            ui,
            theme: Arc::new(RwLock::new(theme_info(&ThemePalette::default(), true, 0))),
            palette: RwLock::new(None),
            book: Mutex::new(book),
            plugins: Mutex::new(BTreeMap::new()),
            lifecycle: Mutex::new(()),
            stopped: AtomicBool::new(false),
            cdp_routes: Arc::default(),
        })
    }

    pub fn roots(&self) -> [(PathBuf, Source); 2] {
        discovery::roots(&self.config.data_dir, &self.config.config_dir)
    }

    pub fn start(self: &Arc<Self>) {
        let started = Instant::now();
        self.discover();
        telemetry::took(Timing::Discovery, started.elapsed());
        for id in self.ids() {
            if self
                .effective(&id)
                .is_some_and(|effective| effective.enabled)
                && let Err(problem) = self.enable(&id)
            {
                log::warn!(target: "ardia_app::plugins::v3", "{id} didn't start: {problem}");
            }
        }
        self.env.changed();
    }

    pub fn discover(&self) {
        let found = discovery::discover(&self.roots());
        let mut fresh = Vec::new();
        {
            let book = self.book.lock();
            let mut plugins = self.plugins.lock();
            plugins.retain(|id, entry| {
                entry.running.is_some() || found.iter().any(|found| &found.id == id)
            });
            for found in found {
                let problems = found.manifest.as_ref().err().cloned().unwrap_or_default();
                if !problems.is_empty() {
                    telemetry::failed(Failure::Manifest);
                }
                match plugins.get_mut(&found.id) {
                    Some(entry) => {
                        entry.problems = problems;
                        entry.found = found;
                    }
                    None => {
                        telemetry::note(Event::Discovered);
                        let awaiting = found.manifest.is_ok() && book.get(&found.id).is_none();
                        if awaiting {
                            telemetry::note(Event::AwaitingReview);
                            fresh.push(
                                found
                                    .manifest
                                    .as_ref()
                                    .map(|manifest| manifest.name.clone())
                                    .unwrap_or_default(),
                            );
                        }
                        plugins.insert(
                            found.id.clone(),
                            Entry {
                                found,
                                running: None,
                                problems,
                                announced: awaiting,
                            },
                        );
                    }
                }
            }
        }
        for name in fresh {
            self.env.toast(
                &format!("{name} wants access"),
                "Review what it can do in Settings › Plugins, then turn it on.",
            );
        }
    }

    fn manifest(&self, id: &str) -> Option<ManifestV3> {
        self.plugins
            .lock()
            .get(id)
            .and_then(|entry| entry.found.manifest.as_ref().ok().cloned())
    }

    fn effective(&self, id: &str) -> Option<grants::Effective> {
        let manifest = self.manifest(id)?;
        let book = self.book.lock();
        Some(grants::effective(&manifest, book.get(id)?))
    }

    pub fn running(&self, id: &str) -> Option<Arc<PluginCtx>> {
        self.plugins.lock().get(id).and_then(|entry| {
            entry
                .running
                .as_ref()
                .map(|running| Arc::clone(&running.ctx))
        })
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.running(id).is_some()
    }

    pub fn ids(&self) -> Vec<String> {
        self.plugins.lock().keys().cloned().collect()
    }

    pub fn enable(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let _serial = self.lifecycle.lock();
        self.enable_locked(id)
    }

    fn enable_locked(self: &Arc<Self>, id: &str) -> Result<(), String> {
        if self.stopped.load(Ordering::Acquire) {
            return Err("Ardia is closing".into());
        }
        if self.is_running(id) {
            return Ok(());
        }
        let started = Instant::now();
        let (dir, manifest) = {
            let plugins = self.plugins.lock();
            let entry = plugins
                .get(id)
                .ok_or_else(|| format!("there's no plugin {id}"))?;
            let manifest = entry
                .found
                .manifest
                .clone()
                .map_err(|problems| problems.join("; "))?;
            (entry.found.dir.clone(), manifest)
        };
        let effective = {
            let book = self.book.lock();
            let grants = book
                .get(id)
                .ok_or("it hasn't been approved in Settings › Plugins")?;
            grants::effective(&manifest, grants)
        };
        if !effective.enabled {
            return Err("it's turned off or asks for new access".into());
        }
        let storage_dir = host::storage::storage_dir(&self.config.data_dir, id);
        std::fs::create_dir_all(&storage_dir).map_err(|error| error.to_string())?;
        let ctx = PluginCtx::new(CtxParts {
            id: id.to_owned(),
            dir: dir.clone(),
            storage_dir,
            manifest: manifest.clone(),
            effective,
            isolated: self.config.isolated,
            env: Arc::clone(&self.env),
            ui: Arc::clone(&self.ui),
            theme: Arc::clone(&self.theme),
            cdp_routes: Arc::clone(&self.cdp_routes),
        });
        let modules = host::modules(&ctx);
        let widgets = plugin_widgets(&WidgetPolicy {
            tab_viewport: effective.tab_viewport,
            webview_origins: if effective.webview_origins {
                manifest.capabilities.webview.clone()
            } else {
                Vec::new()
            },
        });
        let mut config =
            RuntimeConfig::new(Arc::new(DirectorySource::new(dir))).widgets(Arc::new(widgets));
        config.thread_name = format!("ardia-plugin-{id}");
        if let Some(palette) = self.palette.read().clone() {
            config = config.palette(palette);
        }
        for module in &modules {
            config = config.host_module(module.clone());
        }
        let runtime = match ShellRuntime::spawn(config) {
            Ok(runtime) => runtime,
            Err(error) => {
                ctx.teardown.close();
                telemetry::failed(Failure::Runtime);
                return Err(error.message);
            }
        };
        ctx.attach(&runtime, &modules);
        if let Some(main) = manifest.main.as_deref()
            && let Err(error) = runtime.load_blocking(main, LOAD_TIMEOUT)
        {
            ctx.teardown.close();
            self.ui.send(UiOp::Release { owner: ctx.owner() });
            ctx.detach();
            runtime.shutdown(STOP_TIMEOUT);
            telemetry::failed(Failure::Entrypoint);
            let problem = format!("{main}: {}", error.message);
            if let Some(entry) = self.plugins.lock().get_mut(id) {
                entry.problems = vec![problem.clone()];
            }
            return Err(problem);
        }
        self.mount_contributions(&ctx, &runtime);
        let mut plugins = self.plugins.lock();
        match plugins.get_mut(id) {
            Some(entry) => {
                entry.problems.clear();
                entry.running = Some(Running { ctx, runtime });
            }
            None => {
                drop(plugins);
                ctx.teardown.close();
                ctx.detach();
                runtime.shutdown(STOP_TIMEOUT);
                self.ui.send(UiOp::Release {
                    owner: host::owner_of(id),
                });
                return Err(format!("{id} was removed while it started"));
            }
        }
        telemetry::note(Event::Enabled);
        telemetry::took(Timing::Enable, started.elapsed());
        Ok(())
    }

    fn mount_contributions(&self, ctx: &Arc<PluginCtx>, runtime: &ShellRuntime) {
        let owner = ctx.owner();
        let manifest = &ctx.manifest;
        if ctx.effective.private_windows {
            self.ui.send(UiOp::PrivateWindows {
                owner: owner.clone(),
                allowed: true,
            });
        }
        let live = Some(Arc::downgrade(ctx));
        let view = |path: &str, export: &str| ViewMount {
            owner: owner.clone(),
            runtime: runtime.clone(),
            spec: MountSpec::new(path).export(export),
            live: live.clone(),
        };
        for dock in &manifest.docks {
            self.ui.send(UiOp::Dock(
                Box::new(DockMount {
                    view: view(&dock.view, &dock.export),
                    id: dock.id.clone(),
                    title: dock.title.clone(),
                    edge: dock.edge,
                }),
                None,
            ));
        }
        for slot in &manifest.slots {
            if slot.slot == SlotId::WindowRoot && !ctx.effective.window_root {
                continue;
            }
            self.ui.send(UiOp::Slot(
                Box::new(SlotMount {
                    view: view(&slot.view, &slot.export),
                    slot: slot.slot,
                    mode: slot.mode,
                    priority: slot.priority,
                    policy: host::chrome::policy(ctx),
                }),
                None,
            ));
        }
        for shortcut in &manifest.shortcuts {
            self.ui.send(UiOp::Bind(
                Box::new(ShortcutBind {
                    owner: owner.clone(),
                    command: shortcut.command.clone(),
                    keys: shortcut.keys.clone(),
                    when: shortcut.when.clone(),
                    live: live.clone(),
                }),
                None,
            ));
        }
    }

    pub fn disable(&self, id: &str) -> bool {
        let _serial = self.lifecycle.lock();
        self.disable_locked(id)
    }

    fn disable_locked(&self, id: &str) -> bool {
        let running = self
            .plugins
            .lock()
            .get_mut(id)
            .and_then(|entry| entry.running.take());
        let Some(Running { ctx, runtime }) = running else {
            return false;
        };
        let started = Instant::now();
        ctx.teardown.close();
        self.ui.send(UiOp::Release { owner: ctx.owner() });
        ctx.detach();
        if !runtime.shutdown(STOP_TIMEOUT) {
            telemetry::failed(Failure::Teardown);
        }
        telemetry::note(Event::Disabled);
        telemetry::took(Timing::Teardown, started.elapsed());
        true
    }

    pub fn reload(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let _serial = self.lifecycle.lock();
        self.disable_locked(id);
        self.discover();
        telemetry::note(Event::Reloaded);
        self.enable_locked(id)
    }

    pub fn set_grant(&self, id: &str, toggle: AccessToggle, on: bool) -> bool {
        let Some(manifest) = self.manifest(id) else {
            return false;
        };
        let changed = self.book.lock().set(&manifest, toggle, on);
        if changed {
            telemetry::note(Event::GrantChanged);
        }
        changed
    }

    pub fn set_toggle(self: &Arc<Self>, id: &str, toggle: AccessToggle, on: bool) -> bool {
        if !self.set_grant(id, toggle, on) {
            return false;
        }
        let manager = Arc::clone(self);
        let id = id.to_owned();
        let applied =
            crate::counted::thread_under("ardia-plugins-v3", crate::counted::token(), move || {
                manager.apply_toggle(&id, toggle, on);
                manager.env.changed();
            });
        if applied.is_err() {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't apply a plugin grant change");
        }
        true
    }

    pub fn apply_toggle(self: &Arc<Self>, id: &str, toggle: AccessToggle, on: bool) {
        let outcome = match (toggle, on) {
            (AccessToggle::Enabled, true) => self.enable(id),
            (AccessToggle::Enabled, false) => {
                self.disable(id);
                Ok(())
            }
            _ if self.is_running(id) => self.reload(id),
            _ => Ok(()),
        };
        if let Err(problem) = outcome {
            log::warn!(target: "ardia_app::plugins::v3", "{id}: {problem}");
        }
    }

    pub fn install_from(self: &Arc<Self>, source: &Path) -> Result<String, String> {
        let text = discovery::read_manifest_text(source)
            .ok_or_else(|| format!("{} has no readable {MANIFEST_FILE}", source.display()))?;
        let manifest = super::manifest::parse(&text).map_err(|problems| problems.join("; "))?;
        let target = self.roots()[0].0.join(&manifest.id);
        let _serial = self.lifecycle.lock();
        self.disable_locked(&manifest.id);
        let staged = target.with_extension("installing");
        let _ = std::fs::remove_dir_all(&staged);
        let mut budget = (MAX_INSTALL_BYTES, MAX_INSTALL_FILES);
        copy_tree(source, &staged, &mut budget).inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&staged);
        })?;
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staged, &target).map_err(|error| error.to_string())?;
        self.discover();
        self.env.changed();
        Ok(manifest.id)
    }

    pub fn uninstall(&self, id: &str) -> Result<(), String> {
        if !valid_id(id) {
            return Err(format!("{id:?} isn't a plugin id"));
        }
        let _serial = self.lifecycle.lock();
        self.disable_locked(id);
        let installed = self.roots()[0].0.join(id);
        if installed.is_dir() {
            std::fs::remove_dir_all(&installed).map_err(|error| error.to_string())?;
        }
        self.book.lock().forget(id);
        self.plugins.lock().remove(id);
        self.discover();
        self.env.changed();
        Ok(())
    }

    pub fn shutdown(&self) -> usize {
        self.stopped.store(true, Ordering::Release);
        let _serial = self.lifecycle.lock();
        let all: Vec<Running> = self
            .plugins
            .lock()
            .values_mut()
            .filter_map(|entry| entry.running.take())
            .collect();
        let count = all.len();
        let deadline = Instant::now() + SHUTDOWN_BUDGET;
        let (stopped, waiting) = std::sync::mpsc::channel();
        let mut stopping = 0;
        for Running { ctx, runtime } in all {
            let ui = Arc::clone(&self.ui);
            let stopped = stopped.clone();
            let started = crate::counted::thread_under(
                "ardia-plugins-v3-stop",
                crate::counted::token(),
                move || {
                    ctx.teardown.close();
                    ui.send(UiOp::Release { owner: ctx.owner() });
                    ctx.detach();
                    runtime.shutdown(STOP_TIMEOUT);
                    let _ = stopped.send(());
                },
            );
            stopping += usize::from(started.is_ok());
        }
        drop(stopped);
        for _ in 0..stopping {
            let left = deadline.saturating_duration_since(Instant::now());
            if waiting.recv_timeout(left).is_err() {
                break;
            }
        }
        if count > 0 {
            telemetry::note_many(Event::ShutDown, count as u64);
        }
        count
    }

    pub fn route_cdp(&self, payload: &serde_json::Value) -> bool {
        self.cdp_routes.route(payload)
    }

    pub fn fire(&self, owner: &str, command: &str) -> bool {
        let Some(ctx) = host::id_of_owner(owner).and_then(|id| self.running(id)) else {
            return false;
        };
        let payload = json!({ "command": command });
        let shortcut = ctx.emit(host::shortcuts::MODULE, host::shortcuts::FIRED, &payload);
        let chrome = ctx.emit(host::chrome::MODULE, host::chrome::COMMAND, &payload);
        shortcut || chrome
    }

    pub fn set_theme(&self, palette: ThemePalette, dark: bool) -> bool {
        let revision = self.theme.read().revision + 1;
        let info = theme_info(&palette, dark, revision);
        {
            let mut theme = self.theme.write();
            if theme.dark == info.dark && theme.tokens == info.tokens {
                return false;
            }
            *theme = info.clone();
        }
        *self.palette.write() = Some(palette.clone());
        let running: Vec<(Arc<PluginCtx>, ShellRuntime)> = self
            .plugins
            .lock()
            .values()
            .filter_map(|entry| {
                entry
                    .running
                    .as_ref()
                    .map(|running| (Arc::clone(&running.ctx), running.runtime.clone()))
            })
            .collect();
        for (ctx, runtime) in running {
            runtime.set_palette(palette.clone());
            ctx.emit(host::theme::MODULE, host::theme::CHANGED, &info.to_json());
        }
        true
    }

    pub fn has_running(&self) -> bool {
        self.plugins
            .lock()
            .values()
            .any(|entry| entry.running.is_some())
    }

    pub fn disclosures(&self) -> Vec<AccessDisclosure> {
        let book = self.book.lock();
        self.plugins
            .lock()
            .values()
            .map(|entry| match entry.found.manifest.as_ref() {
                Ok(manifest) => AccessDisclosure {
                    id: manifest.id.clone(),
                    title: manifest.name.clone(),
                    version: manifest.version.clone(),
                    description: manifest.description.clone(),
                    items: grants::access_items(manifest),
                    toggles: grants::toggles(manifest, book.get(&manifest.id)),
                    running: entry.running.is_some(),
                    needs_review: (entry.announced && book.get(&manifest.id).is_none())
                        || grants::needs_review(manifest, book.get(&manifest.id)),
                    problems: entry.problems.clone(),
                },
                Err(problems) => AccessDisclosure {
                    id: entry.found.id.clone(),
                    title: entry.found.id.clone(),
                    problems: problems.clone(),
                    ..AccessDisclosure::default()
                },
            })
            .collect()
    }
}

fn copy_tree(from: &Path, to: &Path, budget: &mut (u64, usize)) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        if budget.1 == 0 {
            return Err(format!("a plugin holds at most {MAX_INSTALL_FILES} files"));
        }
        budget.1 -= 1;
        if kind.is_dir() {
            copy_tree(&entry.path(), &to.join(&name), budget)?;
        } else if kind.is_file() {
            let size = entry.metadata().map_err(|error| error.to_string())?.len();
            if size > budget.0 {
                return Err(format!(
                    "a plugin holds at most {} MB",
                    MAX_INSTALL_BYTES / 1024 / 1024
                ));
            }
            budget.0 -= size;
            std::fs::copy(entry.path(), to.join(&name)).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}
