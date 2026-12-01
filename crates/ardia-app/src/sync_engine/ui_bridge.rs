use std::path::Path;
use std::sync::Arc;

use ardia_state::ProfileId;
use ardia_ui::host_data::{HostTopics, SyncDevice, SyncFolderState, SyncStatus, SyncedProfile};
use ardia_ui::sync_api::{SyncAction, SyncAnswer, SyncReply};

use super::SyncEngine;
use crate::coordinator::AppCoordinator;

type Waiter = Box<dyn FnOnce(Option<Arc<SyncEngine>>) + Send>;

pub struct ChoiceAck(Option<Box<dyn FnOnce(bool) + Send>>);

impl ChoiceAck {
    pub fn new(reply: impl FnOnce(bool) + Send + 'static) -> Self {
        Self(Some(Box::new(reply)))
    }

    pub fn answer(mut self, landed: bool) {
        if let Some(reply) = self.0.take() {
            reply(landed);
        }
    }
}

impl Drop for ChoiceAck {
    fn drop(&mut self) {
        if let Some(reply) = self.0.take() {
            reply(false);
        }
    }
}

pub struct HeldChoice {
    choice: SyncChoice,
    ack: Option<ChoiceAck>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SyncChoice {
    Type(String, bool),
    Profile(ProfileId, bool),
    OpenTabs(ProfileId, bool),
    Stop,
}

#[derive(Default)]
pub struct SyncInit {
    building: bool,
    waiters: Vec<Waiter>,
    choices: Vec<HeldChoice>,
}

impl SyncInit {
    pub fn building(&self) -> bool {
        self.building
    }
}

pub fn engine(coordinator: &AppCoordinator) -> Option<Arc<SyncEngine>> {
    if let Some(engine) = running(coordinator) {
        return Some(engine);
    }
    warm(coordinator);
    None
}

pub fn when_ready(
    coordinator: &AppCoordinator,
    then: impl FnOnce(Option<Arc<SyncEngine>>) + Send + 'static,
) {
    if !can_build(coordinator) && running(coordinator).is_none() {
        then(None);
        return;
    }
    let known = {
        let mut bridge = coordinator.bridge.lock();
        let known = bridge.sync_engine.clone();
        if known.is_none() {
            bridge.sync_init.waiters.push(Box::new(then));
            None
        } else {
            Some((known, then))
        }
    };
    match known {
        Some((engine, then)) => then(engine),
        None => warm(coordinator),
    }
}

pub fn choose(coordinator: &AppCoordinator, choice: SyncChoice) {
    choose_then(coordinator, choice, None);
}

pub fn choose_then(coordinator: &AppCoordinator, choice: SyncChoice, ack: Option<ChoiceAck>) {
    let held = HeldChoice { choice, ack };
    if let Some(engine) = running(coordinator) {
        apply_choice(&engine, held);
        return;
    }
    if can_build(coordinator) {
        coordinator.bridge.lock().sync_init.choices.push(held);
        ardia_telemetry::counts::count("sync_choices_held_for_cold_init");
        coordinator.signal.emit(HostTopics::SYNC);
        warm(coordinator);
        return;
    }
    save_choices(coordinator, vec![held]);
}

fn apply_choice(engine: &Arc<SyncEngine>, held: HeldChoice) {
    let HeldChoice { choice, ack } = held;
    match choice {
        SyncChoice::Type(data_type, on) => engine.queue_type_synced_then(&data_type, on, ack),
        SyncChoice::Profile(profile, on) => engine.queue_profile_synced_then(&profile, on, ack),
        SyncChoice::OpenTabs(profile, on) => engine.queue_open_tabs_synced_then(&profile, on, ack),
        SyncChoice::Stop => {
            if let Some(ack) = ack {
                ack.answer(true);
            }
        }
    }
}

fn take_choices(coordinator: &AppCoordinator) -> Vec<HeldChoice> {
    std::mem::take(&mut coordinator.bridge.lock().sync_init.choices)
}

fn save_choices(coordinator: &AppCoordinator, held: Vec<HeldChoice>) {
    let _ = save_choices_then(coordinator, held, false);
}

fn save_choices_then(coordinator: &AppCoordinator, held: Vec<HeldChoice>, closing: bool) -> bool {
    let (choices, acks): (Vec<SyncChoice>, Vec<Option<ChoiceAck>>) =
        held.into_iter().map(|held| (held.choice, held.ack)).unzip();
    let (landed, saved) = write_held_choices(coordinator, &choices, closing);
    for (ack, landed) in acks.into_iter().zip(landed) {
        if let Some(ack) = ack {
            ack.answer(landed);
        }
    }
    saved
}

fn write_held_choices(
    coordinator: &AppCoordinator,
    choices: &[SyncChoice],
    closing: bool,
) -> (Vec<bool>, bool) {
    let Some(data_dir) = coordinator.config.data_dir.clone() else {
        return (vec![false; choices.len()], true);
    };
    let building = coordinator.bridge.lock().sync_init.building;
    if choices.is_empty() && !(closing && building) {
        return (Vec::new(), true);
    }
    write_choices(coordinator, &data_dir, choices, closing)
}

fn write_choices(
    coordinator: &AppCoordinator,
    data_dir: &Path,
    choices: &[SyncChoice],
    closing: bool,
) -> (Vec<bool>, bool) {
    let key_store = super::keys::store_for(data_dir, coordinator.config.scratch);
    write_choices_each(
        &coordinator.store,
        Arc::from(key_store),
        Arc::new(super::store::RealFs),
        data_dir,
        choices,
        closing,
    )
}

#[cfg(test)]
pub(super) fn write_choices_on(
    browser: &Arc<ardia_state::BrowserStore>,
    key_store: Arc<dyn super::keys::KeyStore>,
    fs: Arc<dyn super::store::Durable>,
    data_dir: &Path,
    choices: &[SyncChoice],
    closing: bool,
) -> bool {
    write_choices_each(browser, key_store, fs, data_dir, choices, closing).1
}

fn write_choices_each(
    browser: &Arc<ardia_state::BrowserStore>,
    key_store: Arc<dyn super::keys::KeyStore>,
    fs: Arc<dyn super::store::Durable>,
    data_dir: &Path,
    choices: &[SyncChoice],
    closing: bool,
) -> (Vec<bool>, bool) {
    use super::store::{self, Txn};
    let mut landed = vec![false; choices.len()];
    let outside = super::outside::EngineOutside::new(
        super::host::SyncHost::detached(browser.clone()),
        key_store,
        Arc::new(super::keys::KeyState::default()),
        super::vault::ubiquity(),
    );
    let key_for = |_: &str| None;
    let handle = match store::migrate::open(data_dir, fs.clone(), &key_for) {
        Ok(handle) => handle,
        Err(problem) => {
            log::warn!("[sync] a sync choice wasn't saved: {problem}");
            return (landed, false);
        }
    };
    let mut saved = Ok(());
    for (at, choice) in choices.iter().enumerate() {
        let held = handle.lock();
        let waiting = match store::migrate::still_deferred(fs.as_ref(), data_dir) {
            Ok(waiting) => waiting,
            Err(problem) => {
                saved = Err(format!("sync.json couldn't be checked: {problem}"));
                break;
            }
        };
        if waiting {
            let written = match choice {
                SyncChoice::Stop => {
                    drop(held);
                    write_unmigrated(&handle, data_dir, fs.as_ref(), choice)
                }
                _ => write_unmigrated(&handle, data_dir, fs.as_ref(), choice),
            };
            match written {
                Ok(Unmigrated::Saved) => landed[at] = true,
                Ok(Unmigrated::Unconfirmed(problem)) => {
                    landed[at] = true;
                    saved = Err(problem);
                    break;
                }
                Ok(Unmigrated::DoesntApply) => {}
                Err(problem) => {
                    saved = Err(problem);
                    break;
                }
            }
            continue;
        }
        drop(held);
        let mut sync = handle.lock();
        let base = sync.head().id;
        let mut doc = (*sync.head().doc).clone();
        let step = match choice {
            SyncChoice::Type(data_type, on) => {
                doc.types.insert(data_type.clone(), *on);
                sync.commit(
                    base,
                    Txn {
                        doc: Some(doc),
                        ..Txn::default()
                    },
                )
            }
            SyncChoice::Profile(profile, on) => {
                if !crate::profile_sync::mark_profile_synced(&mut doc, profile, *on) {
                    continue;
                }
                sync.commit(
                    base,
                    Txn {
                        doc: Some(doc),
                        ..Txn::default()
                    },
                )
            }
            SyncChoice::OpenTabs(profile, on) => {
                if !doc.profiles.contains_key(profile.as_str()) {
                    continue;
                }
                crate::profile_sync::mark_open_tabs_synced(&mut doc, profile, *on);
                sync.commit(
                    base,
                    Txn {
                        doc: Some(doc),
                        ..Txn::default()
                    },
                )
            }
            SyncChoice::Stop if !doc.enabled => Ok(base),
            SyncChoice::Stop => {
                let mut off = ardia_state::sync::SyncDoc {
                    folder: doc.folder.take(),
                    types: std::mem::take(&mut doc.types),
                    ..ardia_state::sync::SyncDoc::default()
                };
                super::commits::carry_legacy_markers(&doc, &mut off);
                sync.stop(base, off, None)
            }
        };
        {
            let now = sync.head().doc.clone();
            match now.enabled {
                true => outside.using(now.device_id.as_deref(), now.folder.as_deref()),
                false => outside.using(None, None),
            }
        }
        sync.run_effects(&outside, false);
        landed[at] = matches!(step, Ok(_) | Err(super::store::CommitError::Unsynced(_)));
        if let Err(problem) = step {
            saved = Err(problem.to_string());
            break;
        }
    }
    if let Err(problem) = handle.lock().flush_acks() {
        log::warn!("[sync] a finished sync step wasn't recorded: {problem}");
        if saved.is_ok() {
            saved = Err(problem.to_string());
        }
    }
    if closing {
        handle.lock().close();
    }
    match &saved {
        Ok(()) if !choices.is_empty() => {
            ardia_telemetry::counts::add("sync_choices_saved_at_quit", choices.len() as u64)
        }
        Ok(()) => {}
        Err(problem) => log::warn!("[sync] a sync choice wasn't saved: {problem}"),
    }
    (landed, saved.is_ok())
}

enum Unmigrated {
    Saved,
    Unconfirmed(String),
    DoesntApply,
}

fn write_unmigrated(
    handle: &super::store::StoreHandle,
    data_dir: &Path,
    fs: &dyn super::store::Durable,
    choice: &SyncChoice,
) -> Result<Unmigrated, String> {
    let dir = ardia_state::DataDir::new(data_dir);
    let mut doc = if matches!(choice, SyncChoice::Stop) {
        match super::store::migrate::read_legacy_doc(fs, data_dir) {
            Ok(super::store::migrate::LegacyDoc::Doc(doc)) => *doc,
            Ok(_) => return Err("sync.json isn't waiting to move anymore".into()),
            Err(problem) => return Err(format!("sync.json couldn't be read: {problem}")),
        }
    } else {
        super::store::migrate::editable_legacy_doc(fs, data_dir)?
    };
    match choice {
        SyncChoice::Type(data_type, on) => {
            doc.types.insert(data_type.clone(), *on);
        }
        SyncChoice::Profile(profile, on) => {
            if !crate::profile_sync::mark_profile_synced(&mut doc, profile, *on) {
                return Ok(Unmigrated::DoesntApply);
            }
        }
        SyncChoice::OpenTabs(profile, on) => {
            if !doc.profiles.contains_key(profile.as_str()) {
                return Ok(Unmigrated::DoesntApply);
            }
            crate::profile_sync::mark_open_tabs_synced(&mut doc, profile, *on);
        }
        SyncChoice::Stop => {
            let off = ardia_state::sync::SyncDoc {
                folder: doc.folder.take(),
                types: std::mem::take(&mut doc.types),
                ..ardia_state::sync::SyncDoc::default()
            };
            return match super::store::migrate::stop_unmigrated(handle, data_dir, fs, off, None) {
                Ok(_) => Ok(Unmigrated::Saved),
                Err(super::store::CommitError::Unsynced(problem)) => {
                    Ok(Unmigrated::Unconfirmed(problem))
                }
                Err(problem) => Err(problem.to_string()),
            };
        }
    }
    match ardia_state::persistence::documents::save_sync(&dir, &doc) {
        Ok(true) => Ok(Unmigrated::Saved),
        Ok(false) => Err("sync.json wasn't written".into()),
        Err(problem) => Err(problem.to_string()),
    }
}

fn preview_choices(coordinator: &AppCoordinator, status: &mut SyncStatus) {
    for held in &coordinator.bridge.lock().sync_init.choices {
        match &held.choice {
            SyncChoice::Type(data_type, on) => {
                status.data_types.insert(data_type.clone(), *on);
            }
            SyncChoice::Profile(profile, on) => {
                if let Some(link) = status
                    .profiles
                    .iter_mut()
                    .find(|link| link.profile_id == *profile)
                {
                    link.enabled = *on;
                }
            }
            SyncChoice::OpenTabs(..) => {}
            SyncChoice::Stop => {
                status.enabled = false;
                status.folder_state = SyncFolderState::Unset;
            }
        }
    }
}

pub(crate) fn can_build(coordinator: &AppCoordinator) -> bool {
    !coordinator.is_shutting_down() && coordinator.config.data_dir.is_some()
}

fn warm(coordinator: &AppCoordinator) {
    if !can_build(coordinator) {
        answer_waiters(coordinator, None);
        return;
    }
    let Some(data_dir) = coordinator.config.data_dir.clone() else {
        return;
    };
    {
        let mut bridge = coordinator.bridge.lock();
        if bridge.sync_engine.is_some() || bridge.sync_init.building {
            return;
        }
        bridge.sync_init.building = true;
    }
    let scratch = coordinator.config.scratch;
    let store = coordinator.store.clone();
    let me = coordinator.weak();
    let consent = ardia_telemetry::counts::consent_in_scope();
    let spawned = std::thread::Builder::new()
        .name("ardia-sync-init".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            let engine = SyncEngine::new(&data_dir, scratch, store.clone(), Some(me.clone()));
            ardia_telemetry::counts::counting_under(consent.clone(), || engine.prepare());
            let shared =
                crate::shared_folders::SharedFolders::new(&data_dir, scratch, store, me.clone());
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                "sync_cold_init_ms",
                started.elapsed().as_millis().min(u128::from(u32::MAX)) as u64,
            );
            ardia_telemetry::counts::add_for(consent.as_ref(), "sync_cold_inits", 1);
            if let Some(coordinator) = me.upgrade() {
                coordinator.post(move |coordinator| install(coordinator, engine, shared));
            }
        });
    if let Err(problem) = spawned {
        log::warn!("[sync] sync couldn't start in the background: {problem}");
        coordinator.bridge.lock().sync_init.building = false;
        let held = take_choices(coordinator);
        save_choices(coordinator, held);
        answer_waiters(coordinator, None);
    }
}

