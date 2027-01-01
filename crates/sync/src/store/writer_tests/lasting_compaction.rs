use super::super::codec::{FORMAT, FrameHeader};
use super::super::fold::Folding;
use super::super::writer::{COMPACT_EVERY_MS, FRAMES_LIMIT};
use super::*;

fn idle_doc(base: &SyncDoc, at: i64) -> SyncDoc {
    let mut doc = base.clone();
    doc.last_synced_at = Some(at);
    doc.clock = Some(state::sync_engine::format_hlc(at, 0, "DEV1"));
    doc
}

fn idle_frame(store: &mut SyncStore, at: i64) {
    let doc = idle_doc(&store.head().doc, at);
    commit_doc(store, doc).unwrap();
}

fn body_clock_frame(store: &mut SyncStore, at: i64) {
    let t = Txn {
        clock: Some(state::sync_engine::format_hlc(at, 1, "DEV1")),
        ..Txn::default()
    };
    commit(store, t).unwrap();
}

fn assert_lasting_cleared_on_snapshot(fs: &Arc<RecordingFs>, store: &mut SyncStore, later: i64) {
    store.compact(store.head().id).unwrap();
    assert!(!store.lasting_changes());
    assert!(!store.compaction_due(later));
    assert!(!reopened(fs).lasting_changes());
    idle_frame(store, later);
    assert!(!store.lasting_changes());
    assert!(!store.compaction_due(later));
    assert!(!reopened(fs).compaction_due(later));
}

#[test]
fn idle_frames_do_not_trigger_hourly_compaction() {
    let (fs, mut store) = new_store();
    let now = state::store::now_ms();
    let later = now + 2 * COMPACT_EVERY_MS;
    idle_frame(&mut store, now);
    body_clock_frame(&mut store, now + 1);
    idle_frame(&mut store, now + 2);
    assert!(!store.lasting_changes());
    assert!(!store.compaction_due(later));
    let reopened_store = reopened(&fs);
    assert!(!reopened_store.lasting_changes());
    assert!(!reopened_store.compaction_due(later));
}

#[test]
fn idle_frames_still_compact_at_the_frame_limit() {
    let (fs, mut store) = new_store();
    let now = state::store::now_ms();
    let later = now + 2 * COMPACT_EVERY_MS;
    for i in 1..FRAMES_LIMIT {
        if i % 2 == 0 {
            body_clock_frame(&mut store, now + i as i64);
        } else {
            idle_frame(&mut store, now + i as i64);
        }
    }
    drop(store);
    let mut store = reopened(&fs);
    assert_eq!(store.head().id.n, FRAMES_LIMIT - 1);
    assert!(!store.lasting_changes());
    assert!(!store.compaction_due(later));
    idle_frame(&mut store, later);
    assert_eq!(store.head().id.n, FRAMES_LIMIT);
    assert!(!store.lasting_changes());
    assert!(store.compaction_due(now));
    assert!(store.compaction_due(later));
    drop(store);
    let reopened_store = reopened(&fs);
    assert!(!reopened_store.lasting_changes());
    assert!(reopened_store.compaction_due(now));
}

#[test]
fn idle_frames_still_compact_at_the_bytes_limit() {
    let (fs, mut store) = new_store();
    let now = state::store::now_ms();
    let later = now + 2 * COMPACT_EVERY_MS;
    let mut big = on_doc();
    big.extra.insert("blob".into(), json!("b".repeat(120_000)));
    commit_doc(&mut store, big).unwrap();
    store.compact(store.head().id).unwrap();
    let limit = store.bytes_limit();
    assert!(!store.lasting_changes());
    let mut hit = false;
    for i in 1..FRAMES_LIMIT {
        idle_frame(&mut store, now + i as i64);
        assert!(!store.lasting_changes());
        if store.compaction_due(now) {
            hit = true;
            assert!(store.head().id.n < FRAMES_LIMIT);
            break;
        }
        assert!(!store.compaction_due(later));
    }
    assert!(hit, "idle frames never hit bytes_limit {limit}");
    drop(store);
    let reopened_store = reopened(&fs);
    assert_eq!(reopened_store.bytes_limit(), limit);
    assert!(!reopened_store.lasting_changes());
    assert!(reopened_store.compaction_due(now));
}

