use std::sync::Arc;

use ardia_state::{TabId, WindowId};
use gpui::{Bounds, Pixels, TestAppContext, px};
use parking_lot::Mutex;

use super::{Active, Config, Sidebar, build, click_at, configs, settle_frames};
use crate::plugins::model::{
    Anchor, PanelContent, PluginHost, PluginNode, PluginPageState, PluginPopover, SidePanelCard,
    SidePanelState, SidebarViewEntry, SurfaceMount, ToolbarEntry,
};
use crate::tests::support::Browser;

const PLUGIN: &str = "notes";

#[derive(Default)]
struct Surfaces {
    popover: Mutex<Option<PluginPopover>>,
    panel: Mutex<SidePanelState>,
}

impl PluginHost for Surfaces {
    fn window_eligible(&self, _: &WindowId) -> bool {
        true
    }

    fn surface_tree(&self, _: &str, _: &str) -> Option<PluginNode> {
        None
    }

    fn mount_surface(&self, _: SurfaceMount) {}

    fn unmount_surface(&self, _: &str, _: &str, _: &WindowId) {}

    fn fire(
        &self,
        _: &str,
        _: &str,
        _: &WindowId,
        _: &str,
        _: Vec<serde_json::Value>,
        _: bool,
    ) -> bool {
        false
    }

    fn open_url(&self, _: &WindowId, _: &str) {}

    fn has_plugin(&self, name: &str) -> bool {
        name == PLUGIN
    }

    fn toolbar_items(&self) -> Vec<ToolbarEntry> {
        vec![ToolbarEntry {
            key: format!("{PLUGIN}:status"),
            plugin: PLUGIN.into(),
            id: "status".into(),
            title: "Notes".into(),
            icon: Some("star".into()),
            tooltip: None,
            state: Default::default(),
        }]
    }

    fn popover(&self, _: &WindowId) -> Option<PluginPopover> {
        self.popover.lock().clone()
    }

    fn close_popover(&self, _: &WindowId) {
        *self.popover.lock() = None;
    }

    fn run_toolbar_item(&self, _: &WindowId, plugin: &str, item: &str, anchor: Anchor) {
        let mut open = self.popover.lock();
        *open = match open.take() {
            Some(shown) if shown.plugin == plugin && shown.item == item => None,
            _ => Some(PluginPopover {
                plugin: plugin.into(),
                item: item.into(),
                view: "pop".into(),
                anchor,
            }),
        };
    }

    fn side_panel(&self, _: &WindowId) -> SidePanelState {
        self.panel.lock().clone()
    }

    fn sidebar_views(&self) -> Vec<SidebarViewEntry> {
        vec![SidebarViewEntry {
            plugin: PLUGIN.into(),
            id: "feed".into(),
            title: "Notes Feed".into(),
            icon: "list.bullet".into(),
        }]
    }

    fn page(&self, _: &TabId, _: &str) -> Option<PluginPageState> {
        Some(PluginPageState::Off {
            title: "Notes".into(),
        })
    }
}

pub fn covers(config: &Config) -> bool {
    let shape = |c: &Config| (c.vertical(), c.sidebar);
    configs()
        .iter()
        .find(|c| shape(c) == shape(config))
        .is_some_and(|first| first == config)
}

fn inside(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    inner.left() >= outer.left() - slack
        && inner.top() >= outer.top() - slack
        && inner.right() <= outer.right() + slack
        && inner.bottom() <= outer.bottom() + slack
}

fn overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> f32 {
    let w = f32::from(a.right().min(b.right()) - a.left().max(b.left())).max(0.0);
    let h = f32::from(a.bottom().min(b.bottom()) - a.top().max(b.top())).max(0.0);
    w * h
}

fn window_bounds(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    let size = visual.update(|window, _| window.viewport_size());
    Bounds::new(gpui::point(px(0.0), px(0.0)), size)
}

