use std::time::Duration;

use super::*;
use crate::turns::Turns;

const FILES: [&str; 2] = ["a", "b"];
const ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

fn here(job: Job) -> io::Result<()> {
    job();
    Ok(())
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(20)
}

type Disk = Arc<Mutex<BTreeMap<&'static str, usize>>>;

fn write(disk: &Disk, file: &'static str, save: usize, refusals: usize) -> Write {
    let (disk, left) = (disk.clone(), Mutex::new(refusals));
    Box::new(move || {
        let mut left = left.lock().unwrap();
        if *left > 0 {
            *left -= 1;
            return Err(io::ErrorKind::StorageFull.into());
        }
        disk.lock().unwrap().insert(file, save);
        Ok(())
    })
}

#[test]
fn every_order_and_refusal_of_three_saves_ends_with_the_newest_or_says_so() {
    for case in 0..6usize.pow(3) {
        let saves_of = [case % 6, case / 6 % 6, case / 36].map(|one| (FILES[one % 2], one / 2));
        for order in ORDERS {
            let (saves, disk) = (Arc::new(Saves::default()), Disk::default());
            let mut turns = BTreeMap::from(FILES.map(|file| (file, Turns::default())));
            let mut waiting = [0, 1, 2].map(|save| {
                let turn = turns.get_mut(saves_of[save].0).unwrap().take();
                Some((saves.begin(), turn))
            });
            for save in order {
                assert_eq!(saves.settle_by(Instant::now(), here), Ended::StillSaving);
                let (saving, turn) = waiting[save].take().unwrap();
                let (file, refusals) = saves_of[save];
                saving.run(file, turn, write(&disk, file, save, refusals));
            }
            let ended = saves.settle_by(Instant::now(), here);
            let newest = FILES.map(|file| (0..3).rfind(|save| saves_of[*save].0 == file));
            let kept = |save: &Option<usize>| save.is_none_or(|save| saves_of[save].1 < 2);
            let wanted = if newest.iter().all(kept) {
                Ended::Saved
            } else {
                Ended::Refused
            };
            assert_eq!(ended, wanted, "{saves_of:?} in {order:?}");
            for (file, newest) in FILES.into_iter().zip(newest) {
                if kept(&newest) {
                    let on_disk = disk.lock().unwrap().get(file).copied();
                    assert_eq!(on_disk, newest, "{file} of {saves_of:?} in {order:?}");
                }
            }
        }
    }
}

#[test]
fn a_save_that_is_not_repeated_leaves_nothing_for_the_quit() {
    let (saves, disk, mut turns) = (
        Arc::new(Saves::default()),
        Disk::default(),
        Turns::default(),
    );
    let (older, newer) = (turns.take(), turns.take());
    saves.begin().run("a", older, write(&disk, "a", 0, 2));
    saves.begin().run_once("a", newer, write(&disk, "a", 1, 1));
    assert_eq!(saves.settle_by(Instant::now(), here), Ended::Saved);
    assert!(disk.lock().unwrap().is_empty());
}

#[test]
fn a_quit_waits_for_a_save_that_is_still_running() {
    let (saves, disk, mut turns) = (
        Arc::new(Saves::default()),
        Disk::default(),
        Turns::default(),
    );
    let (saving, turn) = (saves.begin(), turns.take());
    let slow = write(&disk, "a", 7, 0);
    std::thread::scope(|scope| {
        let (asked, waits) = std::sync::mpsc::channel();
        scope.spawn(move || {
            waits.recv().unwrap();
            saving.run("a", turn, slow);
        });
        assert_eq!(saves.settle_by(Instant::now(), here), Ended::StillSaving);
        asked.send(()).unwrap();
        assert_eq!(saves.settle_by(soon(), here), Ended::Saved);
    });
    assert_eq!(disk.lock().unwrap()["a"], 7);
}

#[test]
fn a_quit_that_cannot_try_again_says_so() {
    let (saves, disk, mut turns) = (
        Arc::new(Saves::default()),
        Disk::default(),
        Turns::default(),
    );
    saves
        .begin()
        .run("a", turns.take(), write(&disk, "a", 0, 1));
    let none_left = |_: Job| Err(io::ErrorKind::WouldBlock.into());
    assert_eq!(saves.settle_by(Instant::now(), none_left), Ended::Refused);
    saves
        .begin()
        .run("a", turns.take(), write(&disk, "a", 0, 1));
    for once in [false, true] {
        let (saving, newer) = (saves.begin(), turns.take());
        let write = write(&disk, "a", 1, 0);
        if once {
            saving.run_once("a", newer, write);
        } else {
            saving.run("a", newer, write);
        }
        assert_eq!(saves.settle_by(Instant::now(), none_left), Ended::Saved);
        saves
            .begin()
            .run("a", turns.take(), self::write(&disk, "a", 2, 1));
    }
    assert_eq!(saves.settle_by(Instant::now(), none_left), Ended::Refused);
    let kept = std::cell::RefCell::new(None);
    saves
        .begin()
        .run("a", turns.take(), write(&disk, "a", 1, 1));
    let hangs = |job: Job| {
        kept.replace(Some(job));
        Ok(())
    };
    assert_eq!(saves.settle_by(Instant::now(), hangs), Ended::StillSaving);
}

