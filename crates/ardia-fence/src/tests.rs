use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

#[test]
fn a_closed_fence_refuses_every_write_under_its_root_and_none_elsewhere() {
    let profile = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    claim(profile.path());
    let nested = profile.path().join("sync/store");
    fs::create_dir_all(&nested).unwrap();
    fs::write(profile.path().join("kept"), "before").unwrap();
    assert!(close(profile.path(), Duration::from_millis(100)));
    let refused = [
        fs::write(nested.join("after"), "x").err(),
        fs::rename(profile.path().join("kept"), profile.path().join("moved")).err(),
        fs::remove_file(profile.path().join("kept")).err(),
        fs::create_dir_all(profile.path().join("new")).err(),
        fs::create(profile.path().join("created")).err(),
        fs::open(
            std::fs::OpenOptions::new().append(true).create(true),
            profile.path().join("appended"),
        )
        .err(),
        fs::remove_dir_all(&nested).err(),
    ];
    for problem in refused {
        assert!(problem.as_ref().is_some_and(is_fenced), "{problem:?}");
    }
    assert_eq!(
        std::fs::read_to_string(profile.path().join("kept")).unwrap(),
        "before"
    );
    assert!(nested.exists());
    fs::write(elsewhere.path().join("free"), "x").unwrap();
    assert!(is_closed(profile.path()));
    assert!(!is_closed(elsewhere.path()));
}

#[test]
fn every_spelling_of_a_root_shares_one_fence() {
    let profile = tempfile::tempdir().unwrap();
    let real = profile.path().canonicalize().unwrap();
    let a = claim(profile.path());
    let b = claim(&real);
    assert!(Arc::ptr_eq(&a, &b));
    assert!(covering(&real.join("x")).is_some_and(|f| Arc::ptr_eq(&f, &a)));
}

#[test]
fn closing_rejects_new_writes_at_once_and_a_timed_out_close_stays_closed() {
    let profile = tempfile::tempdir().unwrap();
    let fence = claim(profile.path());
    let (inside, entered) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let writer = {
        let path = profile.path().join("slow");
        std::thread::spawn(move || {
            commit_at(&path, || {
                inside.send(()).unwrap();
                held.recv().unwrap();
                std::fs::write(&path, "in flight")
            })
        })
    };
    entered.recv().unwrap();
    let started = Instant::now();
    assert!(
        !fence.close(Duration::from_millis(50)),
        "a write was still in flight"
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    let late = fs::write(profile.path().join("late"), "x");
    assert!(late.as_ref().is_err_and(is_fenced), "{late:?}");
    release.send(()).unwrap();
    writer.join().unwrap().unwrap();
    assert!(fence.is_closed());
    assert!(fence.close(Duration::from_millis(50)));
    assert!(!profile.path().join("late").exists());
}