fn answer_waiters(coordinator: &AppCoordinator, engine: Option<Arc<SyncEngine>>) {
    let waiters = std::mem::take(&mut coordinator.bridge.lock().sync_init.waiters);
    for waiter in waiters {
        waiter(engine.clone());
    }
}

fn install(
    coordinator: &AppCoordinator,
    engine: Arc<SyncEngine>,
    shared: Arc<crate::shared_folders::SharedFolders>,
) {
    let known = {
        let mut bridge = coordinator.bridge.lock();
        bridge.sync_init.building = false;
        bridge.sync_engine.clone()
    };
    if known.is_some() || coordinator.is_shutting_down() {
        let held = take_choices(coordinator);
        match &known {
            Some(running) => held
                .into_iter()
                .for_each(|choice| apply_choice(running, choice)),
            None => save_choices(coordinator, held),
        }
        answer_waiters(coordinator, known);
        return;
    }
    let me = coordinator.weak();
    engine.set_sink(Box::new(move |_| {
        if let Some(coordinator) = me.upgrade() {
            coordinator.signal.emit(HostTopics::SYNC);
        }
    }));
    let held = {
        let mut bridge = coordinator.bridge.lock();
        bridge.sync_engine = Some(engine.clone());
        bridge.shared_folders = Some(shared.clone());
        std::mem::take(&mut bridge.sync_init.choices)
    };
    for choice in held {
        apply_choice(&engine, choice);
    }
    super::recovery_kit::remove_temporary_kits_in_background();
    shared.start();
    watch_store(coordinator, &engine);
    engine.start_loop();
    coordinator.signal.emit(HostTopics::SYNC);
    answer_waiters(coordinator, Some(engine));
}

