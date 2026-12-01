use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, ExtractContext, Extraction, Listing, ScopeOptions, ScopeState,
    SyncScopeArgs, Transport, TransportError, pull, sync_scope,
};
use ardia_state::sync_engine::{Clock, IndexMap, IndexSet, format_hlc, hlc_wall};
use serde_json::{Value, json};

const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;

fn fixed_now() -> i64 {
    1_790_000_010_000
}

struct Folder {
    files: RefCell<IndexMap<String, String>>,
    unreadable: RefCell<HashSet<String>>,
    unlisted: RefCell<HashSet<String>>,
}

impl Folder {
    fn with(payloads: &[String]) -> Folder {
        Folder {
            files: RefCell::new(
                payloads
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (format!("{:z<26}", format!("file{i}")), p.clone()))
                    .collect(),
            ),
            unreadable: RefCell::default(),
            unlisted: RefCell::default(),
        }
    }
}

impl Transport for Folder {
    fn write(&self, _scope: &str, payload: &str) -> Result<String, TransportError> {
        let id = format!("{:y<26}", format!("w{}", self.files.borrow().len()));
        self.files
            .borrow_mut()
            .insert(id.clone(), payload.to_owned());
        Ok(id)
    }

    fn read(&self, _scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        let known: HashSet<&String> = known.iter().collect();
        let files = self.files.borrow();
        let unreadable = self.unreadable.borrow();
        let unlisted = self.unlisted.borrow();
        Ok(Listing {
            files: files
                .iter()
                .filter(|(id, _)| {
                    !known.contains(id) && !unreadable.contains(*id) && !unlisted.contains(*id)
                })
                .map(|(id, p)| (id.clone(), p.clone()))
                .collect(),
            pending: unreadable
                .iter()
                .filter(|id| files.contains_key(*id))
                .cloned()
                .collect(),
            damaged: Vec::new(),
            present: files
                .keys()
                .filter(|id| !unlisted.contains(*id))
                .cloned()
                .collect(),
            cut_short: !unlisted.is_empty(),
        })
    }

    fn remove(&self, _scope: &str, ids: &[String]) -> Result<(), TransportError> {
        let mut files = self.files.borrow_mut();
        for id in ids {
            files.shift_remove(id);
        }
        Ok(())
    }
}

struct Kv {
    local: IndexMap<String, Value>,
}

struct CachedKv {
    local: IndexMap<String, Value>,
}

impl Adapter for CachedKv {
    fn prefix(&self) -> &str {
        "kv:"
    }

    fn extracts_only_from(&self) -> Option<u64> {
        Some(1)
    }

    fn extract(&mut self, _cx: &ExtractContext) -> Option<Extraction> {
        Some(Extraction::of(self.local.clone()))
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _records: &ApplyRecords,
    ) -> bool {
        self.local = visible.clone();
        true
    }
}

impl Adapter for Kv {
    fn prefix(&self) -> &str {
        "kv:"
    }

    fn extract(&mut self, _cx: &ExtractContext) -> Option<Extraction> {
        Some(Extraction::of(self.local.clone()))
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _records: &ApplyRecords,
    ) -> bool {
        self.local = visible.clone();
        true
    }
}

fn corpus() -> Vec<String> {
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/security/hostile-inputs.mjs");
    let script =
        std::fs::canonicalize(&script).expect("the shared hostile corpus is in the repository");
    let program = "const { pathToFileURL } = await import('node:url'); \
        const corpus = await import(pathToFileURL(process.argv[1]).href); \
        process.stdout.write(JSON.stringify(corpus.HOSTILE_STRINGS.map((entry) => [...Buffer.from(String(entry.value), 'utf8')])));";
    let output = Command::new("node")
        .args(["--input-type=module", "-e", program])
        .arg(&script)
        .output()
        .expect("node reads the shared hostile corpus");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bytes: Vec<Vec<u8>> = serde_json::from_slice(&output.stdout).expect("json");
    bytes
        .into_iter()
        .map(|value| String::from_utf8_lossy(&value).into_owned())
        .collect()
}

