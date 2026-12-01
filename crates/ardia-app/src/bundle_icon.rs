use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};

pub const WRITTEN_KEY: &str = "ACAppIconWritten";
pub const CHOSEN_KEY: &str = "ACAppIconChosen";
pub const CUSTOM_ICON_FILE: &str = "Icon\r";
pub const WRITTEN_LIMIT: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Disk {
    None,
    Ours(String),
    Foreign,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Keep,
    Write,
    Clear,
}

pub fn step(shown: &str, disk: &Disk, chosen: bool) -> Step {
    match (shown, disk) {
        ("default", Disk::Ours(_)) => Step::Clear,
        ("default", _) => Step::Keep,
        (_, Disk::Ours(id)) if id == shown => Step::Keep,
        (_, Disk::Ours(_)) | (_, Disk::None) => Step::Write,
        (_, Disk::Foreign) if chosen => Step::Write,
        (_, Disk::Foreign) => Step::Keep,
    }
}

pub fn state(shown: &str, disk: &Disk) -> &'static str {
    match (shown, disk) {
        ("default", Disk::Ours(_)) => "missing",
        (_, Disk::Foreign) => "other",
        ("default", _) => "default",
        (_, Disk::Ours(id)) if id == shown => "picked",
        _ => "missing",
    }
}

pub const ENGINE_HELPERS: &str =
    "Contents/Frameworks/Chromium Framework.framework/Versions/Current/Helpers";

pub fn alert_helpers(app: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(app.join(ENGINE_HELPERS)) else {
        return Vec::new();
    };
    let mut helpers: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with("Alerts).app"))
                && std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
        })
        .collect();
    helpers.sort();
    helpers
}

pub fn helper_written_key(helper: &Path) -> String {
    let name = helper
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("helper");
    let slug: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    format!("{WRITTEN_KEY}.{slug}")
}

pub fn custom_icon_path(bundle: &Path) -> PathBuf {
    bundle.join(CUSTOM_ICON_FILE)
}