pub fn running(coordinator: &AppCoordinator) -> Option<Arc<SyncEngine>> {
    coordinator.bridge.lock().sync_engine.clone()
}

pub fn shutdown(coordinator: &AppCoordinator) -> bool {
    shutdown_within(coordinator, crate::sync_engine::QUIT_WAIT)
}

pub fn shutdown_within(coordinator: &AppCoordinator, wait: std::time::Duration) -> bool {
    shutdown_by(coordinator, std::time::Instant::now() + wait).succeeded
}

pub fn shutdown_by(
    coordinator: &AppCoordinator,
    deadline: std::time::Instant,
) -> ardia_state::settled::Settled {
    use ardia_state::settled::Settled;
    if let Some(engine) = running(coordinator) {
        engine.host().stop_waiting_for_main();
    }
    let held = take_choices(coordinator);
    let choices_saved = save_choices_then(coordinator, held, true);
    let folders =
        shared_folders(coordinator).map_or(Settled::DONE, |shared| shared.stop_by(deadline));
    let engine = running(coordinator).map_or(Settled::DONE, |engine| engine.shutdown_by(deadline));
    Settled::of(true, choices_saved).and(folders).and(engine)
}

pub fn shared_folders(
    coordinator: &AppCoordinator,
) -> Option<Arc<crate::shared_folders::SharedFolders>> {
    coordinator.bridge.lock().shared_folders.clone()
}