fn hostile_stamps() -> Vec<String> {
    let mut stamps = corpus();
    stamps.extend(
        [
            "",
            ".",
            "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
            "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz.0000.EVIL",
            "ZZZZZZZZZ.0000.EVIL",
            "0mwwsalis.000.EVIL",
            "0mwwsalis.0000000000000.EVIL",
            "-mwwsalis.0000.EVIL",
            " mwwsalis.0000.EVIL",
            "0mwwsalis.0000",
            "0mwwsalis.0000\u{0}.EVIL",
            "٣mwwsalis.0000.EVIL",
        ]
        .map(str::to_owned),
    );
    stamps
}

fn log(device: &str, seq: u64, ops: &[(&str, &str)]) -> String {
    json!({
        "v": 1,
        "kind": "log",
        "device": device,
        "seq": seq,
        "at": fixed_now(),
        "ops": ops.iter().map(|(k, h)| json!({"k": k, "h": h, "v": {"by": device}})).collect::<Vec<_>>(),
    })
    .to_string()
}

fn snapshot(device: &str, records: &[(&str, &str)]) -> String {
    let records: serde_json::Map<String, Value> = records
        .iter()
        .map(|(k, h)| {
            (
                (*k).to_owned(),
                json!({"h": h, "v": {"by": device}, "o": [device, 1]}),
            )
        })
        .collect();
    json!({
        "v": 1,
        "kind": "snapshot",
        "device": device,
        "at": fixed_now(),
        "vv": {device: 1},
        "seen": {device: fixed_now()},
        "records": records,
    })
    .to_string()
}

fn pulled(payloads: &[String]) -> (ScopeState, Clock) {
    let folder = Folder::with(payloads);
    let mut state = ScopeState::default();
    let mut clock = Clock::with_now("HERE", None, fixed_now);
    pull(
        &mut state,
        &folder,
        "app",
        &mut clock,
        fixed_now(),
        &ScopeOptions::default(),
    )
    .unwrap();
    (state, clock)
}

#[test]
fn one_odd_stamp_skips_only_its_record_and_leaves_the_clock_alone() {
    let good = format_hlc(fixed_now() - 5_000, 0, "GOOD");
    for stamp in hostile_stamps() {
        let payloads = [
            log("EVIL", 1, &[("kv:a", &stamp), ("kv:b", &good)]),
            snapshot("WORSE", &[("kv:c", &stamp), ("kv:d", &good)]),
            log("GOOD", 1, &[("kv:e", &good)]),
        ];
        let (state, mut clock) = pulled(&payloads);
        let keys: Vec<&str> = state.records.keys().map(String::as_str).collect();
        assert_eq!(keys.len(), 3, "{stamp:?}: {keys:?}");
        for key in ["kv:b", "kv:d", "kv:e"] {
            assert!(state.records.contains_key(key), "{stamp:?} lost {key}");
        }
        assert!(state.damaged.is_empty(), "{stamp:?} held a file as damaged");
        let next = clock.tick();
        assert_eq!(hlc_wall(&next), fixed_now(), "{stamp:?} moved the clock");
        assert!(next > good);
    }
}

struct Device {
    state: ScopeState,
    clock: Clock,
    local: IndexMap<String, Value>,
}

impl Device {
    fn new(clock: Clock) -> Device {
        Device {
            state: ScopeState::default(),
            clock,
            local: IndexMap::new(),
        }
    }

    fn cycle(&mut self, folder: &Folder) -> u64 {
        let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(Kv {
            local: self.local.clone(),
        })];
        let now = fixed_now;
        let device = self.clock.device().to_owned();
        let cycle = sync_scope(SyncScopeArgs {
            scope: "app",
            state: &mut self.state,
            transport: folder,
            adapters: &mut adapters,
            clock: &mut self.clock,
            device: &device,
            now: &now,
            options: ScopeOptions::default(),
        })
        .unwrap();
        self.local = self.state.visible("kv:");
        cycle.stamps_refused
    }
}

fn last_wall() -> i64 {
    36i64.pow(9) - 1
}

