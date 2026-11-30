use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    static STEPPED: Cell<Option<(Instant, Duration)>> = const { Cell::new(None) };
}

pub fn now() -> Instant {
    STEPPED.with(|stepped| {
        stepped
            .get()
            .map_or_else(Instant::now, |(base, ahead)| base + ahead)
    })
}

pub fn since(at: Instant) -> Duration {
    now().saturating_duration_since(at)
}

pub fn step_by_hand() {
    STEPPED.with(|stepped| stepped.set(Some((Instant::now(), Duration::ZERO))));
}

pub fn advance(by: Duration) {
    STEPPED.with(|stepped| {
        if let Some((base, ahead)) = stepped.get() {
            stepped.set(Some((base, ahead + by)));
        }
    });
}

pub fn run_freely() {
    STEPPED.with(|stepped| stepped.set(None));
}

pub fn stepped() -> bool {
    STEPPED.with(|stepped| stepped.get().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stepped_clock_moves_only_when_advanced() {
        step_by_hand();
        let start = now();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(now(), start);
        advance(Duration::from_millis(16));
        assert_eq!(since(start), Duration::from_millis(16));
        run_freely();
        assert!(!stepped());
    }

    #[test]
    fn sidebar_motion_reads_the_motion_clock_so_tests_can_step_it() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for file in [
            "sidebar/drag.rs",
            "sidebar/drag_motion.rs",
            "sidebar/list_motion.rs",
            "sidebar/pager.rs",
            "swipe_pager.rs",
            "onboarding/section_pager.rs",
            "sidebar/group_list/motion.rs",
            "content/pane_drag.rs",
        ] {
            let text = std::fs::read_to_string(src.join(file)).expect("the motion source");
            let product = text.split("\n#[cfg(test)]\n").next().unwrap_or_default();
            assert!(
                !product.contains("Instant::now()"),
                "{file} reads the wall clock; use motion_clock::now() so a film that steps the clock sees the same time"
            );
        }
        let strip = std::fs::read_to_string(src.join("sidebar/tab_strip.rs")).expect("the strip");
        let start = strip
            .find("pub fn strip_peek(")
            .expect("the strip's slide-in");
        let slide_in = &strip[start..];
        let slide_in = &slide_in[..slide_in.find("\n}\n").unwrap_or(slide_in.len())];
        assert!(
            !slide_in.contains("Instant::now()"),
            "strip_peek reads the wall clock; use motion_clock::now() so a test that steps the clock sees the same time"
        );
    }
}
