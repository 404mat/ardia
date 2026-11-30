use std::time::Duration;

use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseExitEvent, MouseUpEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext, point,
};

use super::support::{Browser, hover_the_edge, reveal_strip, row_of, strip_tab_of};
use crate::scale::px;
use crate::sidebar::motion_clock;

const FRAME: Duration = Duration::from_micros(16_667);

#[derive(Clone, Copy, Debug)]
struct Config {
    right: bool,
    arc: bool,
    zero_frame: bool,
}

const LEFT: Config = Config {
    right: false,
    arc: false,
    zero_frame: false,
};
const RIGHT_ARC: Config = Config {
    right: true,
    arc: true,
    zero_frame: false,
};
const ZERO_FRAME: Config = Config {
    right: false,
    arc: false,
    zero_frame: true,
};

fn apply(browser: &Browser, cx: &mut TestAppContext, config: Config) {
    let mut patch = SettingsPatch::new();
    if config.right {
        patch = patch.set("sidebarSide", "right");
    }
    if config.arc {
        patch = patch.set("addressBar", "sidebar");
    }
    if config.zero_frame {
        patch = patch.set("borderlessMode", true);
    }
    browser.settings(cx, patch);
}

fn two_tabs(browser: &Browser, cx: &mut TestAppContext) -> (TabId, TabId) {
    let source = browser.active();
    let other = browser.new_tab(cx, "https://second.example");
    browser.act(
        cx,
        Action::ActivateTab {
            tab: source.clone(),
        },
    );
    (source, other)
}

fn open_peek(browser: &Browser, cx: &mut TestAppContext, source: &TabId) {
    browser.act(
        cx,
        Action::OpenPeek {
            window: browser.window.clone(),
            url: "https://peek.example/page".into(),
            source: Some(source.clone()),
        },
    );
    browser.open_peek_fully(cx);
}

fn peek_stays_open(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .state()
        .shown_peek(browser.window.as_str())
        .is_some()
        && browser.view(cx, |view| view.peek_motion.motion().phase())
            == crate::content::peek_motion::PeekPhase::Open
}

fn sidebar_over_a_peek(cx: &mut TestAppContext, config: Config) {
    let browser = Browser::open(cx);
    apply(&browser, cx, config);
    let (source, other) = two_tabs(&browser, cx);
    browser.hide_sidebar(cx);
    open_peek(&browser, cx, &source);
    hover_the_edge(&browser, cx);
    browser
        .handle
        .update(cx, |view, _, _| view.peek.snap(1.0))
        .expect("open");
    browser.redraw(cx);
    let sidebar = browser
        .bounds(cx, "peek-sidebar")
        .expect("the hidden sidebar slid in");
    let overlay = browser.bounds(cx, "peek-overlay").expect("the peek");
    let row = browser
        .bounds(cx, row_of(&other))
        .expect("the other tab's row")
        .center();
    assert!(sidebar.contains(&row));
    assert!(
        overlay.contains(&row),
        "{config:?}: the scene needs the row inside the peek's area"
    );
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(row, None, Modifiers::none());
    visual.run_until_parked();
    assert!(
        browser.view(cx, |view| view.ui.peek_hover),
        "{config:?}: the peek covered the sidebar the pointer was on"
    );
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(row, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        browser.active(),
        other,
        "{config:?}: the click on the row landed on the peek"
    );
}

#[gpui::test]
fn the_slid_in_sidebar_takes_the_pointer_over_an_open_peek(cx: &mut TestAppContext) {
    sidebar_over_a_peek(cx, LEFT);
}

#[gpui::test]
fn the_slid_in_sidebar_on_the_right_with_the_arc_layout_takes_the_pointer_over_an_open_peek(
    cx: &mut TestAppContext,
) {
    sidebar_over_a_peek(cx, RIGHT_ARC);
}

#[gpui::test]
fn the_slid_in_sidebar_with_no_page_frame_takes_the_pointer_over_an_open_peek(
    cx: &mut TestAppContext,
) {
    sidebar_over_a_peek(cx, ZERO_FRAME);
}

struct SteppedClock;

impl SteppedClock {
    fn start() -> SteppedClock {
        motion_clock::step_by_hand();
        SteppedClock
    }
}

impl Drop for SteppedClock {
    fn drop(&mut self) {
        motion_clock::run_freely();
    }
}