#[test]
fn a_saturated_clock_holds_and_reports_an_edit_it_cant_stamp_past_the_last() {
    let full = format_hlc(last_wall(), 36i64.pow(4) as u64 - 1, "HERE");
    let folder = Folder::with(&[]);
    let mut state = ScopeState::default();
    let mut clock = Clock::with_now("HERE", Some(&full), last_wall);
    assert!(clock.saturated());
    let run = |state: &mut ScopeState, clock: &mut Clock, value: Value| {
        let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(Kv {
            local: IndexMap::from_iter([("kv:x".to_owned(), value)]),
        })];
        let now = last_wall;
        sync_scope(SyncScopeArgs {
            scope: "app",
            state,
            transport: &folder,
            adapters: &mut adapters,
            clock,
            device: "HERE",
            now: &now,
            options: ScopeOptions::default(),
        })
        .unwrap()
    };
    let first = run(&mut state, &mut clock, json!({"n": 1}));
    assert_eq!(first.held_by_saturated_clock, 0);
    assert_eq!(state.records["kv:x"].v, json!({"n": 1}));
    let second = run(&mut state, &mut clock, json!({"n": 2}));
    assert_eq!(
        second.held_by_saturated_clock, 1,
        "the edit the clock can't stamp past the last one is reported, not dropped"
    );
    let again = run(&mut state, &mut clock, json!({"n": 2}));
    assert_eq!(
        again.held_by_saturated_clock, 1,
        "it stays pending, so it is found again instead of being marked done"
    );
    let cached = |state: &mut ScopeState, clock: &mut Clock| {
        let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(CachedKv {
            local: IndexMap::from_iter([("kv:x".to_owned(), json!({"n": 3}))]),
        })];
        let now = last_wall;
        sync_scope(SyncScopeArgs {
            scope: "app",
            state,
            transport: &folder,
            adapters: &mut adapters,
            clock,
            device: "HERE",
            now: &now,
            options: ScopeOptions::default(),
        })
        .unwrap()
        .held_by_saturated_clock
    };
    assert_eq!(cached(&mut state, &mut clock), 1);
    assert_eq!(
        cached(&mut state, &mut clock),
        1,
        "an adapter that caches its extraction still retries a held edit"
    );
}

#[test]
fn compaction_prunes_nothing_until_coverage_from_an_older_build_is_checked() {
    let good = format_hlc(fixed_now() - 5_000, 0, "GOOD");
    let folder = Folder::with(&[log("GOOD", 1, &[("kv:e", &good)])]);
    let mut here = Device::new(Clock::with_now("HERE", None, fixed_now));
    here.local.insert("kv:mine".into(), json!({"by": "HERE"}));
    here.state.vv.insert("GOOD".into(), 1);
    here.state.refusals_checked = false;
    let ids: Vec<String> = folder.files.borrow().keys().cloned().collect();
    folder.unreadable.borrow_mut().extend(ids.iter().cloned());
    here.state.files.insert(
        ids[0].clone(),
        ardia_state::sync_engine::scope::FileMeta {
            d: "GOOD".into(),
            k: ardia_state::sync_engine::scope::FileKind::Log,
            s: Some(1),
            vv: None,
            at: fixed_now() - DAY,
            b: Some(1),
        },
    );
    cycle_compacting(&mut here, &folder);
    assert!(
        folder.files.borrow().contains_key(&ids[0]),
        "a file the re-scan couldn't read was pruned on coverage it never checked"
    );
    assert!(!here.state.refusals_checked, "the re-scan runs again");
}

#[test]
fn a_device_25_hours_ahead_still_converges() {
    let ahead = format_hlc(fixed_now() + 25 * HOUR, 0, "AHEAD");
    let folder = Folder::with(&[log("AHEAD", 1, &[("kv:x", &ahead)])]);
    let mut here = Device::new(Clock::with_now("HERE", None, fixed_now));
    assert_eq!(here.cycle(&folder), 0);
    assert_eq!(here.state.records["kv:x"].h, ahead);
    assert_eq!(here.local["kv:x"], json!({"by": "AHEAD"}));
    here.local.insert("kv:x".into(), json!({"by": "HERE"}));
    here.cycle(&folder);
    assert!(here.state.records["kv:x"].h > ahead, "the later edit wins");
    assert_eq!(here.state.records["kv:x"].v, json!({"by": "HERE"}));
    let mut fresh = Device::new(Clock::with_now("FRESH", None, fixed_now));
    fresh.cycle(&folder);
    assert_eq!(
        fresh.local["kv:x"],
        json!({"by": "HERE"}),
        "another device converges"
    );
}

