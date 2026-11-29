use std::time::{Duration, Instant};

#[test]
#[should_panic(expected = "reached the disk while the profile's writes are Closed")]
fn in_strict_mode_a_write_after_the_drain_panics_with_what_it_was() {
    ardia_fence::set_strict(true);
    let dir = tempfile::tempdir().unwrap();
    assert!(ardia_fence::drain(Instant::now() + Duration::from_millis(100)).complete());
    let _ = ardia_fence::fs::write(dir.path().join("late"), "x");
}