struct StripScene {
    browser: Browser,
    source: TabId,
    other: TabId,
    _clock: SteppedClock,
}

fn hidden_top_tabs(cx: &mut TestAppContext, config: Config, with_peek: bool) -> StripScene {
    let clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout: TabLayout::Top,
        },
    );
    apply(&browser, cx, config);
    let (source, other) = two_tabs(&browser, cx);
    browser.hide_sidebar(cx);
    assert!(browser.bounds(cx, "tab-strip").is_none(), "the tabs hid");
    if with_peek {
        open_peek(&browser, cx, &source);
    }
    reveal_strip(&browser, cx);
    let rest = px(crate::sidebar::tab_strip::PEEK_TOP);
    let mut frames = 0;
    while browser
        .bounds(cx, "strip-peek")
        .is_none_or(|strip| strip.origin.y != rest)
    {
        assert!(frames < 30, "{config:?}: the tabs never slid in");
        motion_clock::advance(FRAME);
        browser.redraw(cx);
        frames += 1;
    }
    StripScene {
        browser,
        source,
        other,
        _clock: clock,
    }
}

fn bare_strip_point(scene: &StripScene, cx: &mut TestAppContext) -> Point<Pixels> {
    let browser = &scene.browser;
    let strip = browser.bounds(cx, "strip-peek").expect("the tabs slid in");
    let last_chip = [&scene.source, &scene.other]
        .into_iter()
        .filter_map(|tab| browser.bounds(cx, strip_tab_of(tab)))
        .map(|chip| chip.origin.x + chip.size.width)
        .max()
        .expect("the chips");
    let content_end = browser
        .bounds(cx, "strip-new-tab")
        .map_or(last_chip, |button| {
            last_chip.max(button.origin.x + button.size.width)
        });
    let strip_end = strip.origin.x + strip.size.width - px(64.);
    assert!(
        strip_end - content_end > px(32.),
        "the strip needs bare room after its tabs"
    );
    let between = point((content_end + strip_end) / 2., strip.center().y);
    let toolbar = browser.bounds(cx, "toolbar").expect("the toolbar");
    assert!(
        toolbar.contains(&between),
        "the scene needs the bare strip over the toolbar"
    );
    between
}

fn strip_padding_points(scene: &StripScene, cx: &mut TestAppContext) -> Vec<Point<Pixels>> {
    let strip = scene
        .browser
        .bounds(cx, "strip-peek")
        .expect("the tabs slid in");
    let toolbar = scene.browser.bounds(cx, "toolbar").expect("the toolbar");
    let inside = px(2.);
    let points = vec![
        point(
            toolbar.origin.x.max(strip.origin.x) + inside,
            strip.center().y,
        ),
        point(
            strip.center().x,
            (strip.origin.y + strip.size.height).min(toolbar.origin.y + toolbar.size.height)
                - inside,
        ),
    ];
    for at in &points {
        assert!(strip.contains(at) && toolbar.contains(at), "{at:?}");
    }
    points
}

fn bare_strip_points(scene: &StripScene, cx: &mut TestAppContext) -> Vec<Point<Pixels>> {
    let mut points = strip_padding_points(scene, cx);
    points.push(bare_strip_point(scene, cx));
    points
}

fn press(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>, click_count: usize) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count,
    });
    visual.run_until_parked();
}

fn click_the_strip_tab(scene: &StripScene, cx: &mut TestAppContext) {
    let chip = scene
        .browser
        .bounds(cx, strip_tab_of(&scene.other))
        .expect("the other tab's chip")
        .center();
    let card = scene
        .browser
        .bounds(cx, "content-card")
        .expect("the page card");
    assert!(
        card.contains(&chip),
        "the scene needs the chip over the page card"
    );
    press(&scene.browser, cx, chip, 1);
}

fn strip_chip_reaches_its_tab(cx: &mut TestAppContext, config: Config, with_peek: bool) {
    let scene = hidden_top_tabs(cx, config, with_peek);
    crate::sidebar::header::system::take();
    click_the_strip_tab(&scene, cx);
    assert_eq!(
        scene.browser.active(),
        scene.other,
        "{config:?}: the page or the peek covered the slid-in tabs"
    );
    assert_eq!(
        crate::sidebar::header::system::take(),
        (0, 0),
        "{config:?}: a press on a chip also moved the window"
    );
}

