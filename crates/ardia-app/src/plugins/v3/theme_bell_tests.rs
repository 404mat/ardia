use std::cell::Cell;
use std::ops::ControlFlow;
use std::rc::Rc;
use std::time::Duration;

use super::{ThemeBell, watch_theme};

fn counting_watch(
    cx: &mut gpui::TestAppContext,
    stop_after: Option<usize>,
) -> (&'static ThemeBell, Rc<Cell<usize>>) {
    let bell: &'static ThemeBell = Box::leak(Box::new(ThemeBell::new()));
    let pushes = Rc::new(Cell::new(0));
    cx.update({
        let pushes = Rc::clone(&pushes);
        move |cx| {
            watch_theme(cx, bell, move |_| {
                pushes.set(pushes.get() + 1);
                if stop_after.is_some_and(|limit| pushes.get() >= limit) {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            })
        }
    });
    cx.run_until_parked();
    (bell, pushes)
}

fn no_timer_armed(cx: &gpui::TestAppContext) -> bool {
    !cx.executor()
        .dispatcher()
        .as_test()
        .unwrap()
        .advance_clock_to_next_timer()
}

#[gpui::test]
fn an_idle_theme_watch_pushes_once_at_start_then_never_wakes(cx: &mut gpui::TestAppContext) {
    let (_bell, pushes) = counting_watch(cx, None);
    assert_eq!(pushes.get(), 1, "the first theme goes out without a ring");

    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(
        pushes.get(),
        1,
        "an idle theme watch woke the browser process"
    );
    assert!(
        no_timer_armed(cx),
        "an idle theme watch keeps a timer armed"
    );
}

#[gpui::test]
fn rings_coalesce_into_one_push(cx: &mut gpui::TestAppContext) {
    let (bell, pushes) = counting_watch(cx, None);

    bell.ring();
    bell.ring();
    bell.ring();
    cx.run_until_parked();
    assert_eq!(pushes.get(), 2, "rings before the watch runs push once");

    bell.ring();
    cx.run_until_parked();
    assert_eq!(pushes.get(), 3, "every later ring pushes the theme");
    assert!(no_timer_armed(cx));
}

#[test]
fn a_ring_from_a_store_thread_wakes_the_waiting_watch() {
    let bell: &'static ThemeBell = Box::leak(Box::new(ThemeBell::new()));
    futures::executor::block_on(bell.rung());
    let ringer = std::thread::spawn(move || bell.ring());
    futures::executor::block_on(bell.rung());
    ringer.join().unwrap();
}

#[gpui::test]
fn a_watch_that_breaks_ignores_later_rings(cx: &mut gpui::TestAppContext) {
    let (bell, pushes) = counting_watch(cx, Some(2));
    bell.ring();
    cx.run_until_parked();
    assert_eq!(pushes.get(), 2);

    bell.ring();
    cx.run_until_parked();
    assert_eq!(pushes.get(), 2, "a stopped theme watch pushed again");
}
