use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, TestAppContext};

use super::*;
use crate::keybindings::plugins::{
    LIVE_CONTEXTS, PluginBinding, PluginKeymapRegistry, dispatch_live, fire_pending,
    set_command_sink,
};

fn stamping(cx: &mut App) -> (Rc<Cell<u64>>, Rc<RefCell<Vec<bool>>>) {
    let next = Rc::new(Cell::new(0u64));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let counter = Rc::clone(&next);
    let log = Rc::clone(&asked);
    observe_safe_mode(
        Rc::new(move |on, _: &mut App| {
            log.borrow_mut().push(on);
            counter.set(counter.get() + 1);
            Some(counter.get())
        }),
        cx,
    );
    (next, asked)
}

#[gpui::test]
fn a_delayed_exit_acknowledgement_never_clears_a_newer_safe_mode(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let (_, asked) = stamping(cx);
        assert!(enter_safe_mode(cx));
        assert!(exit_safe_mode(cx));
        let old_exit = latest_safe_mode_request(cx);
        assert!(enter_safe_mode(cx), "the user presses the chord again");
        let new_enter = latest_safe_mode_request(cx);
        assert!(new_enter > old_exit);
        assert_eq!(*asked.borrow(), vec![true, false, true]);

        assert!(!acknowledge_safe_mode(false, old_exit, cx));
        assert!(is_latched(cx), "the stale Exit is ignored");
        assert!(!acknowledge_safe_mode(true, new_enter, cx));
        assert!(is_latched(cx));
        assert_eq!(
            *asked.borrow(),
            vec![true, false, true],
            "an acknowledgement never asks the manager for anything"
        );

        assert!(acknowledge_safe_mode(false, new_enter + 1, cx));
        assert!(!is_latched(cx), "a newer manager change still applies");
        assert!(!acknowledge_safe_mode(true, new_enter, cx));
        assert!(!is_latched(cx));
        assert!(acknowledge_safe_mode(true, new_enter + 2, cx));
        assert!(is_latched(cx));
        assert_eq!(asked.borrow().len(), 3);
        assert!(exit_safe_mode(cx));
    });
}

#[gpui::test]
fn an_armed_chord_timer_never_fires_once_safe_mode_latches(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let fired = Rc::new(RefCell::new(Vec::<String>::new()));
        let log = Rc::clone(&fired);
        set_command_sink(
            Some(Rc::new(move |_: &str, command: &str, _: &mut App| {
                log.borrow_mut().push(command.to_owned());
            })),
            cx,
        );
        let short = PluginBinding::new("plugin:p", "p.short", "cmd-alt-g").unwrap();
        let long = PluginBinding::new("plugin:p", "p.long", "cmd-alt-g x").unwrap();
        let stroke = short.keys[0].clone();
        let registry = cx.default_global::<PluginKeymapRegistry>();
        let _short = registry.register(short).unwrap();
        let _long = registry.register(long).unwrap();
        let later = Instant::now() + Duration::from_secs(30);

        assert!(dispatch_live(stroke.clone(), Instant::now(), cx));
        assert!(!cx.global::<PluginKeymapRegistry>().pending().is_empty());
        assert!(
            fire_pending(None, later, None, cx),
            "the timer runs normally"
        );
        assert_eq!(*fired.borrow(), vec!["p.short".to_owned()]);

        assert!(dispatch_live(stroke.clone(), Instant::now(), cx));
        assert!(enter_safe_mode(cx));
        assert!(
            cx.global::<PluginKeymapRegistry>().pending().is_empty(),
            "latching cancels the armed prefix"
        );
        assert!(!fire_pending(None, later, None, cx));

        cx.global_mut::<PluginKeymapRegistry>()
            .feed(stroke, LIVE_CONTEXTS, Instant::now());
        assert!(!cx.global::<PluginKeymapRegistry>().pending().is_empty());
        assert!(
            !fire_pending(None, later, None, cx),
            "the timer checks the latch itself"
        );
        assert!(cx.global::<PluginKeymapRegistry>().pending().is_empty());
        assert_eq!(fired.borrow().len(), 1);
        assert!(exit_safe_mode(cx));
    });
}