pub fn chosen_key(bundle: &Path) -> String {
    format!("{CHOSEN_KEY}:{}", bundle.display())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fork {
    Absent,
    Unreadable,
    NoIcon,
    Icon(String),
}

pub fn holds_no_resources(fork: &[u8]) -> bool {
    fork.len() >= 16 && fork[8..12] == [0, 0, 0, 0]
}

pub fn has_custom_icon(bundle: &Path) -> bool {
    let file = custom_icon_path(bundle);
    match std::fs::symlink_metadata(&file) {
        Ok(_) => {}
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    }
    let mut fork = file.into_os_string();
    fork.push("/..namedfork/rsrc");
    match std::fs::metadata(fork) {
        Ok(meta) => meta.len() > 0,
        Err(problem) => problem.kind() != std::io::ErrorKind::NotFound,
    }
}

pub fn fork(bundle: &Path) -> Fork {
    let file = custom_icon_path(bundle);
    match std::fs::symlink_metadata(&file) {
        Ok(_) => {}
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => return Fork::Absent,
        Err(_) => return Fork::Unreadable,
    }
    let mut fork = file.into_os_string();
    fork.push("/..namedfork/rsrc");
    match std::fs::read(fork) {
        Ok(bytes) if bytes.is_empty() => Fork::Absent,
        Ok(bytes) if holds_no_resources(&bytes) => Fork::NoIcon,
        Ok(bytes) => Fork::Icon(
            Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        ),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Fork::Absent,
        Err(_) => Fork::Unreadable,
    }
}

pub fn disk_of(fork: &Fork, written: &[(String, String)]) -> Disk {
    let current = match fork {
        Fork::Absent => return Disk::None,
        Fork::Unreadable => return Disk::Foreign,
        Fork::NoIcon => return Disk::Ours(String::new()),
        Fork::Icon(current) => current,
    };
    match written.iter().rev().find(|(fp, _)| fp == current) {
        Some((_, id)) => Disk::Ours(id.clone()),
        None => Disk::Foreign,
    }
}

pub fn remembered(
    written: &[(String, String)],
    fingerprint: &str,
    id: &str,
) -> Vec<(String, String)> {
    let mut kept: Vec<(String, String)> = written
        .iter()
        .filter(|(fp, _)| fp != fingerprint)
        .cloned()
        .collect();
    kept.push((fingerprint.to_owned(), id.to_owned()));
    let extra = kept.len().saturating_sub(WRITTEN_LIMIT);
    kept.drain(..extra);
    kept
}

static SET_ICON: Mutex<()> = Mutex::new(());

fn set_icon_alone(disk: &dyn IconDisk, id: Option<&str>) -> bool {
    let done = {
        let _alone = SET_ICON.lock().unwrap_or_else(|p| p.into_inner());
        disk.set_icon(id)
    };
    disk.after_set_icon(done);
    done
}

#[cfg(target_os = "macos")]
fn in_pool(work: impl FnOnce()) {
    objc2::rc::autoreleasepool(|_| work());
}

#[cfg(not(target_os = "macos"))]
fn in_pool(work: impl FnOnce()) {
    work();
}

pub trait IconDisk: Send + Sync {
    fn after_set_icon(&self, _done: bool) {}
    fn written(&self) -> Vec<(String, String)>;
    fn remember(&self, written: Vec<(String, String)>);
    fn chosen(&self) -> Option<String>;
    fn choose(&self, id: Option<&str>);
    fn fork(&self) -> Fork;
    fn writable(&self) -> bool;
    fn set_icon(&self, id: Option<&str>) -> bool;
}

#[derive(Default)]
struct Queue {
    latest: u64,
    picks: u64,
}

struct Claim {
    pick: Option<String>,
    serial: u64,
}

pub struct BundleIconWriter {
    disk: Arc<dyn IconDisk>,
    queue: Mutex<Queue>,
    work: Mutex<()>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Synced {
    pub step: Step,
    pub ok: bool,
}

impl BundleIconWriter {
    pub fn new(disk: Arc<dyn IconDisk>) -> Arc<Self> {
        Arc::new(BundleIconWriter {
            disk,
            queue: Mutex::new(Queue::default()),
            work: Mutex::new(()),
        })
    }

    fn disk_now(&self) -> Disk {
        disk_of(&self.disk.fork(), &self.disk.written())
    }

    pub fn state_now(&self, shown: &str) -> &'static str {
        let _turn = self.work.lock().unwrap_or_else(|p| p.into_inner());
        state(shown, &self.disk_now())
    }

    fn ticket(&self, picked: Option<&str>) -> u64 {
        let mut queue = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        queue.latest += 1;
        if picked.is_some() {
            queue.picks += 1;
            self.disk.choose(picked);
        }
        queue.latest
    }

    fn claim(&self, ticket: u64) -> Option<Claim> {
        let queue = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        (ticket == queue.latest).then(|| Claim {
            pick: self.disk.chosen(),
            serial: queue.picks,
        })
    }

    fn landed(&self, claim: &Claim) {
        let queue = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        if queue.picks == claim.serial && self.disk.chosen() == claim.pick {
            self.disk.choose(None);
        }
    }

    pub fn sync_now(&self, ticket: u64, shown: &str) -> Option<Synced> {
        let _turn = self.work.lock().unwrap_or_else(|p| p.into_inner());
        let claim = self.claim(ticket)?;
        let chosen = claim.pick.as_deref() == Some(shown);
        let step = step(shown, &self.disk_now(), chosen);
        let can_write = step == Step::Keep || self.disk.writable();
        let ok = match step {
            Step::Keep => true,
            Step::Write => {
                can_write
                    && set_icon_alone(self.disk.as_ref(), Some(shown))
                    && match self.disk.fork() {
                        Fork::Icon(written) => {
                            self.disk
                                .remember(remembered(&self.disk.written(), &written, shown));
                            true
                        }
                        Fork::Absent | Fork::Unreadable | Fork::NoIcon => false,
                    }
            }
            Step::Clear => can_write && set_icon_alone(self.disk.as_ref(), None),
        };
        if !ok && can_write {
            log::warn!(
                "couldn't {} the {shown} app icon on the bundle; Finder keeps the one it shows",
                if step == Step::Clear { "remove" } else { "set" }
            );
        }
        if ok && chosen {
            self.landed(&claim);
        }
        Some(Synced { step, ok })
    }

    pub fn sync(
        self: &Arc<Self>,
        shown: &str,
        picked: Option<&str>,
        then: impl FnOnce(Synced) + Send + 'static,
    ) {
        let ticket = self.ticket(picked);
        let me = Arc::clone(self);
        let shown = shown.to_owned();
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-bundle-icon".into())
            .spawn(move || {
                let _counting = carried.enter();
                in_pool(|| {
                    if let Some(synced) = me.sync_now(ticket, &shown) {
                        then(synced);
                    }
                });
            });
        if let Err(problem) = spawned {
            log::warn!("the bundle icon sync didn't start: {problem}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_and_states_match_the_old_writer() {
        let ours = |id: &str| Disk::Ours(id.into());
        assert_eq!(step("default", &ours("plum"), false), Step::Clear);
        assert_eq!(step("default", &Disk::None, true), Step::Keep);
        assert_eq!(step("default", &Disk::Foreign, true), Step::Keep);
        assert_eq!(step("plum", &ours("plum"), false), Step::Keep);
        assert_eq!(step("plum", &ours("noir"), false), Step::Write);
        assert_eq!(step("plum", &Disk::None, false), Step::Write);
        assert_eq!(step("plum", &Disk::Foreign, false), Step::Keep);
        assert_eq!(step("plum", &Disk::Foreign, true), Step::Write);
        assert_eq!(state("default", &ours("plum")), "missing");
        assert_eq!(state("default", &Disk::Foreign), "other");
        assert_eq!(state("plum", &Disk::Foreign), "other");
        assert_eq!(state("default", &Disk::None), "default");
        assert_eq!(state("plum", &ours("plum")), "picked");
        assert_eq!(state("plum", &ours("noir")), "missing");
        assert_eq!(state("plum", &Disk::None), "missing");
    }

    #[test]
    fn the_engines_alert_helpers_are_found_and_keep_their_own_records() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Ardia.app");
        let helpers = app.join(ENGINE_HELPERS);
        for name in [
            "Chromium Helper.app",
            "Chromium Helper (Alerts).app",
            "Chromium Helper (Aperitif Alerts).app",
            "Chromium Helper (GPU).app",
        ] {
            std::fs::create_dir_all(helpers.join(name)).unwrap();
        }
        std::fs::write(helpers.join("Fake (Alerts).app"), b"").unwrap();
        let found = alert_helpers(&app);
        assert_eq!(
            found,
            vec![
                helpers.join("Chromium Helper (Alerts).app"),
                helpers.join("Chromium Helper (Aperitif Alerts).app"),
            ]
        );
        assert_eq!(
            helper_written_key(&found[0]),
            "ACAppIconWritten.ChromiumHelperAlerts"
        );
        assert_ne!(helper_written_key(&found[0]), helper_written_key(&found[1]));
        assert!(alert_helpers(&dir.path().join("Missing.app")).is_empty());
    }

    #[test]
    fn remembered_fingerprints_keep_the_newest_32() {
        let mut written = Vec::new();
        for n in 0..40 {
            written = remembered(&written, &format!("fp{n}"), "plum");
        }
        assert_eq!(written.len(), WRITTEN_LIMIT);
        assert_eq!(written[0].0, "fp8");
        let again = remembered(&written, "fp8", "noir");
        assert_eq!(again.last(), Some(&("fp8".to_owned(), "noir".to_owned())));
        assert_eq!(again.len(), WRITTEN_LIMIT);
        assert_eq!(
            disk_of(&Fork::Icon("fp8".into()), &again),
            Disk::Ours("noir".into())
        );
        assert_eq!(disk_of(&Fork::Icon("zz".into()), &again), Disk::Foreign);
        assert_eq!(disk_of(&Fork::Absent, &again), Disk::None);
        assert_eq!(disk_of(&Fork::Unreadable, &again), Disk::Foreign);
        let broken = disk_of(&Fork::NoIcon, &again);
        assert_eq!(step("plum", &broken, false), Step::Write);
        assert_eq!(step("default", &broken, false), Step::Clear);
        assert_eq!(state("plum", &broken), "missing");
    }

    struct FakeDisk {
        icon: Mutex<Option<String>>,
        written: Mutex<Vec<(String, String)>>,
        chosen: Mutex<Option<String>>,
        writable: bool,
        failing: std::sync::atomic::AtomicBool,
        unreadable: std::sync::atomic::AtomicBool,
    }

    impl IconDisk for FakeDisk {
        fn written(&self) -> Vec<(String, String)> {
            self.written.lock().unwrap().clone()
        }
        fn remember(&self, written: Vec<(String, String)>) {
            *self.written.lock().unwrap() = written;
        }
        fn chosen(&self) -> Option<String> {
            self.chosen.lock().unwrap().clone()
        }
        fn choose(&self, id: Option<&str>) {
            *self.chosen.lock().unwrap() = id.map(str::to_owned);
        }
        fn fork(&self) -> Fork {
            if self.unreadable.load(std::sync::atomic::Ordering::Relaxed) {
                return Fork::Unreadable;
            }
            match self.icon.lock().unwrap().as_ref() {
                Some(id) => Fork::Icon(format!("fp-{id}")),
                None => Fork::Absent,
            }
        }
        fn writable(&self) -> bool {
            self.writable
        }
        fn set_icon(&self, id: Option<&str>) -> bool {
            if self.failing.load(std::sync::atomic::Ordering::Relaxed) {
                return false;
            }
            *self.icon.lock().unwrap() = id.map(str::to_owned);
            true
        }
    }

    fn fake(icon: Option<&str>, writable: bool) -> Arc<FakeDisk> {
        Arc::new(FakeDisk {
            icon: Mutex::new(icon.map(str::to_owned)),
            written: Mutex::new(Vec::new()),
            chosen: Mutex::new(None),
            writable,
            failing: std::sync::atomic::AtomicBool::new(false),
            unreadable: std::sync::atomic::AtomicBool::new(false),
        })
    }

    #[test]
    fn a_pick_writes_owns_and_clears_only_its_own_icon() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("plum"));
        assert_eq!(
            writer.sync_now(t, "plum"),
            Some(Synced {
                step: Step::Write,
                ok: true
            })
        );
        assert_eq!(writer.state_now("plum"), "picked");
        let t = writer.ticket(None);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Clear)
        );
        assert_eq!(*disk.icon.lock().unwrap(), None);
        assert_eq!(writer.state_now("default"), "default");
    }

    #[test]
    fn a_users_finder_icon_is_replaced_only_by_a_pick() {
        let disk = fake(Some("mine"), true);
        let writer = BundleIconWriter::new(disk);
        let t = writer.ticket(None);
        assert_eq!(writer.sync_now(t, "plum").map(|s| s.step), Some(Step::Keep));
        assert_eq!(writer.state_now("plum"), "other");
        let picked = writer.ticket(Some("plum"));
        let launch = writer.ticket(None);
        assert_eq!(writer.sync_now(picked, "plum"), None, "a later sync wins");
        assert_eq!(
            writer.sync_now(launch, "plum").map(|s| s.step),
            Some(Step::Write),
            "the later sync keeps the pick's right to replace"
        );
    }

    #[test]
    fn a_pick_that_cant_land_yet_keeps_its_right_to_replace_the_users_icon() {
        let disk = fake(Some("mine"), true);
        let picked_under_tinted = BundleIconWriter::new(disk.clone());
        let t = picked_under_tinted.ticket(Some("plum"));
        assert_eq!(
            picked_under_tinted.sync_now(t, "default").map(|s| s.step),
            Some(Step::Keep)
        );
        let relaunched = BundleIconWriter::new(disk.clone());
        disk.failing
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let t = relaunched.ticket(None);
        assert_eq!(
            relaunched.sync_now(t, "plum"),
            Some(Synced {
                step: Step::Write,
                ok: false
            })
        );
        disk.failing
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let superseded = relaunched.ticket(None);
        let t = relaunched.ticket(None);
        assert_eq!(relaunched.sync_now(superseded, "plum"), None);
        assert_eq!(
            relaunched.sync_now(t, "plum").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(relaunched.state_now("plum"), "picked");
        assert_eq!(*disk.chosen.lock().unwrap(), None);
        *disk.icon.lock().unwrap() = Some("set after the pick landed".into());
        let t = relaunched.ticket(None);
        assert_eq!(
            relaunched.sync_now(t, "plum").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(relaunched.state_now("plum"), "other");
    }

    #[test]
    fn a_pick_that_landed_is_retired_even_when_a_refresh_is_already_queued() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let pick = writer.ticket(Some("plum"));
        let claim = writer.claim(pick).expect("the pick is the latest");
        let _restyle_to_tinted = writer.ticket(None);
        writer.landed(&claim);
        assert_eq!(*disk.chosen.lock().unwrap(), None);
        let first = writer.ticket(Some("plum"));
        let claim = writer.claim(first).expect("the pick is the latest");
        let _again = writer.ticket(Some("plum"));
        writer.landed(&claim);
        assert_eq!(
            disk.chosen.lock().unwrap().as_deref(),
            Some("plum"),
            "a newer pick of the same icon keeps its own authority"
        );
    }

    #[test]
    fn a_write_whose_fingerprint_cant_be_read_back_keeps_the_pick() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        disk.unreadable
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let t = writer.ticket(Some("plum"));
        assert_eq!(
            writer.sync_now(t, "plum"),
            Some(Synced {
                step: Step::Write,
                ok: false
            })
        );
        assert_eq!(disk.chosen.lock().unwrap().as_deref(), Some("plum"));
        disk.unreadable
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let t = writer.ticket(None);
        assert_eq!(
            writer.sync_now(t, "plum").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(writer.state_now("plum"), "picked");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_icon_file_without_a_fork_is_none_and_one_that_cant_be_read_is_someone_elses() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Ardia.app");
        std::fs::create_dir_all(&app).unwrap();
        let icon = custom_icon_path(&app);
        std::fs::write(&icon, b"").unwrap();
        assert_eq!(fork(&app), Fork::Absent);
        assert!(!has_custom_icon(&app));
        let mut rsrc = icon.clone().into_os_string();
        rsrc.push("/..namedfork/rsrc");
        std::fs::write(&rsrc, b"an icon").unwrap();
        assert!(matches!(fork(&app), Fork::Icon(_)));
        assert!(has_custom_icon(&app));
        let mut no_resources = vec![0u8; 286];
        no_resources[..16].copy_from_slice(&[0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0x1e]);
        std::fs::write(&rsrc, &no_resources).unwrap();
        assert_eq!(fork(&app), Fork::NoIcon);
        std::fs::set_permissions(&icon, std::fs::Permissions::from_mode(0o000)).unwrap();
        let unreadable = fork(&app);
        std::fs::set_permissions(&icon, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(unreadable, Fork::Unreadable);
    }

    struct OverlapDisk {
        icon: Mutex<Option<String>>,
        written: Mutex<Vec<(String, String)>>,
        writing: Arc<std::sync::atomic::AtomicUsize>,
        most_at_once: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl IconDisk for OverlapDisk {
        fn written(&self) -> Vec<(String, String)> {
            self.written.lock().unwrap().clone()
        }
        fn remember(&self, written: Vec<(String, String)>) {
            *self.written.lock().unwrap() = written;
        }
        fn chosen(&self) -> Option<String> {
            None
        }
        fn choose(&self, _id: Option<&str>) {}
        fn fork(&self) -> Fork {
            match self.icon.lock().unwrap().as_ref() {
                Some(id) => Fork::Icon(format!("fp-{id}")),
                None => Fork::Absent,
            }
        }
        fn writable(&self) -> bool {
            true
        }
        fn set_icon(&self, id: Option<&str>) -> bool {
            use std::sync::atomic::Ordering;
            let now = self.writing.fetch_add(1, Ordering::SeqCst) + 1;
            self.most_at_once.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(30));
            *self.icon.lock().unwrap() = id.map(str::to_owned);
            self.writing.fetch_sub(1, Ordering::SeqCst);
            true
        }
    }

    #[test]
    fn the_app_and_its_helpers_never_set_their_icons_at_the_same_time() {
        let writing = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let most_at_once = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let writers: Vec<Arc<BundleIconWriter>> = (0..3)
            .map(|_| {
                BundleIconWriter::new(Arc::new(OverlapDisk {
                    icon: Mutex::new(None),
                    written: Mutex::new(Vec::new()),
                    writing: writing.clone(),
                    most_at_once: most_at_once.clone(),
                }))
            })
            .collect();
        for (shown, expected) in [("plum", Step::Write), ("default", Step::Clear)] {
            let (done, finished) = std::sync::mpsc::channel();
            for writer in &writers {
                let done = done.clone();
                writer.sync(shown, None, move |synced| done.send(synced).unwrap());
            }
            for _ in 0..writers.len() {
                let synced = finished
                    .recv_timeout(std::time::Duration::from_secs(60))
                    .expect("every sync finishes");
                assert_eq!(
                    synced,
                    Synced {
                        step: expected,
                        ok: true
                    }
                );
            }
        }
        assert_eq!(
            most_at_once.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "NSWorkspace writes an empty icon when two setIcon calls overlap"
        );
    }

    #[test]
    fn a_read_only_install_is_left_alone() {
        let disk = fake(None, false);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("plum"));
        assert_eq!(
            writer.sync_now(t, "plum"),
            Some(Synced {
                step: Step::Write,
                ok: false
            })
        );
        assert_eq!(*disk.icon.lock().unwrap(), None);
    }
}