pub fn run_plugin_surfaces(
    config: &Config,
    cx: &mut TestAppContext,
) -> Vec<(&'static str, String)> {
    let scene = build(config, Active::Shown, cx);
    let browser = &scene.stage.browser;
    let surfaces = Arc::new(Surfaces::default());
    let host: Arc<dyn PluginHost> = surfaces.clone();
    browser.host.set_plugins(Some(host));
    settle_frames(browser, cx, 6);
    let mut out: Vec<(&'static str, String)> = Vec::new();
    let screen = window_bounds(browser, cx);

    match browser.bounds(cx, "plugin-toolbar-items") {
        None if browser.bounds(cx, "toolbar").is_some() => {
            out.push((
                "plugin toolbar button",
                "the toolbar has no plugin button".into(),
            ));
        }
        None => {}
        Some(items) => {
            if !inside(screen, items) {
                out.push((
                    "plugin toolbar button",
                    format!("{items:?} leaves the window"),
                ));
            }
            let side = items.size.height;
            let button = Bounds::new(items.origin, gpui::size(side, side));
            click_at(browser, cx, button.center());
            settle_frames(browser, cx, 20);
            match browser.bounds(cx, "plugin-toolbar-popover") {
                None => out.push((
                    "plugin popover",
                    "pressing the button showed no popover".into(),
                )),
                Some(popover) => {
                    if (popover.right() - button.right()).abs() > px(1.0) {
                        out.push((
                            "plugin popover",
                            format!("{popover:?} doesn't hang under its button {button:?}"),
                        ));
                    }
                    if popover.top() < button.bottom() || !inside(screen, popover) {
                        out.push((
                            "plugin popover",
                            format!("{popover:?} covers its button or leaves the window"),
                        ));
                    }
                }
            }
            browser.keys(cx, "escape");
            if surfaces.popover.lock().is_some() {
                out.push(("plugin popover", "Escape left the popover open".into()));
                *surfaces.popover.lock() = None;
            }
        }
    }

    *surfaces.panel.lock() = SidePanelState {
        shown: Some(SidePanelCard {
            plugin: PLUGIN.into(),
            panel: "chat".into(),
            generation: 1,
            title: "Notes Chat".into(),
            icon: "bubble.left".into(),
            content: PanelContent::Missing,
        }),
        retained: Vec::new(),
    };
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        settle_frames(browser, cx, 1);
    }
    match (
        browser.bounds(cx, "plugin-side-panel"),
        browser.bounds(cx, "page"),
    ) {
        (None, _) => out.push((
            "plugin side panel",
            "the open side panel isn't drawn".into(),
        )),
        (Some(panel), page) => {
            if !inside(screen, panel) {
                out.push(("plugin side panel", format!("{panel:?} leaves the window")));
            }
            if let Some(page) = page
                && overlap(panel, page) > 1.0
            {
                out.push((
                    "plugin side panel",
                    format!("{panel:?} covers the page {page:?}"),
                ));
            }
        }
    }
    *surfaces.panel.lock() = SidePanelState::default();
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        settle_frames(browser, cx, 1);
    }

    if config.vertical() && config.sidebar == Sidebar::Docked {
        match (
            browser.bounds(cx, "plugin-sidebar-views"),
            browser.bounds(cx, "sidebar"),
        ) {
            (None, Some(_)) => out.push((
                "plugin sidebar view",
                "the docked sidebar has no plugin view".into(),
            )),
            (Some(views), Some(sidebar))
                if views.left() < sidebar.left() - px(0.5)
                    || views.right() > sidebar.right() + px(0.5) =>
            {
                out.push((
                    "plugin sidebar view",
                    format!("{views:?} runs past the sidebar's sides {sidebar:?}"),
                ))
            }
            _ => {}
        }
    }

    let page_tab = browser.new_tab(cx, &format!("ardia://{PLUGIN}"));
    settle_frames(browser, cx, 6);
    let url = browser
        .state()
        .tab(page_tab.as_str())
        .map(|t| t.url.clone())
        .unwrap_or_default();
    if url != format!("ardia://{PLUGIN}") {
        out.push((
            "plugin page",
            format!("the page tab's address became {url:?}"),
        ));
    }
    match (
        browser.bounds(cx, "plugin-page-notice"),
        browser.bounds(cx, "page"),
    ) {
        (None, _) => out.push(("plugin page", "the plugin page draws nothing".into())),
        (Some(notice), Some(page)) if !inside(page, notice) => out.push((
            "plugin page",
            format!("{notice:?} leaves the page {page:?}"),
        )),
        _ => {}
    }
    browser.host.set_plugins(None);
    out
}