#[gpui::test]
fn a_click_on_the_slid_in_tab_strip_reaches_its_tab(cx: &mut TestAppContext) {
    strip_chip_reaches_its_tab(cx, LEFT, false);
}

#[gpui::test]
fn a_click_on_the_slid_in_tab_strip_over_an_open_peek_reaches_its_tab(cx: &mut TestAppContext) {
    strip_chip_reaches_its_tab(cx, LEFT, true);
}

#[gpui::test]
fn a_click_on_the_slid_in_tab_strip_over_an_open_peek_with_no_page_frame_reaches_its_tab(
    cx: &mut TestAppContext,
) {
    strip_chip_reaches_its_tab(cx, ZERO_FRAME, true);
}

fn bare_strip_moves_the_window(cx: &mut TestAppContext, config: Config, with_peek: bool) {
    let scene = hidden_top_tabs(cx, config, with_peek);
    crate::sidebar::header::system::take();
    for at in bare_strip_points(&scene, cx) {
        press(&scene.browser, cx, at, 1);
        assert_eq!(
            crate::sidebar::header::system::take(),
            (1, 0),
            "{config:?}: a press at {at:?} on the bare strip moves the window once, from the strip"
        );
        press(&scene.browser, cx, at, 2);
        assert_eq!(
            crate::sidebar::header::system::take(),
            (0, 1),
            "{config:?}: a double-click at {at:?} on the bare strip runs the title-bar action once"
        );
        if with_peek {
            assert!(
                peek_stays_open(&scene.browser, cx),
                "{config:?}: the press at {at:?} went through the strip to the peek's scrim"
            );
        }
    }
}

#[gpui::test]
fn a_press_on_the_bare_slid_in_strip_moves_the_window(cx: &mut TestAppContext) {
    bare_strip_moves_the_window(cx, LEFT, false);
}

#[gpui::test]
fn a_press_on_the_bare_slid_in_strip_with_no_page_frame_moves_the_window(cx: &mut TestAppContext) {
    bare_strip_moves_the_window(cx, ZERO_FRAME, false);
}

#[gpui::test]
fn a_press_on_the_bare_slid_in_strip_over_a_peek_moves_the_window_and_keeps_the_peek(
    cx: &mut TestAppContext,
) {
    bare_strip_moves_the_window(cx, LEFT, true);
}

#[gpui::test]
fn a_press_on_the_bare_slid_in_strip_over_a_peek_with_no_page_frame_moves_the_window(
    cx: &mut TestAppContext,
) {
    bare_strip_moves_the_window(cx, ZERO_FRAME, true);
}

fn bare_strip_swipe_switches_no_tab(cx: &mut TestAppContext, config: Config) {
    let scene = hidden_top_tabs(cx, config, false);
    scene.browser.act(
        cx,
        Action::ActivateTab {
            tab: scene.other.clone(),
        },
    );
    scene.browser.redraw(cx);
    let at = bare_strip_point(&scene, cx);
    let mut visual = VisualTestContext::from_window(scene.browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Moved] {
        visual.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(20.), px(0.))),
            touch_phase: phase,
            ..ScrollEvent::default()
        });
    }
    visual.run_until_parked();
    assert_eq!(
        scene.browser.active(),
        scene.other,
        "{config:?}: the swipe went through the strip to the toolbar"
    );
}

#[gpui::test]
fn a_swipe_over_the_bare_slid_in_strip_switches_no_tab(cx: &mut TestAppContext) {
    bare_strip_swipe_switches_no_tab(cx, LEFT);
}

#[gpui::test]
fn a_swipe_over_the_bare_slid_in_strip_with_no_page_frame_switches_no_tab(cx: &mut TestAppContext) {
    bare_strip_swipe_switches_no_tab(cx, ZERO_FRAME);
}