fn watch_store(coordinator: &AppCoordinator, engine: &Arc<SyncEngine>) {
    use ardia_state::actions::Topics;
    let previous = parking_lot::Mutex::new(coordinator.store.snapshot());
    let weak = Arc::downgrade(engine);
    let shared = shared_folders(coordinator).map(|s| Arc::downgrade(&s));
    let topics = Topics::TABS
        | Topics::BOOKMARKS
        | Topics::SETTINGS
        | Topics::PROFILES
        | Topics::GROUPS
        | Topics::WINDOWS
        | Topics::PINS
        | Topics::FOCUS;
    let subscription =
        coordinator
            .store
            .subscribe(ardia_state::Interest::Topics(topics), move |update| {
                if let Some(shared) = shared.as_ref().and_then(std::sync::Weak::upgrade)
                    && update
                        .changes
                        .topics
                        .intersects(Topics::TABS | Topics::GROUPS | Topics::WINDOWS | Topics::FOCUS)
                {
                    shared.note_store_change();
                }
                let Some(engine) = weak.upgrade() else { return };
                let prev = std::mem::replace(&mut *previous.lock(), update.state.clone());
                engine.note_pin_choices(&prev, &update.state);
                if !engine.enabled() {
                    return;
                }
                let closes = super::adapters::pinned::open_tabs::closed_open_tabs(
                    &prev,
                    &update.state,
                    engine.host().quitting(),
                );
                engine.record_open_tab_closes(&closes);
                let edited = update.changes.topics.intersects(
                    Topics::BOOKMARKS | Topics::SETTINGS | Topics::PROFILES | Topics::GROUPS,
                );
                if edited {
                    engine.note_store_edit();
                }
            });
    std::mem::forget(subscription);
}