#[test]
fn every_lasting_change_triggers_hourly_compaction_survives_reopen_and_resets_on_snapshot() {
    let now = state::store::now_ms();
    let later = now + 2 * COMPACT_EVERY_MS;
    let cases = [
        "sends",
        "tabCloses",
        "enabled",
        "folder",
        "device_id",
        "types",
        "profiles.sync_id",
        "profiles.enabled",
        "profiles.extra",
        "setup_at",
        "joining",
        "extra.seqs",
        "extra.sessionMark",
        "entry.reset",
        "entry.delta",
        "entry.applying",
        "entry.outgoing",
        "entry.drop",
        "effect.mark",
        "effect.retired",
        "ack.flush",
        "ack.piggyback",
    ];
    for case in cases {
        let (fs, mut store) = new_store();
        match case {
            "profiles.sync_id" | "profiles.enabled" | "profiles.extra" => {
                commit_doc(&mut store, with_link(on_doc(), "p1", "S1", "sg-1")).unwrap();
                store.compact(store.head().id).unwrap();
            }
            "entry.delta" | "entry.applying" | "entry.outgoing" | "entry.drop" => {
                commit_scope(&mut store, "app", &pins_scope()).unwrap();
                store.compact(store.head().id).unwrap();
            }
            "ack.flush" | "ack.piggyback" => {
                commit_fx(&mut store, vec![retired("p-old")]).unwrap();
                store.compact(store.head().id).unwrap();
            }
            _ => {}
        }
        idle_frame(&mut store, now);
        assert!(!store.lasting_changes(), "{case} baseline idle");
        match case {
            "sends" | "tabCloses" => {
                let mut doc = (*store.head().doc).clone();
                doc.extra
                    .insert(case.into(), json!([{"url": "https://removed.example"}]));
                commit_doc(&mut store, doc).unwrap();
                commit_doc(&mut store, on_doc()).unwrap();
            }
            "enabled" => {
                let mut doc = (*store.head().doc).clone();
                doc.enabled = false;
                commit_doc(&mut store, doc).unwrap();
                commit_doc(&mut store, on_doc()).unwrap();
            }
            "folder" => {
                let mut doc = (*store.head().doc).clone();
                doc.folder = Some("/other".into());
                commit_doc(&mut store, doc).unwrap();
            }
            "device_id" => {
                let mut doc = (*store.head().doc).clone();
                doc.device_id = Some("DEV2".into());
                commit_doc(&mut store, doc).unwrap();
            }
            "types" => {
                let mut doc = (*store.head().doc).clone();
                doc.types.insert("bookmarks".into(), false);
                commit_doc(&mut store, doc).unwrap();
            }
            "profiles.sync_id" => {
                let mut doc = (*store.head().doc).clone();
                doc.profiles["p1"].sync_id = "S2".into();
                commit_doc(&mut store, doc).unwrap();
            }
            "profiles.enabled" => {
                let mut doc = (*store.head().doc).clone();
                doc.profiles["p1"].enabled = false;
                commit_doc(&mut store, doc).unwrap();
            }
            "profiles.extra" => {
                let mut doc = (*store.head().doc).clone();
                doc.profiles["p1"]
                    .extra
                    .insert("themeAdopting".into(), json!(true));
                commit_doc(&mut store, doc).unwrap();
            }
            "setup_at" => {
                let mut doc = (*store.head().doc).clone();
                doc.setup_at = Some(now);
                commit_doc(&mut store, doc).unwrap();
            }
            "joining" => {
                let mut doc = (*store.head().doc).clone();
                doc.joining = true;
                commit_doc(&mut store, doc).unwrap();
            }
            "extra.seqs" => {
                let mut doc = (*store.head().doc).clone();
                doc.extra.insert("seqs".into(), json!({"app": 1}));
                commit_doc(&mut store, doc).unwrap();
            }
            "extra.sessionMark" => {
                let mut doc = (*store.head().doc).clone();
                doc.extra.insert("sessionMark".into(), json!("sm-1"));
                commit_doc(&mut store, doc).unwrap();
            }
            "entry.reset" => commit_scope(&mut store, "app", &pins_scope()).unwrap(),
            "entry.delta" => {
                let mut rest_only = (*store.head().scopes)["app"].clone();
                rest_only.rebase_id = Some("rb-1".into());
                commit_delta(&mut store, &rest_only, Owed::default()).unwrap();
            }
            "entry.applying" => {
                let p0 = Entry::Applying {
                    scope: "app".into(),
                    sgen: "sg-a".into(),
                    chunk: json!({"id": 7, "p": "pin:", "l": "o", "at": 1, "n": 2, "i": 0, "k": {"pin:x": [null, "\"X\""]}}),
                };
                let p1 = Entry::Applying {
                    scope: "app".into(),
                    sgen: "sg-a".into(),
                    chunk: json!({"id": 7, "p": "pin:", "l": "o", "at": 1, "n": 2, "i": 1, "k": {"pin:y": [null, "\"Y\""]}}),
                };
                commit(&mut store, su(vec![p0, p1])).unwrap();
            }
            "entry.outgoing" => {
                let log_file: LogFile = serde_json::from_value(json!({
                    "v": 1, "kind": "log", "device": "DEV1", "seq": 1, "at": 1,
                    "ops": [{"k": "pin:c", "h": "0001790000000001-0000-DEV1", "v": "C"}]
                }))
                .unwrap();
                commit(
                    &mut store,
                    su(vec![Entry::Outgoing {
                        scope: "app".into(),
                        sgen: "sg-a".into(),
                        files: vec![log_file],
                    }]),
                )
                .unwrap();
            }
            "entry.drop" => {
                commit(
                    &mut store,
                    su(vec![Entry::Drop {
                        scope: "app".into(),
                    }]),
                )
                .unwrap();
            }
            "effect.mark" => {
                commit_fx(&mut store, vec![mark("m1")]).unwrap();
            }
            "effect.retired" => {
                commit_fx(&mut store, vec![retired("p9")]).unwrap();
            }
            "ack.flush" => {
                assert_eq!(run_fx(&mut store, false).0, 1);
                store.flush_acks().unwrap().unwrap();
            }
            "ack.piggyback" => {
                assert_eq!(run_fx(&mut store, false).0, 1);
                idle_frame(&mut store, now + 1);
            }
            _ => unreachable!("{case}"),
        }
        idle_frame(&mut store, now + 2);
        assert!(store.lasting_changes(), "{case}");
        assert!(store.compaction_due(later), "{case}");
        drop(store);
        let mut reopened_store = reopened(&fs);
        assert!(reopened_store.lasting_changes(), "{case} after reopen");
        assert!(reopened_store.compaction_due(later), "{case} after reopen");
        assert_lasting_cleared_on_snapshot(&fs, &mut reopened_store, later);
    }

    let mut folding = Folding::from_head(Head::default());
    folding.apply_body(&super::super::codec::FrameBody {
        clock: None,
        entries: vec![Entry::Delta {
            scope: "missing".into(),
            sgen: "sg-wrong".into(),
            records: BTreeMap::new(),
            base: BTreeMap::new(),
            rest: json!({}),
        }],
    });
    assert_eq!(folding.foreign, 1);
    assert!(folding.lasting_changes);

    let mut folding_reset = Folding::from_head(Head::default());
    folding_reset.apply_body(&super::super::codec::FrameBody {
        clock: None,
        entries: vec![Entry::Reset {
            scope: "foreign".into(),
            sgen: "sg-f".into(),
            state: json!("not-a-scope"),
        }],
    });
    assert_eq!(folding_reset.foreign, 1);
    assert!(folding_reset.lasting_changes);

    let mut folding_header = Folding::from_head(Head::default());
    folding_header.apply_header(&FrameHeader {
        v: FORMAT,
        kind: "frame".into(),
        generation: 1,
        n: 1,
        prev: String::new(),
        doc: None,
        effects: Vec::new(),
        acks: vec!["g1.f0.0".into()],
    });
    assert!(folding_header.lasting_changes);

    let (fs, mut store) = new_store();
    commit_scope(&mut store, "app", &pins_scope()).unwrap();
    assert!(store.lasting_changes());
    setup2(&mut store).unwrap();
    assert!(!store.lasting_changes());
    assert!(!reopened(&fs).lasting_changes());

    commit_fx(&mut store, vec![mark("before-stop")]).unwrap();
    assert!(store.lasting_changes());
    stop_head(&mut store, SyncDoc::default(), None).unwrap();
    assert!(!store.lasting_changes());
    assert!(!SyncStore::open(data(), fs).unwrap().lasting_changes());
}