fn drop_file_at(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>, name: &str) {
    let dir = std::env::temp_dir().join(format!("ardia-ui-strip-drop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch dir");
    let file = std::fs::canonicalize(&dir).expect("the dir").join(name);
    std::fs::write(&file, b"<!doctype html><title>dropped</title>").expect("a file");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(gpui::FileDropEvent::Entered {
        position: at,
        paths: gpui::ExternalPaths([file].into_iter().collect()),
    });
    visual.simulate_event(gpui::FileDropEvent::Pending { position: at });
    visual.simulate_event(gpui::FileDropEvent::Submit { position: at });
    visual.run_until_parked();
}

fn a_file_dropped_on_the_strip_edge_opens(cx: &mut TestAppContext, top: bool) {
    let scene = hidden_top_tabs(cx, LEFT, false);
    let strip = scene
        .browser
        .bounds(cx, "strip-peek")
        .expect("the tabs slid in");
    let body = scene
        .browser
        .bounds(cx, "tab-strip")
        .expect("the strip's body");
    let at = if top {
        point(strip.center().x, strip.origin.y + px(1.))
    } else {
        point(
            strip.center().x,
            strip.origin.y + strip.size.height - px(1.),
        )
    };
    assert!(
        strip.contains(&at) && !body.contains(&at),
        "the scene needs the drop on the panel's sliver outside the strip's body"
    );
    let before = scene.browser.tab_count();
    drop_file_at(
        &scene.browser,
        cx,
        at,
        if top { "top.html" } else { "bottom.html" },
    );
    assert_eq!(
        scene.browser.tab_count(),
        before + 1,
        "a file dropped on the strip's {} sliver was lost",
        if top { "top" } else { "bottom" }
    );
}

#[gpui::test]
fn a_file_dropped_on_the_top_sliver_of_the_slid_in_strip_opens(cx: &mut TestAppContext) {
    a_file_dropped_on_the_strip_edge_opens(cx, true);
}

#[gpui::test]
fn a_file_dropped_on_the_bottom_sliver_of_the_slid_in_strip_opens(cx: &mut TestAppContext) {
    a_file_dropped_on_the_strip_edge_opens(cx, false);
}

fn strip_out_after(scene: &StripScene, cx: &mut TestAppContext, frames: usize) -> bool {
    for _ in 0..frames {
        motion_clock::advance(FRAME);
        scene.browser.redraw(cx);
    }
    scene.browser.bounds(cx, "strip-peek").is_some()
}

const SETTLED: usize = 40;

fn onto_a_chip(scene: &StripScene, cx: &mut TestAppContext) -> VisualTestContext {
    let chip = scene
        .browser
        .bounds(cx, strip_tab_of(&scene.other))
        .expect("the other tab's chip")
        .center();
    let mut visual = VisualTestContext::from_window(scene.browser.handle.into(), cx);
    visual.simulate_mouse_move(chip, None, Modifiers::none());
    visual.run_until_parked();
    visual
}

#[gpui::test]
fn the_slid_in_strip_stays_while_the_pointer_rests_at_the_top_edge(cx: &mut TestAppContext) {
    let scene = hidden_top_tabs(cx, LEFT, false);
    assert!(strip_out_after(&scene, cx, SETTLED));
}

#[gpui::test]
fn the_slid_in_strip_leaves_when_the_pointer_moves_down_to_the_page(cx: &mut TestAppContext) {
    let scene = hidden_top_tabs(cx, LEFT, false);
    let mut visual = onto_a_chip(&scene, cx);
    visual.simulate_mouse_move(point(px(400.), px(400.)), None, Modifiers::none());
    visual.run_until_parked();
    assert!(!strip_out_after(&scene, cx, SETTLED));
}

#[gpui::test]
fn the_slid_in_strip_leaves_when_the_pointer_leaves_through_the_top_of_the_window(
    cx: &mut TestAppContext,
) {
    let scene = hidden_top_tabs(cx, LEFT, false);
    let mut visual = onto_a_chip(&scene, cx);
    let top = point(px(400.), px(1.));
    visual.simulate_mouse_move(top, None, Modifiers::none());
    visual.simulate_event(MouseExitEvent {
        position: top,
        pressed_button: None,
        modifiers: Modifiers::none(),
    });
    visual.run_until_parked();
    assert!(!strip_out_after(&scene, cx, SETTLED));
}

#[gpui::test]
fn the_slid_in_strip_leaves_when_the_pointer_leaves_the_window_from_the_strip(
    cx: &mut TestAppContext,
) {
    let scene = hidden_top_tabs(cx, LEFT, false);
    let mut visual = onto_a_chip(&scene, cx);
    let strip = scene
        .browser
        .bounds(cx, "strip-peek")
        .expect("the tabs slid in");
    visual.simulate_event(MouseExitEvent {
        position: point(strip.center().x, strip.origin.y + px(1.)),
        pressed_button: None,
        modifiers: Modifiers::none(),
    });
    visual.run_until_parked();
    assert!(!strip_out_after(&scene, cx, SETTLED));
}