#[test]
fn a_quit_that_cannot_start_retrying_keeps_the_refused_save_for_later() {
    let (saves, disk, mut turns) = (
        Arc::new(Saves::default()),
        Disk::default(),
        Turns::default(),
    );
    saves
        .begin()
        .run("a", turns.take(), write(&disk, "a", 0, 1));
    let none_left = |_: Job| Err(io::ErrorKind::WouldBlock.into());
    assert_eq!(saves.settle_by(Instant::now(), none_left), Ended::Refused);
    assert_eq!(saves.settle_by(Instant::now(), none_left), Ended::Refused);
    assert_eq!(saves.settle_by(Instant::now(), here), Ended::Saved);
    assert_eq!(disk.lock().unwrap().get("a").copied(), Some(0));
}

#[test]
fn a_newer_save_during_a_failed_retry_start_wins_over_the_older_refused_one() {
    let (saves, disk) = (Arc::new(Saves::default()), Disk::default());
    let mut turns_a = Turns::default();
    let mut turns_b = Turns::default();
    let mut turns_c = Turns::default();

    saves
        .begin()
        .run("a", turns_a.take(), write(&disk, "a", 0, 1));
    saves
        .begin()
        .run("c", turns_c.take(), write(&disk, "c", 10, 1));
    let newer_a = turns_a.take();
    let newer_b = turns_b.take();
    let fail_with_newer_refusals = |_: Job| {
        saves.begin().run("a", newer_a, write(&disk, "a", 1, 1));
        saves.begin().run("b", newer_b, write(&disk, "b", 2, 1));
        Err(io::ErrorKind::WouldBlock.into())
    };
    assert_eq!(
        saves.settle_by(Instant::now(), fail_with_newer_refusals),
        Ended::Refused
    );
    assert_eq!(saves.settle_by(Instant::now(), here), Ended::Saved);
    assert_eq!(disk.lock().unwrap().get("a").copied(), Some(1));
    assert_eq!(disk.lock().unwrap().get("b").copied(), Some(2));
    assert_eq!(disk.lock().unwrap().get("c").copied(), Some(10));

    saves
        .begin()
        .run("a", turns_a.take(), write(&disk, "a", 3, 1));
    let succeeded_a = turns_a.take();
    let fail_with_newer_success = |_: Job| {
        saves.begin().run("a", succeeded_a, write(&disk, "a", 4, 0));
        Err(io::ErrorKind::WouldBlock.into())
    };
    assert_eq!(
        saves.settle_by(Instant::now(), fail_with_newer_success),
        Ended::Refused
    );
    let none_left = |_: Job| Err(io::ErrorKind::WouldBlock.into());
    assert_eq!(saves.settle_by(Instant::now(), none_left), Ended::Saved);
    assert_eq!(disk.lock().unwrap().get("a").copied(), Some(4));

    saves
        .begin()
        .run("a", turns_a.take(), write(&disk, "a", 5, 1));
    let once_a = turns_a.take();
    let fail_with_newer_run_once = |_: Job| {
        saves.begin().run_once("a", once_a, write(&disk, "a", 6, 1));
        Err(io::ErrorKind::WouldBlock.into())
    };
    assert_eq!(
        saves.settle_by(Instant::now(), fail_with_newer_run_once),
        Ended::Refused
    );
    assert_eq!(saves.settle_by(Instant::now(), none_left), Ended::Saved);
    assert_eq!(disk.lock().unwrap().get("a").copied(), Some(4));
}

#[test]
fn a_dropped_retry_job_keeps_the_refused_save_for_later() {
    let (saves, disk, mut turns) = (
        Arc::new(Saves::default()),
        Disk::default(),
        Turns::default(),
    );
    saves
        .begin()
        .run("a", turns.take(), write(&disk, "a", 5, 1));
    let drops = |job: Job| {
        drop(job);
        Ok(())
    };
    assert_eq!(saves.settle_by(Instant::now(), drops), Ended::Refused);
    assert_eq!(saves.settle_by(Instant::now(), here), Ended::Saved);
    assert_eq!(disk.lock().unwrap().get("a").copied(), Some(5));
}