#[test]
fn locked_reopen_is_conservative_for_sealed_frames_and_exact_after_unlock() {
    let now = state::store::now_ms();
    let later = now + 2 * COMPACT_EVERY_MS;

    let (fs, mut store) = new_store();
    idle_frame(&mut store, now);
    drop(store);
    let mut locked = SyncStore::open(data(), fs).unwrap();
    assert!(locked.head().locked);
    assert!(!locked.lasting_changes());
    assert!(!locked.compaction_due(later));
    idle_frame(&mut locked, now + 1);
    assert!(!locked.lasting_changes());
    locked.unlock(keys()).unwrap();
    assert!(!locked.lasting_changes());
    assert!(!locked.compaction_due(later));

    let (fs, mut store) = new_store();
    idle_frame(&mut store, now);
    drop(store);
    let mut locked = SyncStore::open(data(), fs).unwrap();
    let mut with_send = (*locked.head().doc).clone();
    with_send
        .extra
        .insert("sends".into(), json!([{"url": "https://a.example"}]));
    commit_doc(&mut locked, with_send).unwrap();
    commit_doc(&mut locked, on_doc()).unwrap();
    assert!(locked.lasting_changes());
    assert!(locked.compaction_due(later));
    locked.unlock(keys()).unwrap();
    assert!(locked.lasting_changes());
    assert!(locked.compaction_due(later));

    let (fs, mut store) = new_store();
    commit_scope(&mut store, "app", &pins_scope()).unwrap();
    drop(store);
    let mut locked = SyncStore::open(data(), fs).unwrap();
    assert!(locked.head().locked);
    assert!(locked.lasting_changes());
    assert!(locked.compaction_due(later));
    assert_eq!(
        locked.unlock(Arc::new(SyncKeys::new(&[1u8; 32]))),
        Err(CommitError::Locked)
    );
    assert!(locked.lasting_changes());
    idle_frame(&mut locked, now + 1);
    assert!(locked.lasting_changes());
    locked.unlock(keys()).unwrap();
    assert!(locked.lasting_changes());
    assert!(locked.compaction_due(later));

    let (fs, mut store) = new_store();
    body_clock_frame(&mut store, now);
    assert!(!store.lasting_changes());
    drop(store);
    let mut locked = SyncStore::open(data(), fs).unwrap();
    assert!(locked.head().locked);
    assert!(locked.lasting_changes());
    assert!(locked.compaction_due(later));
    locked.unlock(keys()).unwrap();
    assert!(!locked.lasting_changes());
    assert!(!locked.compaction_due(later));
}

