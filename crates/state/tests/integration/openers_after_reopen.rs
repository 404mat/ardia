use crate::common::{World, check_invariants};
use state::actions::{Action, GroupPatch};
use state::model::TabPin;
use state::{TabId, WindowId};

const PAGE: &str = "https://page.example/";
const ONE: &str = "https://one.example/";
const TWO: &str = "https://two.example/";
const OTHER: &str = "https://other.example/";

struct Links {
    w: World,
    window: WindowId,
    page: TabId,
    one: TabId,
}

fn links() -> Links {
    let mut w = World::new();
    let window = w.open();
    w.open_tab(&window, OTHER);
    let page = w.open_tab(&window, PAGE);
    let one = w.open_child(&window, &page, ONE, true);
    Links {
        w,
        window,
        page,
        one,
    }
}

fn tab_at(w: &World, window: &WindowId, url: &str) -> TabId {
    let tabs = w.state.view_tabs(window.as_str(), None);
    let found: Vec<_> = tabs.iter().filter(|t| t.url == url).collect();
    assert_eq!(found.len(), 1, "{url}");
    found[0].id.clone()
}

fn close(w: &mut World, tab: &TabId) {
    w.act(Action::CloseTabs {
        tabs: vec![tab.clone()],
        last_closes_window: false,
    });
}

fn reopen(w: &mut World) {
    w.act(Action::ReopenClosed { window: None });
}

fn second_link_lands_below_the_first(w: &mut World, window: &WindowId) {
    let page = tab_at(w, window, PAGE);
    w.open_child(window, &page, TWO, true);
    let urls = w.urls(window);
    let at = urls.iter().position(|u| u == PAGE).expect("the page");
    assert_eq!(urls[at..], [PAGE, ONE, TWO]);
    check_invariants(&w.state);
}

fn last_window(w: &World) -> WindowId {
    w.state.window_order.last().expect("a window").clone()
}

#[test]
fn a_reopened_page_keeps_its_links_in_order() {
    let mut l = links();
    close(&mut l.w, &l.page);
    reopen(&mut l.w);
    assert!(l.w.state.closed.lost_openers.is_empty());
    second_link_lands_below_the_first(&mut l.w, &l.window);
}

#[test]
fn a_reopened_link_still_belongs_to_its_page() {
    let mut l = links();
    close(&mut l.w, &l.one);
    reopen(&mut l.w);
    let one = tab_at(&l.w, &l.window, ONE);
    assert_eq!(l.w.state.tabs[&one].opener_id, Some(l.page));
}

#[test]
fn a_page_and_its_link_find_each_other_in_every_order() {
    for page_closes_first in [true, false] {
        for page_opens_first in [true, false] {
            let mut l = links();
            let mut order = [l.page.clone(), l.one.clone()];
            if !page_closes_first {
                order.reverse();
            }
            for tab in &order {
                close(&mut l.w, tab);
            }
            let mut entries: Vec<_> = l.w.state.closed.tabs.iter().cloned().collect();
            entries.sort_by_key(|c| (c.tab.url == PAGE) != page_opens_first);
            for entry in entries {
                l.w.act(Action::RestoreClosed {
                    id: entry.id,
                    window: None,
                });
            }
            let (page, one) = (tab_at(&l.w, &l.window, PAGE), tab_at(&l.w, &l.window, ONE));
            assert_eq!(l.w.state.tabs[&one].opener_id, Some(page));
            assert!(l.w.state.closed.lost_openers.is_empty());
        }
    }
}

#[test]
fn a_page_closed_and_reopened_twice_keeps_its_links_in_order() {
    let mut l = links();
    for _ in 0..2 {
        let page = tab_at(&l.w, &l.window, PAGE);
        close(&mut l.w, &page);
        reopen(&mut l.w);
    }
    second_link_lands_below_the_first(&mut l.w, &l.window);
}

#[test]
fn a_reopened_window_keeps_links_in_order() {
    let mut l = links();
    l.w.open();
    l.w.act(Action::CloseWindow {
        window: l.window.clone(),
    });
    reopen(&mut l.w);
    let window = last_window(&l.w);
    assert_ne!(window, l.window);
    second_link_lands_below_the_first(&mut l.w, &window);
}

#[test]
fn a_reopened_group_keeps_links_in_order() {
    let mut l = links();
    let group =
        l.w.act(Action::CreateGroup {
            tabs: vec![l.page.clone(), l.one.clone()],
            name: "Work".into(),
        })
        .group
        .expect("a group");
    l.w.act(Action::CloseGroup { group });
    reopen(&mut l.w);
    second_link_lands_below_the_first(&mut l.w, &l.window);
}

#[test]
fn undoing_a_clear_keeps_links_in_order() {
    let mut l = links();
    l.w.act(Action::ClearUnpinned {
        window: l.window.clone(),
    });
    l.w.act(Action::UndoClear {
        window: l.window.clone(),
    });
    second_link_lands_below_the_first(&mut l.w, &l.window);
}

