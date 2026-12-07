use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext, Bounds, Entity, IntoElement, Modifiers, Pixels, TestAppContext,
    VisualTestContext, div,
};

use super::model::{
    AppReport, InspectorAction, InspectorSource, PluginReport, ProcessRow, Stream, TailLine,
    ViewTimingRow, install_source,
};
use super::view::PluginInspectorView;
use crate::chrome_slots::{self, Composition, Contribution, SlotContext, SlotHandle, SlotId};

#[derive(Default)]
struct Fake {
    actions: RefCell<Vec<InspectorAction>>,
    paused: RefCell<bool>,
    unpaused: RefCell<Vec<String>>,
    stamps: std::cell::Cell<u64>,
}

impl Fake {
    fn stamp(&self) -> u64 {
        self.stamps.set(self.stamps.get() + 1);
        self.stamps.get()
    }
}

impl InspectorSource for Fake {
    fn report(&self, _cx: &App) -> AppReport {
        AppReport {
            safe_mode: self
                .paused
                .borrow()
                .then(|| "Every plugin is paused.".to_owned()),
            unpaused: self.unpaused.borrow().clone(),
            plugins: vec![PluginReport {
                id: "a".into(),
                owner: "plugin:a".into(),
                name: "Alpha".into(),
                version: "1.0.0".into(),
                running: true,
                runtime: 7,
                processes: vec![ProcessRow {
                    id: 4,
                    pid: 4242,
                    argv: vec!["opencode".into(), "run".into()],
                    cpu_percent: Some(12.5),
                    rss_bytes: Some(32 * 1024 * 1024),
                    tail: vec![
                        TailLine {
                            stream: Stream::Stdout,
                            text: "ready".into(),
                        },
                        TailLine {
                            stream: Stream::Stderr,
                            text: "warned".into(),
                        },
                    ],
                }],
                console: vec![ardia_shell::ConsoleLine {
                    at_ms: 1,
                    level: ardia_shell::ConsoleLevel::Warn,
                    message: "careful".into(),
                }],
                views: vec![ViewTimingRow {
                    view: "src/panel.tsx".into(),
                    renders: 3,
                    last_ms: 0.4,
                    average_ms: 0.5,
                    peak_ms: 0.9,
                }],
                last_reload_ms: Some(12.0),
                ..PluginReport::default()
            }],
        }
    }

    fn request_safe_mode(&self, on: bool, cx: &mut App) -> Option<u64> {
        let action = if on {
            InspectorAction::EnterSafeMode
        } else {
            InspectorAction::ExitSafeMode
        };
        self.act(action, cx);
        Some(self.stamp())
    }

    fn act(&self, action: InspectorAction, _cx: &mut App) {
        if action == InspectorAction::ExitSafeMode {
            *self.paused.borrow_mut() = false;
        }
        if action == InspectorAction::RetryPause {
            self.unpaused.borrow_mut().clear();
        }
        self.actions.borrow_mut().push(action);
    }
}

fn badge(_: &SlotContext<'_>, inner: Option<AnyElement>) -> AnyElement {
    inner.unwrap_or_else(|| div().into_any_element())
}

fn open(
    cx: &mut TestAppContext,
) -> (
    Rc<Fake>,
    Entity<PluginInspectorView>,
    VisualTestContext,
    SlotHandle,
) {
    let fake = Rc::new(Fake::default());
    let handle = cx.update(|cx| {
        install_source(fake.clone(), cx);
        chrome_slots::register(
            Contribution::new(
                "plugin:a",
                SlotId::ContentOverlay,
                Composition::Append,
                badge,
            ),
            cx,
        )
    });
    let (view, visual) = cx.add_window_view(|_, cx| PluginInspectorView::new(cx));
    let visual = visual.clone();
    visual.run_until_parked();
    (fake, view, visual, handle)
}

fn bounds(visual: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    visual.debug_bounds(selector).expect(selector)
}