#[test]
fn a_restored_clock_still_lets_a_local_edit_beat_a_future_stamp() {
    let ahead = format_hlc(fixed_now() + 25 * HOUR, 0, "AHEAD");
    let folder = Folder::with(&[log("AHEAD", 1, &[("kv:x", &ahead)])]);
    let mut here = Device::new(Clock::with_now("HERE", None, fixed_now));
    here.cycle(&folder);
    let saved = here.clock.last();
    here.clock = Clock::with_now("HERE", Some(&saved), fixed_now);
    here.local.insert("kv:x".into(), json!({"by": "HERE"}));
    let before = folder.files.borrow().len();
    here.cycle(&folder);
    assert!(
        folder.files.borrow().len() > before,
        "the edit was published"
    );
    assert!(here.state.records["kv:x"].h > ahead);
    assert_eq!(here.state.records["kv:x"].v, json!({"by": "HERE"}));
}

fn wall_digits(wall: i64) -> String {
    format_hlc(wall, 0, "x")[..9].to_owned()
}

const OLD_WALL: i64 = 1_790_000_000_000;

fn old_wall() -> i64 {
    OLD_WALL
}

fn a_day_before_the_old_wall() -> i64 {
    OLD_WALL - DAY
}

#[test]
fn the_old_clocks_long_counter_reads_in_order_and_is_never_written() {
    let past_last = format!("{}.10005.b", wall_digits(OLD_WALL));
    let mut clock = Clock::with_now("a", Some(&past_last), old_wall);
    let next = clock.tick();
    assert!(past_last < next, "{past_last} < {next}");
    assert_eq!(next.split('.').nth(1).unwrap().len(), 4, "{next}");
    let near_last = format!("{}.zzzy.b", wall_digits(OLD_WALL));
    let mut held_back = Clock::with_now("a", Some(&near_last), a_day_before_the_old_wall);
    let mut stamps = vec![near_last];
    stamps.extend((0..4).map(|_| held_back.tick()));
    for pair in stamps.windows(2) {
        assert!(pair[0] < pair[1], "{} < {}", pair[0], pair[1]);
    }
    for h in &stamps {
        assert_eq!(h.split('.').nth(1).unwrap().len(), 4, "{h}");
    }
    assert_eq!(hlc_wall(stamps.last().unwrap()), OLD_WALL + 1);
    assert_eq!(clock.last().split('.').nth(1).unwrap().len(), 4);
    let (state, _) = pulled(&[log("legacy", 1, &[("kv:old", "000000001.10000.legacy")])]);
    assert_eq!(state.records["kv:old"].h, "000000001.10000.legacy");
    assert!(state.damaged.is_empty());
}

fn compacting() -> ScopeOptions<'static> {
    ScopeOptions {
        compact_after_files: 0,
        compact_after_logs: 1,
        prune_grace: 0,
        compact_interval: 0,
        ..ScopeOptions::default()
    }
}

fn cycle_with(here: &mut Device, folder: &Folder, options: ScopeOptions<'_>) -> bool {
    let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(Kv {
        local: here.local.clone(),
    })];
    let now = fixed_now;
    let device = here.clock.device().to_owned();
    let cycle = sync_scope(SyncScopeArgs {
        scope: "app",
        state: &mut here.state,
        transport: folder,
        adapters: &mut adapters,
        clock: &mut here.clock,
        device: &device,
        now: &now,
        options,
    })
    .unwrap();
    here.local = here.state.visible("kv:");
    cycle.compacted
}

fn cycle_compacting(here: &mut Device, folder: &Folder) -> (bool, u64) {
    let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(Kv {
        local: here.local.clone(),
    })];
    let now = fixed_now;
    let device = here.clock.device().to_owned();
    let cycle = sync_scope(SyncScopeArgs {
        scope: "app",
        state: &mut here.state,
        transport: folder,
        adapters: &mut adapters,
        clock: &mut here.clock,
        device: &device,
        now: &now,
        options: compacting(),
    })
    .unwrap();
    here.local = here.state.visible("kv:");
    (cycle.compacted, cycle.stamps_refused)
}