fn pinned_links(named: bool) -> (World, WindowId) {
    let mut w = World::new();
    let window = w.open();
    let page = w.open_tab(&window, PAGE);
    w.set_pin(&page, Some(TabPin::Row));
    w.open_tab(&window, OTHER);
    w.set_setting("cmdClickCreatesTabGroup", true);
    let one = w.open_child(&window, &page, ONE, true);
    if named {
        let group = w.state.group_of(one.as_str()).expect("a group").id.clone();
        w.act(Action::UpdateGroup {
            group,
            patch: GroupPatch {
                name: Some("Named".into()),
                ..GroupPatch::default()
            },
        });
    }
    (w, window)
}

fn both_links_share_a_group(w: &mut World, window: &WindowId) {
    let page = tab_at(w, window, PAGE);
    w.open_child(window, &page, TWO, true);
    let group = |url| {
        let tab = tab_at(w, window, url);
        w.state.group_of(tab.as_str()).map(|g| g.id.clone())
    };
    assert!(group(ONE).is_some());
    assert_eq!(group(ONE), group(TWO));
    check_invariants(&w.state);
}

#[test]
fn a_pinned_pages_links_stay_in_one_group_after_its_window_reopens() {
    for named in [false, true] {
        let (mut w, window) = pinned_links(named);
        w.act(Action::CloseWindow { window });
        reopen(&mut w);
        let window = last_window(&w);
        both_links_share_a_group(&mut w, &window);
    }
}

#[test]
fn a_pinned_pages_links_stay_in_one_group_while_another_window_has_the_pin() {
    let (mut w, window) = pinned_links(false);
    w.open();
    w.act(Action::CloseWindow { window });
    reopen(&mut w);
    let window = last_window(&w);
    both_links_share_a_group(&mut w, &window);
}

#[test]
fn links_from_a_page_in_a_pinned_folder_stay_in_one_group_after_the_folder_reopens() {
    let mut w = World::new();
    let window = w.open();
    let page = w.open_tab(&window, PAGE);
    w.open_tab(&window, OTHER);
    w.set_setting("cmdClickCreatesTabGroup", true);
    w.act(Action::GroupTabs {
        tabs: vec![page.clone()],
        name: "Folder".into(),
        pinned: true,
    });
    let folder = w
        .state
        .group_of(page.as_str())
        .expect("a folder")
        .id
        .clone();
    w.open_child(&window, &page, ONE, true);
    w.act(Action::CloseGroup { group: folder });
    reopen(&mut w);
    both_links_share_a_group(&mut w, &window);
}

#[test]
fn a_pinned_pages_links_stay_in_one_group_after_the_group_reopens() {
    let (mut w, window) = pinned_links(false);
    let one = tab_at(&w, &window, ONE);
    let group = w.state.group_of(one.as_str()).expect("a group").id.clone();
    w.act(Action::CloseGroup { group });
    reopen(&mut w);
    both_links_share_a_group(&mut w, &window);
}

#[test]
fn going_to_another_page_while_a_page_is_closed_still_ends_its_run_of_links() {
    let mut l = links();
    let other = tab_at(&l.w, &l.window, OTHER);
    let from_other =
        l.w.open_child(&l.window, &other, "https://next.example/", true);
    let unrelated = l.w.open_tab(&l.window, "https://unrelated.example/");
    close(&mut l.w, &l.page);
    for tab in [from_other, unrelated] {
        l.w.act(Action::ActivateTab { tab });
    }
    reopen(&mut l.w);
    assert_eq!(l.w.state.tabs[&l.one].opener_id, None);
}

#[test]
fn leaving_a_closed_pages_link_for_an_unrelated_page_ends_its_run_of_links() {
    let mut l = links();
    close(&mut l.w, &l.page);
    let other = tab_at(&l.w, &l.window, OTHER);
    for tab in [l.one.clone(), other] {
        l.w.act(Action::ActivateTab { tab });
    }
    reopen(&mut l.w);
    assert_eq!(l.w.state.tabs[&l.one].opener_id, None);
}

#[test]
fn a_link_moved_to_another_window_and_back_stays_on_its_own() {
    let mut l = links();
    let away = l.w.open();
    l.w.open_tab(&away, "https://away.example/");
    close(&mut l.w, &l.page);
    for window in [away, l.window.clone()] {
        l.w.act(Action::MoveTab {
            tab: l.one.clone(),
            window,
            index: 0,
        });
    }
    reopen(&mut l.w);
    assert_eq!(l.w.state.tabs[&l.one].opener_id, None);
}

#[test]
fn a_link_moved_to_another_window_stays_on_its_own() {
    let mut l = links();
    let away = l.w.open();
    close(&mut l.w, &l.page);
    l.w.act(Action::MoveTab {
        tab: l.one.clone(),
        window: away,
        index: 0,
    });
    reopen(&mut l.w);
    assert_eq!(l.w.state.tabs[&l.one].opener_id, None);
}

#[test]
fn the_list_of_lost_openers_stays_bounded() {
    use state::closed::{LostOpener, LostOpeners, MAX_LOST_OPENERS, Opened};
    let mut lost = LostOpeners::default();
    for n in 0..MAX_LOST_OPENERS + 5 {
        lost.keep(LostOpener {
            opened: Opened::Tab(TabId::new(format!("t{n}"))),
            opener: TabId::new("page"),
            window: WindowId::new("w"),
            profile: state::ProfileId::new("default"),
            follows: true,
            pinned: false,
        });
    }
    assert_eq!(lost.len(), MAX_LOST_OPENERS);
}
