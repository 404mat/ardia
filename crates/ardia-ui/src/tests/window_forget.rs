use std::sync::Arc;

use ardia_state::windows::WindowKind;
use ardia_state::{Action, NewTab, TabId, WindowId};
use gpui::{AppContext as _, Modifiers, TestAppContext, VisualTestContext, point, px};

use crate::tests::support::Browser;
use crate::{OpenWindowTarget, UiHost, open_browser_window};

const ROUNDS: usize = 100;

fn kept(cx: &mut TestAppContext, window: &WindowId) -> Vec<(&'static str, usize)> {
    cx.update(|cx| crate::window::forget::kept_for(window, cx))
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .collect()
}

fn open_second(browser: &Browser, cx: &mut TestAppContext) -> (WindowId, gpui::AnyWindowHandle) {
    let id = browser
        .host
        .open_window(WindowKind::Main, Some("https://example.com/second"))
        .expect("a second window");
    for url in ["https://example.org/a", "https://example.net/b"] {
        browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: id.clone(),
                tab: NewTab {
                    url: Some(url.to_owned()),
                    ..NewTab::default()
                },
            })
            .expect("a tab in the second window");
    }
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let handle = cx
        .update(|cx| {
            open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: id.clone(),
                    background: true,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("the second window opens");
    (id, handle)
}

fn exercise(handle: gpui::AnyWindowHandle, cx: &mut TestAppContext) {
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.run_until_parked();
    for (x, y) in [
        (60.0, 90.0),
        (90.0, 130.0),
        (90.0, 170.0),
        (600.0, 400.0),
        (4.0, 4.0),
    ] {
        visual.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::none());
        visual.run_until_parked();
    }
}

#[gpui::test]
fn a_closed_browser_window_leaves_no_per_window_state_behind(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let mut closed = Vec::with_capacity(ROUNDS);
    for round in 0..ROUNDS {
        let (id, handle) = open_second(&browser, cx);
        exercise(handle, cx);
        cx.update(|cx| crate::bookmarks_bar::ui_for(&id, cx));
        if round == 0 {
            assert!(
                !kept(cx, &id).is_empty(),
                "an open window keeps state, or this test checks nothing"
            );
        }
        browser.act(cx, Action::CloseWindow { window: id.clone() });
        assert!(
            browser.state().window(id.as_str()).is_none(),
            "the store closed the window"
        );
        closed.push(id);
    }
    let left: Vec<(String, &'static str, usize)> = closed
        .iter()
        .flat_map(|id| {
            kept(cx, id)
                .into_iter()
                .map(|(map, count)| (id.as_str().to_owned(), map, count))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(left.is_empty(), "closed windows still hold {left:?}");
    assert!(
        browser.state().window(browser.window.as_str()).is_some(),
        "the first window stays open"
    );
}

struct Blank;

impl gpui::Render for Blank {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::div()
    }
}

#[gpui::test]
fn group_panel_bodies_stay_bounded_to_the_most_recent_few(cx: &mut TestAppContext) {
    let cap = crate::sidebar::group_list::KEPT_GROUP_PANELS;
    for n in 0..20 {
        let view = cx.update(|cx| gpui::AnyView::from(cx.new(|_| Blank)));
        crate::sidebar::group_list::remember_group_panel(
            "bounded",
            TabId::new(format!("group-panel:bounded-{n}")),
            view,
        );
        assert!(crate::sidebar::group_list::group_panel_count() <= cap);
    }
    assert_eq!(crate::sidebar::group_list::group_panel_count(), cap);
    let again = cx.update(|cx| gpui::AnyView::from(cx.new(|_| Blank)));
    crate::sidebar::group_list::remember_group_panel(
        "bounded",
        TabId::new("group-panel:bounded-19"),
        again,
    );
    assert_eq!(crate::sidebar::group_list::group_panel_count(), cap);
}