#[test]
fn compaction_keeps_the_file_of_a_record_whose_stamp_could_not_be_read() {
    let good = format_hlc(fixed_now() - 5_000, 0, "GOOD");
    let odd = "0mwwsalis.0000000000000.EVIL";
    let folder = Folder::with(&[
        log("EVIL", 1, &[("kv:a", odd), ("kv:b", &good)]),
        snapshot("WORSE", &[("kv:c", odd), ("kv:d", &good)]),
        log("GOOD", 1, &[("kv:e", &good)]),
    ]);
    let ids: Vec<String> = folder.files.borrow().keys().cloned().collect();
    let (evil_log, worse_snapshot, good_log) = (&ids[0], &ids[1], &ids[2]);
    let mut here = Device::new(Clock::with_now("HERE", None, fixed_now));
    here.local.insert("kv:mine".into(), json!({"by": "HERE"}));
    let (compacted, refused) = cycle_compacting(&mut here, &folder);
    assert!(compacted, "the cycle compacted");
    assert_eq!(refused, 2);
    for key in ["kv:b", "kv:d", "kv:e", "kv:mine"] {
        assert!(here.state.records.contains_key(key), "{key} merged");
    }
    for key in ["kv:a", "kv:c"] {
        assert!(!here.state.records.contains_key(key), "{key} was skipped");
    }
    assert!(
        !folder.files.borrow().contains_key(good_log),
        "a fully read log is still retired"
    );
    for round in 0..2 {
        let files = folder.files.borrow().clone();
        assert!(
            files.contains_key(evil_log),
            "round {round}: the log holding the skipped record was pruned"
        );
        assert!(
            files.contains_key(worse_snapshot),
            "round {round}: the snapshot holding the skipped record was pruned"
        );
        assert!(!here.state.vv.get("EVIL").is_some_and(|s| *s >= 1));
        assert!(!here.state.vv.get("WORSE").is_some_and(|s| *s >= 1));
        here.local
            .insert("kv:mine".into(), json!({"by": format!("HERE {round}")}));
        let (_, refused) = cycle_compacting(&mut here, &folder);
        assert_eq!(refused, 0, "a held file is not read again every cycle");
    }
    let mut fresh = Device::new(Clock::with_now("FRESH", None, fixed_now));
    cycle_compacting(&mut fresh, &folder);
    for key in ["kv:b", "kv:d", "kv:e", "kv:mine"] {
        assert!(fresh.state.records.contains_key(key), "{key} reached FRESH");
    }
    assert!(folder.files.borrow().contains_key(evil_log));
    assert!(folder.files.borrow().contains_key(worse_snapshot));
}

#[test]
fn coverage_kept_from_an_older_build_never_lets_compaction_prune_a_file_with_an_unreadable_stamp() {
    let good = format_hlc(fixed_now() - 5_000, 0, "GOOD");
    let odd = "0mwwsalis.0000000000000.EVIL";
    let folder = Folder::with(&[
        log("EVIL", 1, &[("kv:a", odd), ("kv:b", &good)]),
        snapshot("WORSE", &[("kv:c", odd), ("kv:d", &good)]),
    ]);
    let ids: Vec<String> = folder.files.borrow().keys().cloned().collect();
    let (evil_log, worse_snapshot) = (&ids[0], &ids[1]);
    let mut here = Device::new(Clock::with_now("HERE", None, fixed_now));
    here.local.insert("kv:mine".into(), json!({"by": "HERE"}));
    cycle_compacting(&mut here, &folder);
    here.state.vv.insert("EVIL".into(), 1);
    here.state.vv.insert("WORSE".into(), 1);
    here.state.held_files.clear();
    here.state.refusals_checked = false;
    for round in 0..2 {
        here.local
            .insert("kv:mine".into(), json!({"by": format!("HERE {round}")}));
        let (compacted, _) = cycle_compacting(&mut here, &folder);
        assert!(compacted, "round {round} compacted");
        let files = folder.files.borrow().clone();
        assert!(
            files.contains_key(evil_log),
            "round {round}: coverage from before the fix pruned the log holding the skipped record"
        );
        assert!(
            files.contains_key(worse_snapshot),
            "round {round}: the snapshot holding the skipped record was pruned"
        );
    }
    let ours = folder
        .files
        .borrow()
        .values()
        .filter_map(|payload| serde_json::from_str::<Value>(payload).ok())
        .find(|file| file["kind"] == "snapshot" && file["device"] == "HERE")
        .expect("HERE wrote a snapshot");
    for device in ["EVIL", "WORSE"] {
        assert!(
            ours["vv"][device].as_u64().unwrap_or(0) < 1,
            "the new snapshot doesn't claim the skipped record from {device}: {}",
            ours["vv"]
        );
    }
}