pub fn status(coordinator: &AppCoordinator) -> SyncStatus {
    let mut base = coordinator.bridge.lock().sync_status.clone();
    if let Some(shared) = shared_folders(coordinator) {
        base.shared_folders = shared.statuses();
    }
    let Some(engine) = running(coordinator) else {
        preview_choices(coordinator, &mut base);
        return base;
    };
    let published = engine.published();
    let fallback = if base.folder == published.folder {
        (base.folder_state.clone(), base.folder_exists)
    } else {
        (SyncFolderState::Reachable, published.folder.is_some())
    };
    let (probed_state, folder_exists) =
        crate::sync_status::probed_folder(coordinator, published.folder.as_deref(), fallback);
    let folder_state = if published.enabled {
        probed_state
    } else {
        SyncFolderState::Unset
    };
    let mut status = SyncStatus {
        loaded: base.loaded,
        enabled: published.enabled,
        joining: published.joining,
        folder: published.folder.clone(),
        folder_exists,
        folder_state,
        device_id: published.device_id.clone(),
        last_synced_at: published.last_synced_at,
        setup_at: published.setup_at,
        data_types: published.types.clone(),
        profiles: published
            .profiles
            .iter()
            .map(|(profile_id, enabled)| SyncedProfile {
                profile_id: profile_id.clone(),
                enabled: *enabled,
            })
            .collect(),
        devices: published
            .view
            .devices
            .iter()
            .map(|d| SyncDevice {
                id: d.id.clone(),
                name: d.name.clone(),
                current: d.current,
                last_seen: d.last_seen,
                kind: d.kind,
                receives_tabs: d.receives_tabs,
                version: d.version.clone(),
                os: d.os.clone(),
            })
            .collect::<Vec<_>>(),
        errors: base.errors.clone(),
        engine: published.view.clone(),
        shared_folders: base.shared_folders.clone(),
    };
    if status.devices.is_empty() {
        status.devices = base.devices;
    }
    status
}

pub fn action(coordinator: &AppCoordinator, action: SyncAction) -> SyncReply {
    if matches!(action, SyncAction::Stop { .. })
        && running(coordinator).is_none()
        && can_build(coordinator)
    {
        coordinator
            .bridge
            .lock()
            .sync_init
            .choices
            .push(HeldChoice {
                choice: SyncChoice::Stop,
                ack: None,
            });
        ardia_telemetry::counts::count("sync_choices_held_for_cold_init");
    }
    let (sender, reply) = futures::channel::oneshot::channel();
    when_ready(coordinator, move |engine| {
        let Some(engine) = engine else {
            let _ = sender.send(SyncAnswer::Failed(
                "Sync isn’t available in this build.".to_owned(),
            ));
            return;
        };
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-sync-action".into())
            .spawn(move || {
                let _counting = carried.enter();
                let answer = super::actions::run(&engine, action);
                engine.publish(None);
                let _ = sender.send(answer);
            });
        if let Err(problem) = spawned {
            log::warn!("[sync] the sync action couldn't start: {problem}");
        }
    });
    reply
}