#[test]
fn failed_compaction_preserves_lasting_changes_and_torn_tail_recomputes_from_disk() {
    let now = state::store::now_ms();
    let later = now + 2 * COMPACT_EVERY_MS;

    let (at, fs, mut store) = capped_store(ROOMY_CAP);
    for scope in ["a", "b", "c"] {
        commit_bulky(&mut store, scope, scope, 5).unwrap();
    }
    assert!(store.lasting_changes());
    fs.cap.store(SMALL_CAP, Ordering::SeqCst);
    assert_io(store.compact(store.head().id));
    assert!(store.lasting_changes());
    assert!(store.compaction_due(later));
    drop(store);
    fs.cap.store(ROOMY_CAP, Ordering::SeqCst);
    let again = reopen_at(at.path(), fs);
    assert!(again.lasting_changes());
    assert!(again.compaction_due(later));

    let (fs, mut store) = new_store();
    idle_frame(&mut store, now);
    commit_scope(&mut store, "app", &pins_scope()).unwrap();
    let dir = gen_path(data(), store.head().id.generation);
    let tail = store.head().id.n;
    drop(store);
    tear(&fs, &dir, tail);
    let again = reopened(&fs);
    assert_eq!(again.head().id.n, tail - 1);
    assert!(!again.lasting_changes());
    assert!(!again.compaction_due(later));

    let (fs, mut store) = new_store();
    commit_scope(&mut store, "app", &pins_scope()).unwrap();
    idle_frame(&mut store, now);
    let dir = gen_path(data(), store.head().id.generation);
    let tail = store.head().id.n;
    drop(store);
    tear(&fs, &dir, tail);
    let again = reopened(&fs);
    assert_eq!(again.head().id.n, tail - 1);
    assert!(again.lasting_changes());
    assert!(again.compaction_due(later));
}