#[test]
fn a_known_file_left_out_of_a_partial_listing_keeps_the_rescan_open_and_compaction_off() {
    let good = format_hlc(fixed_now() - 5_000, 0, "GOOD");
    let folder = Folder::with(&[log("GOOD", 1, &[("kv:e", &good)])]);
    let mut here = Device::new(Clock::with_now("HERE", None, fixed_now));
    here.cycle(&folder);
    let ids: Vec<String> = folder.files.borrow().keys().cloned().collect();
    let log_id = ids
        .iter()
        .find(|id| id.starts_with("file"))
        .expect("the GOOD log")
        .clone();
    here.state.refusals_checked = false;
    folder.unlisted.borrow_mut().insert(log_id.clone());
    here.local
        .insert("kv:mine".into(), json!({"by": "HERE again"}));
    let compacted = cycle_with(&mut here, &folder, compacting());
    assert!(
        !here.state.refusals_checked,
        "a known file the listing left out wasn't checked"
    );
    assert!(
        !compacted,
        "no snapshot claims coverage the re-scan never checked"
    );
    assert!(folder.files.borrow().contains_key(&log_id));
    here.local
        .insert("kv:mine".into(), json!({"by": "HERE a third time"}));
    let past_give_up = ScopeOptions {
        damaged_give_up: -1,
        ..compacting()
    };
    let compacted = cycle_with(&mut here, &folder, past_give_up);
    assert!(
        !here.state.refusals_checked && !compacted,
        "a second cut-short listing, even past the give-up time, doesn't finish the re-scan"
    );
    here.local
        .insert("kv:mine".into(), json!({"by": "HERE a fourth time"}));
    let compacted = cycle_with(&mut here, &folder, compacting());
    assert!(
        !here.state.refusals_checked && !compacted,
        "the file left unread past the give-up time still keeps the re-scan open"
    );
    folder.unlisted.borrow_mut().clear();
    cycle_with(&mut here, &folder, compacting());
    assert!(
        here.state.refusals_checked,
        "once every file is read the re-scan finishes"
    );
}

#[test]
fn a_held_file_never_lets_a_deleted_value_come_back_through_compaction() {
    let good = format_hlc(fixed_now() - 50_000, 0, "AAAA");
    let odd = "0mwwsalis.0000000000000.AAAA";
    let folder = Folder::with(&[log("AAAA", 1, &[("kv:x", &good), ("kv:y", odd)])]);
    let mut here = Device::new(Clock::with_now("HERE", None, fixed_now));
    cycle_compacting(&mut here, &folder);
    assert!(here.state.records.contains_key("kv:x"));
    here.state.vv.insert("AAAA".into(), 1);
    here.local.shift_remove("kv:x");
    let expiring = ScopeOptions {
        tombstone_ttl: -1,
        ..compacting()
    };
    cycle_with(&mut here, &folder, expiring);
    let expiring = ScopeOptions {
        tombstone_ttl: -1,
        ..compacting()
    };
    cycle_with(&mut here, &folder, expiring);
    let mut fresh = Device::new(Clock::with_now("FRESH", None, fixed_now));
    cycle_compacting(&mut fresh, &folder);
    assert!(
        fresh
            .state
            .records
            .get("kv:x")
            .is_none_or(|record| record.v.is_null()),
        "a value deleted on HERE came back on a fresh device"
    );
}

#[test]
fn a_held_file_keeps_only_its_own_keys_from_expiring() {
    let good = format_hlc(fixed_now() - 50_000, 0, "AAAA");
    let odd = "0mwwsalis.0000000000000.AAAA";
    let folder = Folder::with(&[
        log("AAAA", 1, &[("kv:x", &good), ("kv:y", odd)]),
        log("BBBB", 1, &[("kv:old", &good)]),
    ]);
    let mut here = Device::new(Clock::with_now("HERE", None, fixed_now));
    here.cycle(&folder);
    assert!(here.state.records.contains_key("kv:old"));
    assert!(!here.state.held_files.is_empty());
    let expiring = |key: &str, _: &Value, _: i64| key == "kv:old" || key == "kv:x";
    let options = ScopeOptions {
        expired: Some(&expiring),
        ..compacting()
    };
    cycle_with(&mut here, &folder, options);
    assert!(
        !here.state.records.contains_key("kv:old"),
        "a key no held file names still expires"
    );
    assert!(
        here.state.records.contains_key("kv:x"),
        "a key a held file names is kept, so its old put can't come back"
    );
}
