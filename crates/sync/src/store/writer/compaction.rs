use super::{BYTES_LIMIT, COMPACT_EVERY_MS, FRAMES_LIMIT, MAX_COMPACT_BYTES_LIMIT, SyncStore};

pub(super) struct CompactionState {
    pub(super) compacted_at: i64,
    pub(super) lasting_changes: bool,
}

impl CompactionState {
    pub(super) fn fresh(now: i64) -> Self {
        Self {
            compacted_at: now,
            lasting_changes: false,
        }
    }

    pub(super) fn reset(&mut self, now: i64) {
        self.compacted_at = now;
        self.lasting_changes = false;
    }
}

fn compaction_is_due(
    frames: u64,
    bytes: u64,
    snapshot_bytes: u64,
    lasting_changes: bool,
    compacted_at: i64,
    now: i64,
) -> bool {
    frames >= FRAMES_LIMIT
        || bytes >= snapshot_bytes.clamp(BYTES_LIMIT, MAX_COMPACT_BYTES_LIMIT)
        || (lasting_changes && now.saturating_sub(compacted_at) >= COMPACT_EVERY_MS)
}

impl SyncStore {
    pub fn bytes_limit(&self) -> u64 {
        self.snapshot_bytes
            .clamp(BYTES_LIMIT, MAX_COMPACT_BYTES_LIMIT)
    }

    pub fn compaction_due(&self, now: i64) -> bool {
        compaction_is_due(
            self.head.id.n,
            self.bytes,
            self.snapshot_bytes,
            self.compaction.lasting_changes,
            self.compaction.compacted_at,
            now,
        )
    }

    #[cfg(test)]
    pub(in crate::store) fn lasting_changes(&self) -> bool {
        self.compaction.lasting_changes
    }
}

#[cfg(kani)]
mod proofs {
    use super::super::super::fold::{FrameSignal, fold_frame_lasting};
    use super::{
        BYTES_LIMIT, COMPACT_EVERY_MS, FRAMES_LIMIT, MAX_COMPACT_BYTES_LIMIT, compaction_is_due,
    };

    #[kani::proof]
    fn compaction_due_bounds_clock_only_logs_and_triggers_hourly_only_on_lasting_changes() {
        let frames: u64 = kani::any();
        let bytes: u64 = kani::any();
        let snapshot_bytes: u64 = kani::any();
        let lasting_changes: bool = kani::any();
        let compacted_at: i64 = kani::any();
        let now: i64 = kani::any();

        let limit = snapshot_bytes.clamp(BYTES_LIMIT, MAX_COMPACT_BYTES_LIMIT);
        assert!(limit >= BYTES_LIMIT && limit <= MAX_COMPACT_BYTES_LIMIT);

        let due = compaction_is_due(
            frames,
            bytes,
            snapshot_bytes,
            lasting_changes,
            compacted_at,
            now,
        );
        if frames >= FRAMES_LIMIT || bytes >= limit {
            assert!(due);
        } else if !lasting_changes {
            assert!(!due);
        } else {
            assert_eq!(due, now.saturating_sub(compacted_at) >= COMPACT_EVERY_MS);
        }
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn lasting_changes_tracks_every_durable_signal_across_reopen_lock_and_snapshot() {
        let mut recorded = [FrameSignal::default(); 4];
        let mut count: usize = 0;
        let mut live_lasting = false;
        let mut any_lasting_since_snapshot = false;

        for _ in 0..4 {
            if kani::any::<bool>() {
                live_lasting = false;
                any_lasting_since_snapshot = false;
                count = 0;
            } else {
                let signal = FrameSignal::from_bits(kani::any::<u8>() & 0x1f);
                kani::assume(
                    !signal.has(FrameSignal::ENTRIES) || signal.has(FrameSignal::SEALED_BODY),
                );

                let header_bits = (if signal.has(FrameSignal::DOC_LASTING) {
                    FrameSignal::DOC_LASTING
                } else {
                    0
                }) | (if signal.has(FrameSignal::ACKS) {
                    FrameSignal::ACKS
                } else {
                    0
                }) | (if signal.has(FrameSignal::EFFECTS) {
                    FrameSignal::EFFECTS
                } else {
                    0
                });
                live_lasting =
                    fold_frame_lasting(live_lasting, false, FrameSignal::from_bits(header_bits));
                if signal.has(FrameSignal::SEALED_BODY) {
                    let body_bits = FrameSignal::SEALED_BODY
                        | if signal.has(FrameSignal::ENTRIES) {
                            FrameSignal::ENTRIES
                        } else {
                            0
                        };
                    live_lasting =
                        fold_frame_lasting(live_lasting, false, FrameSignal::from_bits(body_bits));
                }
                any_lasting_since_snapshot |= signal.has(FrameSignal::DOC_LASTING)
                    || signal.has(FrameSignal::ACKS)
                    || signal.has(FrameSignal::EFFECTS)
                    || signal.has(FrameSignal::ENTRIES);
                recorded[count] = signal;
                count += 1;
            }

            let mut reopened_unlocked = false;
            let mut reopened_locked = false;
            let mut i = 0;
            while i < count {
                reopened_unlocked = fold_frame_lasting(reopened_unlocked, false, recorded[i]);
                reopened_locked = fold_frame_lasting(reopened_locked, true, recorded[i]);
                i += 1;
            }
            assert_eq!(live_lasting, reopened_unlocked);
            assert!(!reopened_unlocked || reopened_locked);
            assert_eq!(live_lasting, any_lasting_since_snapshot);
        }
    }
}
