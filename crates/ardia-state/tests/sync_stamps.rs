use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, ExtractContext, Extraction, Listing, ScopeOptions, ScopeState,
    SyncScopeArgs, Transport, TransportError, pull, sync_scope,
};
use ardia_state::sync_engine::{Clock, FileKind, IndexMap, IndexSet, format_hlc, hlc_wall};
use serde_json::{Value, json};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn fixed_now() -> i64 {
    1_790_000_010_000
}

struct Folder {
    files: RefCell<IndexMap<String, String>>,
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
        Ok(Listing {
            files: files
                .iter()
                .filter(|(id, _)| !known.contains(id))
                .map(|(id, p)| (id.clone(), p.clone()))
                .collect(),
            pending: Vec::new(),
            damaged: Vec::new(),
            present: files.keys().cloned().collect(),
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
            "0mwwsalis.zzzzz.EVIL",
            "0mwwsalis.000.EVIL",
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
fn files_carrying_an_unreadable_stamp_are_held_as_damaged_and_leave_the_clock_alone() {
    let good = format_hlc(fixed_now() - 5_000, 0, "GOOD");
    for stamp in hostile_stamps() {
        let payloads = [
            log("EVIL", 1, &[("kv:a", &stamp), ("kv:b", &good)]),
            snapshot("WORSE", &[("kv:c", &stamp), ("kv:d", &good)]),
            log("GOOD", 1, &[("kv:e", &good)]),
        ];
        let (state, mut clock) = pulled(&payloads);
        assert!(
            state.records.values().all(|r| r.h == good),
            "{stamp:?} reached the records"
        );
        assert!(state.records.contains_key("kv:e"), "{stamp:?}");
        assert_eq!(state.damaged.len(), 2, "{stamp:?}");
        assert!(
            state.files.values().all(|f| f.k == FileKind::Log),
            "{stamp:?}"
        );
        let next = clock.tick();
        assert_eq!(hlc_wall(&next), fixed_now(), "{stamp:?} moved the clock");
        assert!(next > good);
    }
}

#[test]
fn changes_stamped_more_than_a_day_ahead_are_refused_and_counted() {
    let far = format_hlc(fixed_now() + 365 * DAY, 3, "AHEAD");
    let edge = format_hlc(fixed_now() + DAY, 0, "AHEAD");
    let past_edge = format_hlc(fixed_now() + DAY + 1, 0, "AHEAD");
    let folder = Folder::with(&[log(
        "AHEAD",
        1,
        &[
            ("kv:far", &far),
            ("kv:edge", &edge),
            ("kv:past", &past_edge),
        ],
    )]);
    let mut state = ScopeState::default();
    let mut clock = Clock::with_now("HERE", None, fixed_now);
    let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(Kv {
        local: IndexMap::new(),
    })];
    let now = fixed_now;
    let cycle = sync_scope(SyncScopeArgs {
        scope: "app",
        state: &mut state,
        transport: &folder,
        adapters: &mut adapters,
        clock: &mut clock,
        device: "HERE",
        now: &now,
        options: ScopeOptions::default(),
    })
    .unwrap();
    assert_eq!(cycle.stamps_refused, 2);
    assert!(!state.records.contains_key("kv:far"));
    assert!(!state.records.contains_key("kv:past"));
    assert_eq!(state.records["kv:edge"].h, edge);
    assert!(hlc_wall(&clock.last()) <= fixed_now() + DAY);
}

#[test]
fn a_clock_restored_from_a_far_future_stamp_stays_within_a_day() {
    let restored = Clock::with_now(
        "HERE",
        Some(&format_hlc(fixed_now() + 365 * DAY, 9, "HERE")),
        fixed_now,
    );
    assert!(hlc_wall(&restored.last()) <= fixed_now() + DAY);
    for stamp in hostile_stamps() {
        let mut restored = Clock::with_now("HERE", Some(&stamp), fixed_now);
        assert_eq!(hlc_wall(&restored.tick()), fixed_now(), "{stamp:?}");
    }
}