#[test]
fn past_oversized_and_compact_to_fit_preserve_lasting_changes() {
    let _started = telemetry::test_client::start_isolated(true);
    let now = state::store::now_ms();
    let later = now + 2 * COMPACT_EVERY_MS;

    let at = tempfile::tempdir().unwrap();
    let old = init_store(at.path(), Arc::new(RealFs)).head().id.generation;
    bloat(&gen_path(at.path(), old).join(SNAPSHOT));
    let mut past = SyncStore::open_past_oversized(at.path(), Arc::new(RealFs)).unwrap();
    assert!(!past.lasting_changes());
    assert!(!past.compaction_due(later));
    past.install(Generation {
        setup: Some("su-1".into()),
        device: Some("DEV1".into()),
        doc: on_doc(),
        scopes: Scopes::new(),
        sgens: BTreeMap::new(),
        clock: None,
        effects: Vec::new(),
        carry_effects: false,
        keys: Some(keys()),
    })
    .unwrap();
    assert!(!past.lasting_changes());
    idle_frame(&mut past, now);
    assert!(!past.lasting_changes());
    commit_scope(&mut past, "app", &pins_scope()).unwrap();
    assert!(past.lasting_changes());
    drop(past);
    assert!(reopen_at(at.path(), Arc::new(RealFs)).lasting_changes());

    let (probe_dir, _pfs, mut probed) = acked_chain();
    let compacted = compact_head(&mut probed).unwrap();
    let exact_ack_only = head_gen_bytes(probe_dir.path(), compacted.generation);
    let (at, fs, mut store) = acked_chain();
    assert!(head_gen_bytes(at.path(), store.head().id.generation) > exact_ack_only);
    fs.cap.store(exact_ack_only, Ordering::SeqCst);
    assert_eq!(store.flush_acks().unwrap().unwrap().n, 0);
    assert!(!store.lasting_changes());
    drop(store);
    assert!(!reopen_at(at.path(), fs).lasting_changes());

    let (probe_dir, _pfs, mut probed) = acked_chain();
    let compacted = compact_head(&mut probed).unwrap();
    commit_bulky(&mut probed, "b", "b", 1).unwrap();
    let exact_lasting = head_gen_bytes(probe_dir.path(), compacted.generation);
    let (at, fs, mut store) = acked_chain();
    fs.cap.store(exact_lasting, Ordering::SeqCst);
    commit_bulky(&mut store, "b", "b", 1).unwrap();
    assert_eq!(store.head().id.n, 1);
    assert!(store.lasting_changes());
    drop(store);
    assert!(reopen_at(at.path(), fs).lasting_changes());

    let (probe_dir, _pfs, mut probed) = acked_chain();
    let compacted = compact_head(&mut probed).unwrap();
    idle_frame(&mut probed, now);
    let exact_idle = head_gen_bytes(probe_dir.path(), compacted.generation);
    let (at, fs, mut store) = acked_chain();
    assert!(head_gen_bytes(at.path(), store.head().id.generation) > exact_idle);
    fs.cap.store(exact_idle, Ordering::SeqCst);
    idle_frame(&mut store, now);
    assert_eq!(store.head().id.n, 1);
    assert!(!store.lasting_changes());
    assert!(!store.compaction_due(later));
    drop(store);
    let reopened_store = reopen_at(at.path(), fs);
    assert!(!reopened_store.lasting_changes());
    assert!(!reopened_store.compaction_due(later));
}

#[derive(Clone, Copy, Debug)]
enum ModelOp {
    IdleDoc,
    IdleBodyClock,
    AddSends,
    RemoveSends,
    ResetScope,
    AddEffect,
    FlushAck,
    Compact,
}

