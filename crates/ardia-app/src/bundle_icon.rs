use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};

pub const WRITTEN_KEY: &str = "ACAppIconWritten";
pub const CUSTOM_ICON_FILE: &str = "Icon\r";
pub const WRITTEN_LIMIT: usize = 32;

const ICON_RESOURCE_TYPES: [[u8; 4]; 11] = [
    *b"icns", *b"ICN#", *b"icl8", *b"icl4", *b"il32", *b"ics#", *b"ics8", *b"ics4", *b"is32",
    *b"it32", *b"ih32",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconProbe {
    None,
    Valid(String),
    Damaged,
    Foreign,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Disk {
    None,
    Ours(String),
    Foreign,
    Damaged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Keep,
    Write,
    Clear,
}

pub fn step(shown: &str, disk: &Disk, chosen: bool) -> Step {
    match (shown, disk) {
        ("default", Disk::Ours(_) | Disk::Damaged) => Step::Clear,
        ("default", _) => Step::Keep,
        (_, Disk::Ours(id)) if id == shown => Step::Keep,
        (_, Disk::Ours(_) | Disk::None | Disk::Damaged) => Step::Write,
        (_, Disk::Foreign) if chosen => Step::Write,
        (_, Disk::Foreign) => Step::Keep,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Refresh {
    #[default]
    Unknown,
    Pending,
    Current,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registration {
    Registered,
    Refused,
    Skipped,
}

pub fn refresh_after(registration: Registration) -> Refresh {
    match registration {
        Registration::Registered => Refresh::Current,
        Registration::Refused | Registration::Skipped => Refresh::Pending,
    }
}

pub fn reregisters(
    step: Step,
    changed: bool,
    writable: bool,
    disk: &Disk,
    shown: &str,
    refresh: Refresh,
) -> bool {
    match (step, refresh) {
        (Step::Write | Step::Clear, _) if changed => true,
        (_, Refresh::Pending) => writable,
        (Step::Keep, Refresh::Unknown) => writable && matches!(disk, Disk::Ours(id) if id == shown),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundleIdentity {
    device: u64,
    inode: u64,
}

#[cfg(unix)]
pub fn bundle_identity(path: &Path) -> Option<BundleIdentity> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).ok()?;
    meta.file_type().is_dir().then(|| BundleIdentity {
        device: meta.dev(),
        inode: meta.ino(),
    })
}

#[cfg(not(unix))]
pub fn bundle_identity(_path: &Path) -> Option<BundleIdentity> {
    None
}

pub fn still_names(path: &Path, expected: Option<BundleIdentity>) -> bool {
    expected.is_some() && bundle_identity(path) == expected
}

pub fn bundle_changes_allowed(scratch: bool) -> bool {
    !scratch
}

pub fn state(shown: &str, disk: &Disk) -> &'static str {
    match (shown, disk) {
        ("default", Disk::Ours(_) | Disk::Damaged) => "missing",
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

pub fn refresh_pending_key(written_key: &str) -> String {
    format!("{written_key}.RefreshPending")
}

pub fn custom_icon_path(bundle: &Path) -> PathBuf {
    bundle.join(CUSTOM_ICON_FILE)
}

pub fn has_custom_icon(bundle: &Path) -> bool {
    std::fs::symlink_metadata(custom_icon_path(bundle)).is_ok()
}

pub fn has_regular_custom_icon(bundle: &Path) -> bool {
    std::fs::symlink_metadata(custom_icon_path(bundle)).is_ok_and(|meta| meta.file_type().is_file())
}

pub fn probe_icon(bundle: &Path, decodes: impl Fn(&[u8]) -> bool) -> IconProbe {
    let file = custom_icon_path(bundle);
    let meta = match std::fs::symlink_metadata(&file) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return IconProbe::None,
        Err(_) => return IconProbe::Foreign,
    };
    if !meta.file_type().is_file() {
        return IconProbe::Foreign;
    }
    let mut fork = file.into_os_string();
    fork.push("/..namedfork/rsrc");
    let bytes = match std::fs::read(fork) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return IconProbe::Damaged,
        Err(_) => return IconProbe::Foreign,
    };
    let holds_icon = bytes.windows(4).enumerate().any(|(at, tag)| {
        ICON_RESOURCE_TYPES.iter().any(|known| known == tag)
            && (tag != b"icns" || decodes(&bytes[at..]))
    });
    if !holds_icon {
        return IconProbe::Damaged;
    }
    let digest = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    IconProbe::Valid(digest)
}

pub fn disk_of_probe(probe: &IconProbe, written: &[(String, String)]) -> Disk {
    match probe {
        IconProbe::None => Disk::None,
        IconProbe::Damaged => Disk::Damaged,
        IconProbe::Foreign => Disk::Foreign,
        IconProbe::Valid(current) => disk_of(Some(current.as_str()), written),
    }
}

pub fn disk_of(fingerprint: Option<&str>, written: &[(String, String)]) -> Disk {
    let Some(current) = fingerprint else {
        return Disk::None;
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

pub trait IconDisk: Send + Sync {
    fn written(&self) -> Vec<(String, String)>;
    fn remember(&self, written: Vec<(String, String)>);
    fn fingerprint(&self) -> Option<String>;
    fn probe(&self) -> IconProbe {
        match self.fingerprint() {
            Some(digest) => IconProbe::Valid(digest),
            None => IconProbe::None,
        }
    }
    fn writable(&self) -> bool;
    fn set_icon(&self, id: Option<&str>) -> bool;
    fn reregister(&self) -> Registration {
        Registration::Registered
    }
    fn refresh_pending(&self) -> bool {
        false
    }
    fn set_refresh_pending(&self, _pending: bool) {}
}

#[derive(Default)]
struct Queue {
    latest: u64,
    pending_chosen: bool,
}

pub struct BundleIconWriter {
    disk: Arc<dyn IconDisk>,
    queue: Mutex<Queue>,
    work: Mutex<()>,
    refresh: Mutex<Refresh>,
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
            refresh: Mutex::new(Refresh::Unknown),
        })
    }

    fn disk_now(&self) -> Disk {
        disk_of_probe(&self.disk.probe(), &self.disk.written())
    }

    pub fn state_now(&self, shown: &str) -> &'static str {
        let _turn = self.work.lock().unwrap_or_else(|p| p.into_inner());
        state(shown, &self.disk_now())
    }

    fn ticket(&self, chosen: bool) -> u64 {
        let mut queue = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        queue.latest += 1;
        queue.pending_chosen |= chosen;
        queue.latest
    }

    fn claim(&self, ticket: u64) -> Option<bool> {
        let mut queue = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        if ticket != queue.latest {
            return None;
        }
        Some(std::mem::take(&mut queue.pending_chosen))
    }

    pub fn sync_now(&self, ticket: u64, shown: &str) -> Option<Synced> {
        let _turn = self.work.lock().unwrap_or_else(|p| p.into_inner());
        let chosen = self.claim(ticket)?;
        let disk = self.disk_now();
        let step = step(shown, &disk, chosen);
        let can_write = step == Step::Keep || self.disk.writable();
        let ok = match step {
            Step::Keep => true,
            Step::Write => {
                let ok = can_write && self.disk.set_icon(Some(shown));
                if ok && let Some(written) = self.disk.fingerprint() {
                    self.disk
                        .remember(remembered(&self.disk.written(), &written, shown));
                }
                ok
            }
            Step::Clear => can_write && self.disk.set_icon(None),
        };
        let writable = if step == Step::Keep {
            self.disk.writable()
        } else {
            can_write
        };
        let changed = step != Step::Keep && ok;
        let mut refresh = self.refresh.lock().unwrap_or_else(|p| p.into_inner());
        if *refresh == Refresh::Unknown && self.disk.refresh_pending() {
            *refresh = Refresh::Pending;
        }
        if changed {
            *refresh = Refresh::Pending;
            self.disk.set_refresh_pending(true);
        }
        if reregisters(step, changed, writable, &disk, shown, *refresh) {
            let before = *refresh;
            *refresh = refresh_after(self.disk.reregister());
            if *refresh != before {
                self.disk.set_refresh_pending(*refresh == Refresh::Pending);
            }
        }
        if !ok && can_write {
            log::warn!(
                "couldn't {} the {shown} app icon on the bundle; Finder keeps the one it shows",
                if step == Step::Clear { "remove" } else { "set" }
            );
        }
        Some(Synced { step, ok })
    }

    pub fn sync(self: &Arc<Self>, shown: &str, chosen: bool) {
        let ticket = self.ticket(chosen);
        let me = Arc::clone(self);
        let shown = shown.to_owned();
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-bundle-icon".into())
            .spawn(move || {
                let _counting = carried.enter();
                me.sync_now(ticket, &shown);
            });
        if let Err(problem) = spawned {
            log::warn!("the bundle icon sync didn't start: {problem}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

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
        assert_eq!(disk_of(Some("fp8"), &again), Disk::Ours("noir".into()));
        assert_eq!(disk_of(Some("zz"), &again), Disk::Foreign);
        assert_eq!(disk_of(None, &again), Disk::None);
    }

    struct FakeDisk {
        icon: Mutex<Option<String>>,
        written: Mutex<Vec<(String, String)>>,
        writable: bool,
        reregistered: std::sync::atomic::AtomicUsize,
        refuses_registration: std::sync::atomic::AtomicBool,
        skips_registration: std::sync::atomic::AtomicBool,
        registrations: std::sync::atomic::AtomicUsize,
        refusals: std::sync::atomic::AtomicUsize,
        pending: Mutex<bool>,
        damaged: std::sync::atomic::AtomicBool,
    }

    impl IconDisk for FakeDisk {
        fn written(&self) -> Vec<(String, String)> {
            self.written.lock().unwrap().clone()
        }
        fn remember(&self, written: Vec<(String, String)>) {
            *self.written.lock().unwrap() = written;
        }
        fn fingerprint(&self) -> Option<String> {
            self.icon
                .lock()
                .unwrap()
                .as_ref()
                .map(|id| format!("fp-{id}"))
        }
        fn probe(&self) -> IconProbe {
            if self.damaged.load(Ordering::SeqCst) {
                return IconProbe::Damaged;
            }
            match self.fingerprint() {
                Some(digest) => IconProbe::Valid(digest),
                None => IconProbe::None,
            }
        }
        fn writable(&self) -> bool {
            self.writable
        }
        fn set_icon(&self, id: Option<&str>) -> bool {
            self.damaged.store(false, Ordering::SeqCst);
            *self.icon.lock().unwrap() = id.map(str::to_owned);
            true
        }
        fn reregister(&self) -> Registration {
            self.reregistered.fetch_add(1, Ordering::SeqCst);
            if self.skips_registration.load(Ordering::SeqCst) {
                Registration::Skipped
            } else if self.refuses_registration.load(Ordering::SeqCst) {
                self.refusals.fetch_add(1, Ordering::SeqCst);
                Registration::Refused
            } else {
                self.registrations.fetch_add(1, Ordering::SeqCst);
                Registration::Registered
            }
        }
        fn refresh_pending(&self) -> bool {
            *self.pending.lock().unwrap()
        }
        fn set_refresh_pending(&self, pending: bool) {
            *self.pending.lock().unwrap() = pending;
        }
    }

    fn fake(icon: Option<&str>, writable: bool) -> Arc<FakeDisk> {
        Arc::new(FakeDisk {
            icon: Mutex::new(icon.map(str::to_owned)),
            written: Mutex::new(Vec::new()),
            writable,
            reregistered: std::sync::atomic::AtomicUsize::new(0),
            refuses_registration: std::sync::atomic::AtomicBool::new(false),
            skips_registration: std::sync::atomic::AtomicBool::new(false),
            registrations: std::sync::atomic::AtomicUsize::new(0),
            refusals: std::sync::atomic::AtomicUsize::new(0),
            pending: Mutex::new(false),
            damaged: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn sync(writer: &BundleIconWriter, shown: &str, chosen: bool) -> Option<Step> {
        let t = writer.ticket(chosen);
        writer.sync_now(t, shown).map(|s| s.step)
    }

    #[test]
    fn a_refused_clear_is_retried_on_the_next_launch_and_only_once() {
        let disk = fake(None, true);
        let first = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&first, "flat", true), Some(Step::Write));
        assert!(!*disk.pending.lock().unwrap());

        disk.refuses_registration.store(true, Ordering::SeqCst);
        assert_eq!(sync(&first, "default", true), Some(Step::Clear));
        assert_eq!(*disk.icon.lock().unwrap(), None);
        assert!(*disk.pending.lock().unwrap());
        assert_eq!(reregistered(&disk), 2);

        disk.refuses_registration.store(false, Ordering::SeqCst);
        let second = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&second, "default", false), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 3);
        assert!(!*disk.pending.lock().unwrap());

        let third = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&third, "default", false), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 3);
    }

    #[test]
    fn a_pick_before_registration_is_enabled_registers_once_it_is() {
        let disk = fake(None, true);
        disk.skips_registration.store(true, Ordering::SeqCst);
        let writer = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&writer, "flat", true), Some(Step::Write));
        assert_eq!(disk.registrations.load(Ordering::SeqCst), 0);
        assert!(*disk.pending.lock().unwrap());

        disk.skips_registration.store(false, Ordering::SeqCst);
        assert_eq!(sync(&writer, "flat", false), Some(Step::Keep));
        assert_eq!(disk.registrations.load(Ordering::SeqCst), 1);
        assert_eq!(disk.refusals.load(Ordering::SeqCst), 0);
        assert!(!*disk.pending.lock().unwrap());

        assert_eq!(sync(&writer, "flat", false), Some(Step::Keep));
        assert_eq!(disk.registrations.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn each_bundle_keeps_its_own_pending_refresh_marker() {
        assert_eq!(
            refresh_pending_key(WRITTEN_KEY),
            "ACAppIconWritten.RefreshPending"
        );
        let helper = helper_written_key(Path::new("Chromium Helper (Alerts).app"));
        assert_eq!(
            refresh_pending_key(&helper),
            "ACAppIconWritten.ChromiumHelperAlerts.RefreshPending"
        );
        assert_ne!(refresh_pending_key(WRITTEN_KEY), helper);
    }

    #[test]
    fn registration_answers_map_to_refresh_states() {
        assert_eq!(refresh_after(Registration::Registered), Refresh::Current);
        assert_eq!(refresh_after(Registration::Refused), Refresh::Pending);
        assert_eq!(refresh_after(Registration::Skipped), Refresh::Pending);
    }

    fn reregistered(disk: &FakeDisk) -> usize {
        disk.reregistered.load(Ordering::SeqCst)
    }

    #[test]
    fn a_written_or_cleared_icon_is_registered_again_so_notifications_draw_it() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 1);
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "noir").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 2);
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Clear)
        );
        assert_eq!(reregistered(&disk), 3);
    }

    #[test]
    fn a_launch_that_finds_the_pick_on_disk_registers_it_once() {
        let disk = fake(None, true);
        let picked = BundleIconWriter::new(disk.clone());
        let t = picked.ticket(true);
        assert_eq!(
            picked.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Write)
        );
        disk.reregistered.store(0, Ordering::SeqCst);

        let relaunched = BundleIconWriter::new(disk.clone());
        let t = relaunched.ticket(false);
        assert_eq!(
            relaunched.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(reregistered(&disk), 1);
        let t = relaunched.ticket(false);
        assert_eq!(
            relaunched.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(reregistered(&disk), 1);
    }

    #[test]
    fn nothing_is_registered_when_the_icon_on_disk_is_not_ours_or_unchanged() {
        let users = fake(Some("mine"), true);
        let writer = BundleIconWriter::new(users.clone());
        let t = writer.ticket(false);
        assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&users), 0);

        let plain = fake(None, true);
        let writer = BundleIconWriter::new(plain.clone());
        let t = writer.ticket(false);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(reregistered(&plain), 0);

        let read_only = fake(None, false);
        let writer = BundleIconWriter::new(read_only.clone());
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "flat"),
            Some(Synced {
                step: Step::Write,
                ok: false
            })
        );
        assert_eq!(reregistered(&read_only), 0);
    }

    #[test]
    fn reregisters_follows_changes_pending_refreshes_and_a_first_kept_pick() {
        use Refresh::{Current, Pending, Unknown};
        let ours = |id: &str| Disk::Ours(id.into());
        let none = Disk::None;
        assert!(reregisters(Step::Write, true, true, &none, "flat", Current));
        assert!(!reregisters(
            Step::Write,
            false,
            true,
            &none,
            "flat",
            Unknown
        ));
        assert!(reregisters(
            Step::Write,
            false,
            true,
            &none,
            "flat",
            Pending
        ));
        assert!(reregisters(
            Step::Clear,
            true,
            true,
            &ours("flat"),
            "default",
            Current
        ));
        assert!(!reregisters(
            Step::Clear,
            false,
            true,
            &ours("flat"),
            "default",
            Unknown
        ));
        assert!(reregisters(
            Step::Keep,
            true,
            true,
            &ours("flat"),
            "flat",
            Unknown
        ));
        assert!(!reregisters(
            Step::Keep,
            true,
            true,
            &ours("flat"),
            "flat",
            Current
        ));
        assert!(!reregisters(
            Step::Keep,
            true,
            false,
            &ours("flat"),
            "flat",
            Unknown
        ));
        assert!(!reregisters(
            Step::Keep,
            true,
            false,
            &none,
            "default",
            Pending
        ));
        assert!(reregisters(
            Step::Keep,
            true,
            true,
            &none,
            "default",
            Pending
        ));
        assert!(reregisters(
            Step::Keep,
            true,
            true,
            &ours("noir"),
            "flat",
            Pending
        ));
        assert!(!reregisters(
            Step::Keep,
            true,
            true,
            &Disk::Foreign,
            "flat",
            Unknown
        ));
        assert!(!reregisters(
            Step::Keep,
            true,
            true,
            &none,
            "default",
            Unknown
        ));
    }

    #[test]
    fn a_refused_refresh_of_a_second_pick_is_retried_after_the_first_succeeded() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 1);

        disk.refuses_registration.store(true, Ordering::SeqCst);
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "noir").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 2);

        disk.refuses_registration.store(false, Ordering::SeqCst);
        let t = writer.ticket(false);
        assert_eq!(writer.sync_now(t, "noir").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 3);

        let t = writer.ticket(false);
        assert_eq!(writer.sync_now(t, "noir").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 3);
    }

    #[test]
    fn a_refused_refresh_after_clearing_to_default_is_retried() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 1);

        disk.refuses_registration.store(true, Ordering::SeqCst);
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Clear)
        );
        assert_eq!(*disk.icon.lock().unwrap(), None);
        assert_eq!(reregistered(&disk), 2);

        disk.refuses_registration.store(false, Ordering::SeqCst);
        let t = writer.ticket(false);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(reregistered(&disk), 3);

        let t = writer.ticket(false);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(reregistered(&disk), 3);
    }

    #[test]
    fn a_fresh_launch_on_the_default_icon_never_registers() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        for _ in 0..3 {
            let t = writer.ticket(false);
            assert_eq!(
                writer.sync_now(t, "default").map(|s| s.step),
                Some(Step::Keep)
            );
        }
        assert_eq!(reregistered(&disk), 0);
    }

    #[test]
    fn a_read_only_bundle_carrying_the_pick_is_not_registered_at_launch() {
        let disk = fake(Some("flat"), false);
        *disk.written.lock().unwrap() = vec![("fp-flat".to_owned(), "flat".to_owned())];
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(false);
        assert_eq!(writer.state_now("flat"), "picked");
        assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 0);
    }

    #[test]
    fn a_refused_registration_is_tried_again_on_the_next_sync() {
        let disk = fake(None, true);
        disk.refuses_registration.store(true, Ordering::SeqCst);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 1);

        disk.refuses_registration.store(false, Ordering::SeqCst);
        let t = writer.ticket(true);
        assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 2);

        let t = writer.ticket(false);
        assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 2);
    }

    #[cfg(unix)]
    #[test]
    fn registration_only_follows_the_bundle_it_was_made_for() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Ardia.app");
        std::fs::create_dir(&app).unwrap();
        let identity = bundle_identity(&app);
        assert!(identity.is_some());
        assert!(still_names(&app, identity));
        assert!(!still_names(&app, None));

        let moved = dir.path().join("Old.app");
        std::fs::rename(&app, &moved).unwrap();
        std::fs::create_dir(&app).unwrap();
        assert!(
            !still_names(&app, identity),
            "a new folder at the same path"
        );

        std::fs::remove_dir(&app).unwrap();
        std::os::unix::fs::symlink(&moved, &app).unwrap();
        assert!(!still_names(&app, identity), "a symlink to the original");
        assert_eq!(bundle_identity(&app), None);

        std::fs::remove_file(&app).unwrap();
        std::fs::write(&app, b"").unwrap();
        assert_eq!(bundle_identity(&app), None);
        assert_eq!(bundle_identity(&dir.path().join("Missing.app")), None);
    }

    #[test]
    fn scratch_instances_never_change_or_register_the_installed_bundle() {
        assert!(bundle_changes_allowed(false));
        assert!(!bundle_changes_allowed(true));
    }

    #[test]
    fn a_pick_writes_owns_and_clears_only_its_own_icon() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "plum"),
            Some(Synced {
                step: Step::Write,
                ok: true
            })
        );
        assert_eq!(writer.state_now("plum"), "picked");
        let t = writer.ticket(false);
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
        let t = writer.ticket(false);
        assert_eq!(writer.sync_now(t, "plum").map(|s| s.step), Some(Step::Keep));
        assert_eq!(writer.state_now("plum"), "other");
        let picked = writer.ticket(true);
        let launch = writer.ticket(false);
        assert_eq!(writer.sync_now(picked, "plum"), None, "a later sync wins");
        assert_eq!(
            writer.sync_now(launch, "plum").map(|s| s.step),
            Some(Step::Write),
            "the later sync keeps the pick's right to replace"
        );
    }

    #[test]
    fn a_read_only_install_is_left_alone() {
        let disk = fake(None, false);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(true);
        assert_eq!(
            writer.sync_now(t, "plum"),
            Some(Synced {
                step: Step::Write,
                ok: false
            })
        );
        assert_eq!(*disk.icon.lock().unwrap(), None);
    }

    #[test]
    fn a_damaged_icon_is_replaced_by_a_pick_or_cleared_for_default() {
        assert_eq!(state("default", &Disk::Damaged), "missing");
        assert_eq!(state("plum", &Disk::Damaged), "missing");
        for (shown, chosen, expected, left) in [
            ("default", false, Step::Clear, None),
            ("default", true, Step::Clear, None),
            ("plum", false, Step::Write, Some("plum")),
            ("plum", true, Step::Write, Some("plum")),
        ] {
            let disk = fake(None, true);
            disk.damaged.store(true, Ordering::SeqCst);
            let writer = BundleIconWriter::new(disk.clone());
            let t = writer.ticket(chosen);
            assert_eq!(
                writer.sync_now(t, shown),
                Some(Synced {
                    step: expected,
                    ok: true
                }),
                "{shown} chosen={chosen}"
            );
            assert_eq!(disk.icon.lock().unwrap().as_deref(), left);
            assert_eq!(reregistered(&disk), 1);
            let settled = if shown == "default" { "default" } else { "picked" };
            assert_eq!(writer.state_now(shown), settled);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_probe_tells_damaged_forks_from_icons() {
        let dir = tempfile::tempdir().unwrap();
        let decodes = |icns: &[u8]| icns.starts_with(b"icnsGOOD");
        let with_fork = |name: &str, fork: Option<&[u8]>| {
            let bundle = dir.path().join(name);
            std::fs::create_dir_all(&bundle).unwrap();
            let icon = custom_icon_path(&bundle);
            std::fs::write(&icon, []).unwrap();
            if let Some(fork) = fork {
                let mut path = icon.into_os_string();
                path.push("/..namedfork/rsrc");
                std::fs::write(path, fork).unwrap();
            }
            probe_icon(&bundle, decodes)
        };
        let mut empty_map = vec![0u8; 286];
        empty_map[0..4].copy_from_slice(&256u32.to_be_bytes());
        empty_map[4..8].copy_from_slice(&256u32.to_be_bytes());
        empty_map[12..16].copy_from_slice(&30u32.to_be_bytes());
        assert_eq!(with_fork("NoFork.app", None), IconProbe::Damaged);
        assert_eq!(
            with_fork("EmptyMap.app", Some(&empty_map)),
            IconProbe::Damaged
        );
        assert_eq!(
            with_fork("BadIcns.app", Some(b"....icnsBAD.....icns")),
            IconProbe::Damaged
        );
        assert!(matches!(
            with_fork("Icns.app", Some(b"....icnsGOOD....icns")),
            IconProbe::Valid(_)
        ));
        assert!(matches!(
            with_fork("Legacy.app", Some(b"....ICN#........")),
            IconProbe::Valid(_)
        ));

        let plain = dir.path().join("Plain.app");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(probe_icon(&plain, decodes), IconProbe::None);

        let target = dir.path().join("outside");
        std::fs::write(&target, b"not-an-icon").unwrap();
        let linked = dir.path().join("Linked.app");
        std::fs::create_dir_all(&linked).unwrap();
        std::os::unix::fs::symlink(&target, custom_icon_path(&linked)).unwrap();
        assert!(has_custom_icon(&linked));
        assert!(!has_regular_custom_icon(&linked));
        assert_eq!(probe_icon(&linked, decodes), IconProbe::Foreign);
    }
}
