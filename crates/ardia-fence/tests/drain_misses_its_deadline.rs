use std::time::{Duration, Instant};

#[test]
fn a_writer_that_misses_the_deadline_is_named_and_the_drain_returns_on_time() {
    let _stuck = ardia_fence::register("stuck", ardia_fence::Phase::Services, |_| {
        std::thread::sleep(Duration::from_secs(30));
        true
    });
    let _late = ardia_fence::register("late", ardia_fence::Phase::Services, |deadline| {
        std::thread::sleep(
            deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(100),
        );
        true
    });
    let _refused = ardia_fence::register("refused", ardia_fence::Phase::Services, |_| false);
    let _quick = ardia_fence::register("quick", ardia_fence::Phase::Services, |_| true);
    let _telemetry = ardia_fence::register("telemetry", ardia_fence::Phase::Telemetry, |_| {
        panic!("the last writers run only after a full drain")
    });
    let started = Instant::now();
    let drained = ardia_fence::drain(started + Duration::from_millis(300));
    assert!(
        started.elapsed() < Duration::from_millis(600),
        "{:?}",
        started.elapsed()
    );
    let mut missed = drained.missed.clone();
    missed.sort_unstable();
    assert_eq!(missed, ["late", "refused", "stuck", "telemetry"]);
    assert!(!drained.complete());
    assert_eq!(ardia_fence::writes(), ardia_fence::Writes::Closed);
}