#[test]
fn a_failed_retry_start_returns_while_a_newer_write_is_blocked() {
    for newer_fails in [false, true] {
        let (saves, disk, mut turns) = (
            Arc::new(Saves::default()),
            Disk::default(),
            Turns::default(),
        );
        saves
            .begin()
            .run("a", turns.take(), write(&disk, "a", 0, 1));
        let newer = turns.take();
        std::thread::scope(|scope| {
            let (entered_tx, entered_rx) = std::sync::mpsc::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let saves_worker = saves.clone();
            let disk_worker = disk.clone();
            let start = |job: Job| {
                let saving = saves_worker.begin();
                let slow_disk = disk_worker.clone();
                let first_attempt = Mutex::new(true);
                scope.spawn(move || {
                    saving.run(
                        "a",
                        newer,
                        Box::new(move || {
                            let mut first = first_attempt.lock().unwrap();
                            if *first {
                                *first = false;
                                entered_tx.send(()).expect("notify start");
                                release_rx
                                    .recv_timeout(Duration::from_secs(5))
                                    .expect("settle_by returned while write was blocked");
                                if newer_fails {
                                    return Err(io::ErrorKind::StorageFull.into());
                                }
                            }
                            slow_disk.lock().unwrap().insert("a", 9);
                            Ok(())
                        }),
                    );
                });
                entered_rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("newer write entered");
                drop(job);
                Err(io::ErrorKind::WouldBlock.into())
            };
            assert_eq!(saves.settle_by(Instant::now(), start), Ended::Refused);
            assert_eq!(saves.settle_by(Instant::now(), here), Ended::StillSaving);
            release_tx.send(()).unwrap();
        });
        let none_left = |_: Job| Err(io::ErrorKind::WouldBlock.into());
        if newer_fails {
            assert_eq!(saves.settle_by(Instant::now(), none_left), Ended::Refused);
            assert_eq!(saves.settle_by(Instant::now(), here), Ended::Saved);
        } else {
            assert_eq!(saves.settle_by(Instant::now(), none_left), Ended::Saved);
        }
        assert_eq!(disk.lock().unwrap().get("a").copied(), Some(9));
    }
}