fn apply_model_op(store: &mut SyncStore, oracle: bool, op: ModelOp, stamp: i64) -> bool {
    match op {
        ModelOp::IdleDoc => {
            idle_frame(store, stamp);
            oracle
        }
        ModelOp::IdleBodyClock => {
            body_clock_frame(store, stamp);
            oracle
        }
        ModelOp::AddSends => {
            let mut next = idle_doc(&store.head().doc, stamp);
            next.extra
                .insert("sends".into(), json!([{"url": "https://a.example"}]));
            let changed = !crate::commits::same_lasting(&store.head().doc, &next);
            commit_doc(store, next).unwrap();
            oracle || changed
        }
        ModelOp::RemoveSends => {
            let mut next = idle_doc(&store.head().doc, stamp);
            next.extra.shift_remove("sends");
            let changed = !crate::commits::same_lasting(&store.head().doc, &next);
            commit_doc(store, next).unwrap();
            oracle || changed
        }
        ModelOp::ResetScope => {
            commit_scope(store, "app", &pins_scope()).unwrap();
            true
        }
        ModelOp::AddEffect => {
            commit_fx(store, vec![retired("p-ret")]).unwrap();
            true
        }
        ModelOp::FlushAck => {
            let (ran, _) = run_fx(store, false);
            if ran > 0 && store.flush_acks().unwrap().is_some() {
                true
            } else {
                oracle
            }
        }
        ModelOp::Compact => {
            store.compact(store.head().id).unwrap();
            false
        }
    }
}

struct Explorer<'a> {
    ops: &'a [ModelOp],
    max_depth: usize,
    now: i64,
    later: i64,
    visited: usize,
}

impl Explorer<'_> {
    fn explore(
        &mut self,
        image: &crate::store::harness::recording::Image,
        oracle: bool,
        depth: usize,
        stamp: i64,
    ) {
        if depth == self.max_depth {
            return;
        }
        for (i, &op) in self.ops.iter().enumerate() {
            let fs = Arc::new(RecordingFs::from_image(data(), image, Recorder::default()));
            let mut store = reopened(&fs);
            let next_stamp = stamp + (i as i64) + 1;
            let next_oracle = apply_model_op(&mut store, oracle, op, next_stamp);
            self.visited += 1;
            assert_eq!(store.lasting_changes(), next_oracle, "{op:?} at {depth}");
            assert!(
                !store.compaction_due(self.now),
                "{op:?} at {depth} before hour"
            );
            assert_eq!(
                store.compaction_due(self.later),
                next_oracle,
                "{op:?} at {depth} after hour"
            );
            let next_image = fs.image(Variant::Durable);
            drop(store);
            let locked_fs = Arc::new(RecordingFs::from_image(
                data(),
                &next_image,
                Recorder::default(),
            ));
            let locked = SyncStore::open(data(), locked_fs).unwrap();
            assert!(
                !next_oracle || locked.lasting_changes(),
                "{op:?} at {depth} locked dropped lasting change"
            );
            drop(locked);
            let reopen_fs = Arc::new(RecordingFs::from_image(
                data(),
                &next_image,
                Recorder::default(),
            ));
            let reopened_store = reopened(&reopen_fs);
            assert_eq!(
                reopened_store.lasting_changes(),
                next_oracle,
                "{op:?} at {depth} reopened"
            );
            assert_eq!(
                reopened_store.compaction_due(self.later),
                next_oracle,
                "{op:?} at {depth} reopened due"
            );
            drop(reopened_store);
            self.explore(&next_image, next_oracle, depth + 1, next_stamp + 16);
        }
    }
}

#[test]
fn exhaustive_state_space_of_lasting_changes_matches_oracle_across_reopen() {
    let now = state::store::now_ms();
    let later = now + 2 * COMPACT_EVERY_MS;
    let (fs, store) = new_store();
    let root = fs.image(Variant::Durable);
    drop(store);

    let full_ops = [
        ModelOp::IdleDoc,
        ModelOp::IdleBodyClock,
        ModelOp::AddSends,
        ModelOp::RemoveSends,
        ModelOp::ResetScope,
        ModelOp::AddEffect,
        ModelOp::FlushAck,
        ModelOp::Compact,
    ];
    let mut full = Explorer {
        ops: &full_ops,
        max_depth: 3,
        now,
        later,
        visited: 0,
    };
    full.explore(&root, false, 0, now);
    assert_eq!(full.visited, 8 + 64 + 512);

    let deep_ops = [
        ModelOp::IdleDoc,
        ModelOp::AddSends,
        ModelOp::RemoveSends,
        ModelOp::ResetScope,
        ModelOp::Compact,
    ];
    let mut deep = Explorer {
        ops: &deep_ops,
        max_depth: 4,
        now,
        later,
        visited: 0,
    };
    deep.explore(&root, false, 0, now);
    assert_eq!(deep.visited, 5 + 25 + 125 + 625);
}