fn click(visual: &mut VisualTestContext, selector: &str) {
    let at = bounds(visual, selector).center();
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn the_inspector_lists_processes_slots_console_and_timings_per_plugin(cx: &mut TestAppContext) {
    let (_fake, view, mut visual, handle) = open(cx);
    let id = handle.id();
    view.read_with(&visual, |view, _| {
        let section = view.snapshot().plugin("a").expect("the plugin is listed");
        assert_eq!(section.report.processes[0].pid, 4242);
        assert_eq!(section.slots.len(), 1);
        assert_eq!(section.slots[0].contribution, id);
        assert_eq!(section.slots[0].place.as_ref(), "content.overlay");
    });
    bounds(&mut visual, "inspector-kill:a:7:4");
    bounds(&mut visual, &format!("inspector-slot:{id}"));
    bounds(&mut visual, "inspector-reload:a");
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn muting_one_slot_hides_only_that_contribution_and_unmuting_brings_it_back(
    cx: &mut TestAppContext,
) {
    let (_fake, view, mut visual, handle) = open(cx);
    let id = handle.id();
    assert!(cx.read(|_| chrome_slots::contributed(SlotId::ContentOverlay)));
    click(&mut visual, &format!("inspector-mute:{id}"));
    assert!(cx.read(|cx| chrome_slots::contribution_muted(id, cx)));
    assert!(!cx.read(|_| chrome_slots::contributed(SlotId::ContentOverlay)));
    view.read_with(&visual, |view, _| {
        assert!(view.snapshot().plugin("a").unwrap().slots[0].muted);
    });
    click(&mut visual, &format!("inspector-mute:{id}"));
    assert!(!cx.read(|cx| chrome_slots::contribution_muted(id, cx)));
    assert!(cx.read(|_| chrome_slots::contributed(SlotId::ContentOverlay)));
    cx.update(|cx| assert!(handle.dispose(cx)));
    assert!(!cx.read(|cx| chrome_slots::contribution_muted(id, cx)));
}

#[gpui::test]
fn hovering_a_slot_row_highlights_its_live_chrome_and_leaving_clears_it(cx: &mut TestAppContext) {
    let (_fake, _view, mut visual, handle) = open(cx);
    let id = handle.id();
    let row = bounds(&mut visual, &format!("inspector-slot:{id}"));
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(cx.read(|_| chrome_slots::highlighted()), Some(id));
    let away = gpui::point(row.center().x, row.bottom() + gpui::px(200.0));
    visual.simulate_mouse_move(away, None, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(cx.read(|_| chrome_slots::highlighted()), None);
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn reload_kill_and_disable_reach_the_plugin_manager(cx: &mut TestAppContext) {
    let (fake, _view, mut visual, handle) = open(cx);
    click(&mut visual, "inspector-reload:a");
    click(&mut visual, "inspector-kill:a:7:4");
    click(&mut visual, "inspector-disable:a");
    assert_eq!(
        *fake.actions.borrow(),
        vec![
            InspectorAction::Reload("a".into()),
            InspectorAction::Kill {
                plugin: "a".into(),
                runtime: 7,
                process: 4,
            },
            InspectorAction::Disable("a".into()),
        ]
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn safe_mode_from_the_inspector_latches_chrome_and_the_banner_offers_a_way_out(
    cx: &mut TestAppContext,
) {
    let (fake, view, mut visual, handle) = open(cx);
    click(&mut visual, "inspector-enter-safe-mode");
    assert!(cx.read(chrome_slots::is_latched));
    assert!(!cx.read(|_| chrome_slots::contributed(SlotId::ContentOverlay)));
    *fake.paused.borrow_mut() = true;
    view.update(&mut visual, |view, cx| view.refresh(cx));
    visual.run_until_parked();
    bounds(&mut visual, "inspector-safe-mode-banner");
    click(&mut visual, "inspector-exit-safe-mode");
    assert!(!cx.read(chrome_slots::is_latched));
    assert!(cx.read(|_| chrome_slots::contributed(SlotId::ContentOverlay)));
    assert_eq!(
        *fake.actions.borrow(),
        Vec::<InspectorAction>::new(),
        "the chrome latch hands Safe Mode to the manager through its own observer"
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn exiting_from_the_banner_before_chrome_latched_ignores_the_older_enter_acknowledgement(
    cx: &mut TestAppContext,
) {
    let (fake, view, mut visual, handle) = open(cx);
    let queued_enter = fake.stamp();
    *fake.paused.borrow_mut() = true;
    view.update(&mut visual, |view, cx| view.refresh(cx));
    visual.run_until_parked();
    assert!(
        !cx.read(chrome_slots::is_latched),
        "chrome hasn't latched yet"
    );
    click(&mut visual, "inspector-exit-safe-mode");
    assert_eq!(
        *fake.actions.borrow(),
        vec![InspectorAction::ExitSafeMode],
        "with nothing latched the exit goes to the manager"
    );
    let exit = fake.stamps.get();
    assert!(queued_enter < exit);
    assert_eq!(cx.read(chrome_slots::latest_safe_mode_request), exit);
    assert!(
        !cx.update(|cx| chrome_slots::acknowledge_safe_mode(true, queued_enter, cx)),
        "the Enter acknowledgement queued before the click is stale"
    );
    assert!(!cx.read(chrome_slots::is_latched));
    assert!(cx.read(|_| chrome_slots::contributed(SlotId::ContentOverlay)));
    assert!(!cx.update(|cx| chrome_slots::acknowledge_safe_mode(false, exit, cx)));
    assert!(!cx.read(chrome_slots::is_latched));
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn the_inspector_window_closes_without_leaving_a_highlight_behind(cx: &mut TestAppContext) {
    let handle = cx.update(|cx| {
        install_source(Rc::new(Fake::default()), cx);
        chrome_slots::register(
            Contribution::new(
                "plugin:a",
                SlotId::ContentOverlay,
                Composition::Append,
                badge,
            ),
            cx,
        )
    });
    let id = handle.id();
    let view = cx.update(|cx| cx.new(PluginInspectorView::new));
    view.update(cx, |view, cx| view.hover(Some(id), cx));
    assert_eq!(cx.read(|_| chrome_slots::highlighted()), Some(id));
    drop(view);
    cx.update(|_| {});
    cx.run_until_parked();
    assert_eq!(cx.read(|_| chrome_slots::highlighted()), None);
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn a_safe_mode_that_left_extensions_running_warns_and_offers_a_retry(cx: &mut TestAppContext) {
    let (fake, view, mut visual, handle) = open(cx);
    *fake.paused.borrow_mut() = true;
    view.update(&mut visual, |view, cx| view.refresh(cx));
    visual.run_until_parked();
    bounds(&mut visual, "inspector-safe-mode-banner");
    assert!(
        visual.debug_bounds("inspector-unpaused-warning").is_none(),
        "a clean pause shows no warning"
    );

    *fake.unpaused.borrow_mut() = vec!["companion in Default: busy".into()];
    view.update(&mut visual, |view, cx| view.refresh(cx));
    visual.run_until_parked();
    let warning = view.read_with(&visual, |view, _| view.snapshot().unpaused_warning());
    assert!(
        warning
            .as_deref()
            .is_some_and(|text| text.contains("companion in Default: busy")),
        "{warning:?}"
    );
    bounds(&mut visual, "inspector-unpaused-warning");
    click(&mut visual, "inspector-retry-pause");
    assert_eq!(*fake.actions.borrow(), vec![InspectorAction::RetryPause]);
    assert!(
        visual.debug_bounds("inspector-unpaused-warning").is_none(),
        "the warning clears once the retry pauses everything"
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
}