#[test]
fn every_retry_start_outcome_and_second_settler_preserves_the_newest_save() {
    #[derive(Clone, Copy, Debug)]
    enum During {
        Nothing,
        NewerFailsA,
        NewerSucceedsA,
        NewerRunOnceA,
        NewerFailsB,
    }

    #[derive(Clone, Copy, Debug)]
    enum StartMode {
        RunInline,
        StartErr,
        DropJobOk,
        HangThenRun,
        HangThenDrop,
    }

    let none_left = |_: Job| Err(io::ErrorKind::WouldBlock.into());

    for a_refusals in [0usize, 1, 2] {
        for b_refusals in [0usize, 1] {
            if a_refusals == 0 && b_refusals == 0 {
                continue;
            }
            for during in [
                During::Nothing,
                During::NewerFailsA,
                During::NewerSucceedsA,
                During::NewerRunOnceA,
                During::NewerFailsB,
            ] {
                for mode in [
                    StartMode::RunInline,
                    StartMode::StartErr,
                    StartMode::DropJobOk,
                    StartMode::HangThenRun,
                    StartMode::HangThenDrop,
                ] {
                    let (saves, disk) = (Arc::new(Saves::default()), Disk::default());
                    let mut turns_a = Turns::default();
                    let mut turns_b = Turns::default();
                    if a_refusals > 0 {
                        saves
                            .begin()
                            .run("a", turns_a.take(), write(&disk, "a", 1, a_refusals));
                    }
                    if b_refusals > 0 {
                        saves
                            .begin()
                            .run("b", turns_b.take(), write(&disk, "b", 2, b_refusals));
                    }

                    let next_a = turns_a.take();
                    let next_b = turns_b.take();
                    let kept = std::cell::RefCell::new(None);
                    let run_during = || match during {
                        During::Nothing => {}
                        During::NewerFailsA => {
                            saves.begin().run("a", next_a, write(&disk, "a", 11, 1));
                        }
                        During::NewerSucceedsA => {
                            saves.begin().run("a", next_a, write(&disk, "a", 12, 0));
                        }
                        During::NewerRunOnceA => {
                            saves
                                .begin()
                                .run_once("a", next_a, write(&disk, "a", 13, 1));
                        }
                        During::NewerFailsB => {
                            saves.begin().run("b", next_b, write(&disk, "b", 21, 1));
                        }
                    };

                    let first = saves.settle_by(Instant::now(), |job| {
                        run_during();
                        match mode {
                            StartMode::RunInline => {
                                job();
                                Ok(())
                            }
                            StartMode::StartErr => Err(io::ErrorKind::WouldBlock.into()),
                            StartMode::DropJobOk => {
                                drop(job);
                                Ok(())
                            }
                            StartMode::HangThenRun | StartMode::HangThenDrop => {
                                kept.replace(Some(job));
                                Ok(())
                            }
                        }
                    });

                    let a_still_refused_without_retry = match during {
                        During::Nothing | During::NewerFailsB => a_refusals > 0,
                        During::NewerFailsA => true,
                        During::NewerSucceedsA | During::NewerRunOnceA => false,
                    };
                    let b_still_refused_without_retry = match during {
                        During::NewerFailsB => true,
                        _ => b_refusals > 0,
                    };
                    let a_still_refused_after_retry = match during {
                        During::Nothing | During::NewerFailsB => a_refusals > 1,
                        During::NewerFailsA => true,
                        During::NewerSucceedsA | During::NewerRunOnceA => false,
                    };
                    let b_still_refused_after_retry = match during {
                        During::NewerFailsB => true,
                        _ => b_refusals > 1,
                    };

                    match mode {
                        StartMode::StartErr => {
                            assert_eq!(
                                first,
                                Ended::Refused,
                                "{a_refusals} {b_refusals} {during:?}"
                            );
                        }
                        StartMode::DropJobOk => {
                            let expected_first =
                                if a_still_refused_without_retry || b_still_refused_without_retry {
                                    Ended::Refused
                                } else {
                                    Ended::Saved
                                };
                            assert_eq!(
                                first, expected_first,
                                "{a_refusals} {b_refusals} {during:?} {mode:?}"
                            );
                        }
                        StartMode::RunInline => {
                            let expected_first =
                                if a_still_refused_after_retry || b_still_refused_after_retry {
                                    Ended::Refused
                                } else {
                                    Ended::Saved
                                };
                            assert_eq!(
                                first, expected_first,
                                "{a_refusals} {b_refusals} {during:?} {mode:?}"
                            );
                        }
                        StartMode::HangThenRun | StartMode::HangThenDrop => {
                            assert_eq!(
                                first,
                                Ended::StillSaving,
                                "{a_refusals} {b_refusals} {during:?} {mode:?}"
                            );
                            assert_eq!(
                                saves.settle_by(Instant::now(), here),
                                Ended::StillSaving,
                                "{a_refusals} {b_refusals} {during:?} {mode:?}"
                            );
                            let job = kept.borrow_mut().take().unwrap();
                            if matches!(mode, StartMode::HangThenRun) {
                                job();
                            } else {
                                drop(job);
                            }
                        }
                    }

                    if matches!(
                        mode,
                        StartMode::StartErr | StartMode::DropJobOk | StartMode::HangThenDrop
                    ) {
                        let expected_probe =
                            if a_still_refused_without_retry || b_still_refused_without_retry {
                                Ended::Refused
                            } else {
                                Ended::Saved
                            };
                        assert_eq!(
                            saves.settle_by(Instant::now(), none_left),
                            expected_probe,
                            "{a_refusals} {b_refusals} {during:?} {mode:?}"
                        );
                    }

                    let mut settled = Ended::Refused;
                    for _ in 0..3 {
                        settled = saves.settle_by(Instant::now(), here);
                        if settled == Ended::Saved {
                            break;
                        }
                    }
                    assert_eq!(
                        settled,
                        Ended::Saved,
                        "{a_refusals} {b_refusals} {during:?} {mode:?}"
                    );
                    assert_eq!(
                        saves.settle_by(Instant::now(), none_left),
                        Ended::Saved,
                        "{a_refusals} {b_refusals} {during:?} {mode:?}"
                    );

                    let expected_a = match during {
                        During::Nothing | During::NewerFailsB => (a_refusals > 0).then_some(1),
                        During::NewerFailsA => Some(11),
                        During::NewerSucceedsA => Some(12),
                        During::NewerRunOnceA => None,
                    };
                    let expected_b = match during {
                        During::NewerFailsB => Some(21),
                        _ => (b_refusals > 0).then_some(2),
                    };
                    assert_eq!(
                        disk.lock().unwrap().get("a").copied(),
                        expected_a,
                        "{a_refusals} {b_refusals} {during:?} {mode:?}"
                    );
                    assert_eq!(
                        disk.lock().unwrap().get("b").copied(),
                        expected_b,
                        "{a_refusals} {b_refusals} {during:?} {mode:?}"
                    );
                }
            }
        }
    }
}
