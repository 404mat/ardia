use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::NativeViewHandle;
use ardia_shell::{MemorySource, MountSpec, RuntimeConfig, ShellRuntime, ShellView, ThemePalette};
use ardia_state::docks::{DockEdge, DockOp};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserState, NewTab, TabId, WindowId};
use ardia_ui::chrome_slots::{
    self, Composition, Contribution, DockPanel, SlotId, native_slot, view_contribution,
};
use ardia_ui::content::web_slot::page_hole;
use ardia_ui::keybindings::plugins::{
    KeyLayer, KeyOutcome, KeymapError, PluginBinding, PluginKeymapRegistry, ReservedKey, Stroke,
    safe_mode_stroke,
};
use ardia_ui::shell_widgets::ardia_widgets;
use ardia_ui::window::native_views::NativeViews;
use ardia_ui::window::viewports::tab_viewport;
use ardia_ui::{
    BrowserWindowView, MockUiHost, OpenWindowTarget, UiHost, bind_global_keybindings,
    open_browser_window,
};
use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement, Modifiers,
    ParentElement, Pixels, Render, Styled, TestAppContext, VisualTestContext, Window, WindowHandle,
    div, point, px,
};
use serde_json::json;

const SHELL_TIMEOUT: Duration = Duration::from_secs(30);

struct Opened {
    host: Arc<MockUiHost>,
    window: WindowId,
    handle: WindowHandle<BrowserWindowView>,
}

impl Opened {
    fn open(cx: &mut TestAppContext, prepare: impl FnOnce(&MockUiHost)) -> Opened {
        cx.update(bind_global_keybindings);
        let host = MockUiHost::fresh();
        let window = host
            .open_window(WindowKind::Main, Some("https://example.com/docs/start"))
            .expect("a window");
        prepare(&host);
        let shared: Arc<dyn UiHost> = host.clone();
        let handle = cx
            .update(|cx| {
                open_browser_window(
                    shared,
                    OpenWindowTarget {
                        window_id: window.clone(),
                        ..OpenWindowTarget::default()
                    },
                    cx,
                )
            })
            .expect("the window opens")
            .downcast::<BrowserWindowView>()
            .expect("a browser window");
        handle
            .update(cx, |_, window, _| window.activate_window())
            .expect("the window is open");
        cx.run_until_parked();
        Opened {
            host,
            window,
            handle,
        }
    }

    fn state(&self) -> Arc<BrowserState> {
        self.host.store().snapshot()
    }

    fn active(&self) -> TabId {
        self.state()
            .active_tab(self.window.as_str())
            .map(|tab| tab.id.clone())
            .expect("an active tab")
    }

    fn new_tab(&self, cx: &mut TestAppContext, url: &str) -> TabId {
        let outcome = self
            .host
            .store()
            .dispatch(Action::NewTab {
                window: self.window.clone(),
                tab: NewTab {
                    url: Some(url.to_owned()),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("a new tab");
        cx.run_until_parked();
        outcome.tab.expect("a tab id")
    }

    fn act(&self, cx: &mut TestAppContext, action: Action) {
        self.host.dispatch(action);
        cx.run_until_parked();
    }

    fn redraw(&self, cx: &mut TestAppContext) {
        self.handle
            .update(cx, |_, window, cx| {
                window.refresh();
                cx.notify();
            })
            .expect("the window is open");
        cx.run_until_parked();
    }

    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..3 {
            self.redraw(cx);
        }
    }

    fn visual(&self, cx: &mut TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.handle.into(), cx)
    }

    fn bounds(&self, cx: &mut TestAppContext, selector: &str) -> Option<Bounds<Pixels>> {
        let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual(cx).debug_bounds(selector)
    }

    fn gpui_window(&self) -> gpui::WindowId {
        self.handle.window_id()
    }

    fn report(&self, cx: &mut TestAppContext) -> ardia_ui::window::viewports::ViewportReport {
        self.handle
            .read_with(cx, |view, _| view.viewport_report())
            .expect("the window is open")
    }

    fn card(&self, cx: &mut TestAppContext) -> ardia_ui::window::layout::Rect {
        self.handle
            .read_with(cx, |view, _| view.chrome_layout().expect("a layout").card)
            .expect("the window is open")
    }
}

fn handle_of(raw: usize) -> NativeViewHandle {
    NativeViewHandle(raw as *mut std::ffi::c_void)
}

fn owner_of(cx: &mut TestAppContext, raw: usize) -> Option<gpui::WindowId> {
    cx.read(|cx| NativeViews::owner_of(handle_of(raw), cx))
}

fn click(opened: &Opened, cx: &mut TestAppContext, selector: &str) {
    let bounds = opened.bounds(cx, selector).expect(selector);
    opened
        .visual(cx)
        .simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

const PAGE_A: usize = 0x1000;
const PAGE_B: usize = 0x2000;

#[gpui::test]
fn window_root_replacement_mounts_two_live_viewports_and_restores_stock_chrome(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    opened.settle(cx);
    let me = opened.gpui_window();
    assert_eq!(
        owner_of(cx, PAGE_A),
        Some(me),
        "stock chrome shows the active page"
    );
    assert_eq!(
        owner_of(cx, PAGE_B),
        None,
        "a background tab stays detached"
    );
    let stock_card = opened.card(cx);

    let (a, b) = (first.clone(), second.clone());
    let root = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "zen",
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, _| {
                    div()
                        .size_full()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .w(px(300.0))
                                .h_full()
                                .child(tab_viewport(a.clone()).radius(8.0)),
                        )
                        .child(
                            div()
                                .w(px(300.0))
                                .h_full()
                                .relative()
                                .child(tab_viewport(b.clone()))
                                .child(
                                    div()
                                        .debug_selector(|| "zen-overlay".to_owned())
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .size(px(40.0))
                                        .child(page_hole(0.0)),
                                ),
                        )
                        .child(div().w(px(100.0)).h_full().child(tab_viewport(a.clone())))
                        .child(
                            div()
                                .debug_selector(|| "zen-sidebar".to_owned())
                                .w(px(200.0))
                                .h_full()
                                .relative()
                                .child(native_slot(Some(SlotId::SidebarRoot.as_str().into()))),
                        )
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);

    let report = opened.report(cx);
    assert_eq!(report.mounted, vec![first.clone(), second.clone()]);
    assert_eq!(report.live, vec![first.clone(), second.clone()]);
    assert!(
        report.duplicates > 0,
        "the second viewport of a tab is a duplicate"
    );
    assert_eq!(report.foreign, 0);
    assert_eq!(owner_of(cx, PAGE_A), Some(me));
    assert_eq!(
        owner_of(cx, PAGE_B),
        Some(me),
        "a plugin viewport mounts a background tab"
    );
    assert!(opened.bounds(cx, "window-root-layer").is_some());
    let left = opened
        .bounds(cx, &format!("tab-viewport:{first}"))
        .expect("first viewport");
    let right = opened
        .bounds(cx, &format!("tab-viewport:{second}"))
        .expect("second viewport");
    assert!(right.left() >= left.right(), "{left:?} {right:?}");
    assert!(
        opened
            .bounds(cx, &format!("tab-viewport-duplicate:{first}"))
            .is_some()
    );
    assert!(opened.bounds(cx, "zen-sidebar").is_some());
    assert!(
        opened.bounds(cx, &format!("tab-icon:{first}")).is_some(),
        "the stock sidebar renders inside the embedded NativeSlot"
    );
    let slots = opened.host.measured_page_slots();
    for tab in [&first, &second] {
        assert_eq!(
            slots.iter().filter(|(measured, _)| measured == tab).count(),
            1,
            "{tab} is measured once even when mounted twice: {slots:?}"
        );
    }
    assert!(
        !opened.host.measured_page_holes_for(&second).is_empty(),
        "an overlay above a viewport cuts a page hole on Linux and Windows"
    );
    assert_eq!(
        opened.card(cx),
        stock_card,
        "a replaced root leaves the stock layout untouched"
    );

    opened
        .visual(cx)
        .simulate_keystrokes("escape escape escape");
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "window-root-layer").is_none(),
        "three escapes mute a replaced root and bring stock chrome back"
    );
    assert!(cx.read(|cx| chrome_slots::is_muted(SlotId::WindowRoot, cx)));
    assert_eq!(owner_of(cx, PAGE_B), None);
    cx.update(|cx| assert!(chrome_slots::set_muted(SlotId::WindowRoot, false, cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "window-root-layer").is_some());
    opened.visual(cx).simulate_keystrokes("ctrl-alt-shift-s");
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "window-root-layer").is_none(),
        "the Safe Mode chord also restores stock chrome"
    );
    cx.update(|cx| assert!(chrome_slots::set_muted(SlotId::WindowRoot, false, cx)));

    cx.update(|cx| assert!(root.dispose(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "window-root-layer").is_none());
    assert!(opened.report(cx).mounted.is_empty());
    assert_eq!(
        owner_of(cx, PAGE_A),
        Some(me),
        "stock chrome keeps the active page"
    );
    assert_eq!(
        owner_of(cx, PAGE_B),
        None,
        "an unmounted viewport tab detaches"
    );
    assert!(opened.bounds(cx, &format!("tab-icon:{first}")).is_some());
}

#[gpui::test]
fn a_viewport_never_steals_another_windows_tab(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let foreign = TabId::new("tab-from-another-window");
    let handle = cx.update(|cx| {
        let foreign = foreign.clone();
        chrome_slots::register(
            Contribution::new(
                "p",
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, _| tab_viewport(foreign.clone()).into_any_element(),
            ),
            cx,
        )
    });
    opened.settle(cx);
    let report = opened.report(cx);
    assert!(report.mounted.is_empty());
    assert!(report.foreign > 0);
    assert!(
        opened
            .bounds(cx, &format!("tab-viewport-unavailable:{foreign}"))
            .is_some()
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
}

fn badge(context: &chrome_slots::SlotContext<'_>, inner: Option<AnyElement>) -> AnyElement {
    let key = context.key.unwrap_or_default().to_owned();
    div()
        .relative()
        .children(inner)
        .child(
            div()
                .debug_selector(move || format!("plugin-badge:{key}"))
                .absolute()
                .top_0()
                .right_0()
                .size(px(6.0))
                .bg(gpui::red()),
        )
        .into_any_element()
}

#[gpui::test]
fn sidebar_tab_row_wrap_badges_every_row_and_keeps_default_rendering(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened.settle(cx);
    let icon = format!("tab-icon:{first}");
    let before = opened.bounds(cx, &icon).expect("a default tab row");
    let wrap = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new("badges", SlotId::SidebarTabRow, Composition::Wrap, badge),
            cx,
        )
    });
    opened.settle(cx);
    for tab in [&first, &second] {
        assert!(
            opened.bounds(cx, &format!("plugin-badge:{tab}")).is_some(),
            "{tab} is wrapped"
        );
        assert!(opened.bounds(cx, &format!("tab-icon:{tab}")).is_some());
    }
    assert_eq!(
        opened.bounds(cx, &icon),
        Some(before),
        "the default row does not move"
    );
    cx.update(|cx| {
        assert!(chrome_slots::set_muted(SlotId::SidebarTabRow, true, cx));
    });
    opened.settle(cx);
    assert!(
        opened
            .bounds(cx, &format!("plugin-badge:{first}"))
            .is_none()
    );
    cx.update(|cx| {
        assert!(chrome_slots::set_muted(SlotId::SidebarTabRow, false, cx));
        assert!(wrap.dispose(cx));
    });
    opened.settle(cx);
    assert!(
        opened
            .bounds(cx, &format!("plugin-badge:{first}"))
            .is_none()
    );
    assert_eq!(opened.bounds(cx, &icon), Some(before));
}

struct Panel {
    name: &'static str,
    kept: u32,
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let name = self.name;
        div()
            .debug_selector(move || format!("panel:{name}"))
            .size_full()
            .child(format!("{} {}", self.name, self.kept))
    }
}

fn panel(
    cx: &mut TestAppContext,
    edge: DockEdge,
    name: &'static str,
) -> (Entity<Panel>, chrome_slots::SlotHandle) {
    cx.update(|cx| {
        let view = cx.new(|_| Panel { name, kept: 0 });
        let handle = chrome_slots::register_dock_panel(
            edge,
            DockPanel {
                id: name.into(),
                title: name.into(),
                owner: "dock-test".into(),
                view: view.clone().into(),
            },
            cx,
        );
        (view, handle)
    })
}

#[gpui::test]
fn four_edge_docks_reserve_room_switch_panels_persist_and_retain_context(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened.settle(cx);
    let stock = opened.card(cx);
    let (_, files) = panel(cx, DockEdge::Left, "files");
    let (chat, chat_handle) = panel(cx, DockEdge::Right, "chat");
    let (_, notes) = panel(cx, DockEdge::Right, "notes");
    let (_, timeline) = panel(cx, DockEdge::Top, "timeline");
    let (_, terminal) = panel(cx, DockEdge::Bottom, "terminal");
    opened.settle(cx);
    for edge in DockEdge::ALL {
        assert!(
            opened
                .bounds(cx, &format!("dock-rail-{}", edge.as_str()))
                .is_some(),
            "{edge:?} rail"
        );
    }
    let docked = opened.card(cx);
    assert!(
        docked.x > stock.x && docked.y > stock.y,
        "{stock:?} {docked:?}"
    );
    assert!(docked.right() < stock.right() && docked.bottom() < stock.bottom());
    assert!(
        opened.bounds(cx, "panel:chat").is_some(),
        "the first panel is active"
    );
    assert!(opened.bounds(cx, "panel:notes").is_none());

    cx.update(|cx| chat.update(cx, |panel, _| panel.kept = 7));
    click(&opened, cx, "dock-tab-right-notes");
    opened.settle(cx);
    assert_eq!(
        opened
            .state()
            .window(opened.window.as_str())
            .unwrap()
            .docks
            .right
            .active
            .as_deref(),
        Some("notes")
    );
    assert!(opened.bounds(cx, "panel:notes").is_some());
    assert!(opened.bounds(cx, "panel:chat").is_none());

    opened.act(cx, Action::ActivateTab { tab: second });
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "panel:notes").is_some(),
        "docks stay across tab switches"
    );
    click(&opened, cx, "dock-tab-right-chat");
    opened.settle(cx);
    assert_eq!(
        cx.read(|cx| chat.read(cx).kept),
        7,
        "a hidden panel keeps its state"
    );
    assert!(opened.bounds(cx, "panel:chat").is_some());
    opened.act(cx, Action::ActivateTab { tab: first });

    let rail = opened.bounds(cx, "dock-rail-left").expect("left rail");
    let splitter = opened
        .bounds(cx, "dock-splitter-left")
        .expect("left splitter");
    let mut visual = opened.visual(cx);
    let start = splitter.center();
    visual.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(start.x + px(20.0), start.y),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(start.x + px(80.0), start.y),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(start.x + px(80.0), start.y),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    cx.run_until_parked();
    opened.settle(cx);
    let resized = opened
        .state()
        .window(opened.window.as_str())
        .unwrap()
        .docks
        .left
        .size;
    let grown = opened.bounds(cx, "dock-rail-left").expect("left rail");
    assert!(
        resized.is_some_and(|size| size > 320) && grown.size.width > rail.size.width,
        "{resized:?} {rail:?} {grown:?}"
    );

    opened.act(
        cx,
        Action::Dock {
            window: opened.window.clone(),
            op: DockOp::Collapse {
                edge: DockEdge::Bottom,
            },
        },
    );
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-rail-bottom").is_none());
    let saved = opened.state().to_session_value();
    let window_row = saved["windows"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|row| row["id"] == json!(opened.window.as_str()))
        })
        .or_else(|| saved["windows"].get(opened.window.as_str()))
        .cloned()
        .expect("the saved window");
    assert_eq!(window_row["docks"]["right"]["active"], json!("chat"));
    assert_eq!(window_row["docks"]["bottom"]["collapsed"], json!(true));
    let doc = match saved {
        serde_json::Value::Object(doc) => doc,
        other => panic!("not an object: {other}"),
    };
    let (data, _) = ardia_state::persistence::session::session_from_doc(
        doc,
        ardia_state::persistence::session::LoadOptions::default(),
    );
    let restored = BrowserState::from_session(data, ardia_state::store::now_ms());
    assert_eq!(
        restored.window(opened.window.as_str()).unwrap().docks,
        opened.state().window(opened.window.as_str()).unwrap().docks,
        "dock rails survive a session round trip"
    );

    cx.update(|cx| {
        for handle in [files, chat_handle, notes, timeline, terminal] {
            assert!(handle.dispose(cx));
        }
    });
    opened.settle(cx);
    assert_eq!(
        opened.card(cx),
        stock,
        "with no panels the stock layout returns exactly"
    );
}

const ZEN_SHELL: &str = r##"
import { TextInput, LiquidGlass, Markdown, NativeSlot, TabViewport, DockArea, VirtualList } from "ardia/widgets";
export default function Zen(props: { a: string; b: string }, cx: any) {
  const [typed, setTyped] = cx.useState("");
  return (
    <div class="flex flex-row size-full">
      <div class="w-64 h-full relative">
        <LiquidGlass radius={12} />
        <NativeSlot name="sidebar.root" />
      </div>
      <div class="flex-1 h-full"><TabViewport tabId={props.a} radius={10} /></div>
      <div class="flex-1 h-full"><TabViewport tabId={props.b} /></div>
      <div class="w-64 h-full flex flex-col gap-2">
        <TextInput placeholder="Ask" value={typed} onChange={(value: string) => setTyped(value)} />
        <Markdown source={"# Zen\n\nA **tiling** shell."} />
        <div class="h-24"><VirtualList items={["one", "two", "three"]} /></div>
        <div class="flex-1"><DockArea edge="right" /></div>
      </div>
    </div>
  );
}
"##;

#[gpui::test]
fn ardia_widgets_render_inside_a_shell_view_that_replaces_window_root(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    let source = MemorySource::new();
    source.insert("zen.tsx", ZEN_SHELL);
    let runtime =
        ShellRuntime::spawn(RuntimeConfig::memory(source).widgets(Arc::new(ardia_widgets())))
            .expect("the shell runtime starts");
    let spec =
        MountSpec::new("zen.tsx").props(json!({ "a": first.as_str(), "b": second.as_str() }));
    let shell = cx.update(|cx| cx.new(|cx| ShellView::manual(runtime.clone(), spec, cx)));
    let (_, dock) = panel(cx, DockEdge::Right, "chat");
    let root = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "zen",
                SlotId::WindowRoot,
                Composition::Replace,
                shell.clone().into(),
            ),
            cx,
        )
    });
    let deadline = Instant::now() + SHELL_TIMEOUT;
    loop {
        let live = cx.update(|cx| {
            shell.update(cx, |view, cx| {
                view.flush(SHELL_TIMEOUT, cx);
                view.snapshot().is_some() || view.failure().is_some()
            })
        });
        opened.settle(cx);
        if live {
            break;
        }
        assert!(Instant::now() < deadline, "the shell view never rendered");
    }
    let failure = cx.read(|cx| shell.read(cx).failure().map(|f| f.error.message.clone()));
    assert_eq!(failure, None);
    for selector in [
        "liquid-glass",
        "shell-text-input",
        "shell-markdown",
        "shell-virtual-list",
        "dock-rail-right",
        "panel:chat",
    ] {
        assert!(opened.bounds(cx, selector).is_some(), "{selector} renders");
    }
    assert!(opened.bounds(cx, &format!("tab-icon:{first}")).is_some());
    let report = opened.report(cx);
    assert_eq!(report.live, vec![first, second], "{report:?}");
    let me = opened.gpui_window();
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    cx.update(|cx| {
        assert!(root.dispose(cx));
        assert!(dock.dispose(cx));
    });
    opened.settle(cx);
    assert_eq!(owner_of(cx, PAGE_B), None);
    assert!(runtime.shutdown(SHELL_TIMEOUT));
}

#[test]
fn generated_types_declare_every_ardia_widget() {
    let dts = ardia_shell::generate_dts(&[], &ardia_widgets(), &ThemePalette::default());
    for widget in ardia_shell::STANDARD_WIDGETS {
        assert!(
            dts.contains(&format!("export function {widget}(props:")),
            "{widget} is missing from ardia-shell.d.ts"
        );
    }
    assert!(dts.contains("tabId: string"));
    assert!(dts.contains("onChange?: Handler<string>"));
    assert!(dts.contains("edge: \"left\" | \"right\" | \"top\" | \"bottom\""));
}

fn feed(
    registry: &mut PluginKeymapRegistry,
    keys: &str,
    contexts: &[&str],
    at: Instant,
) -> Vec<KeyOutcome> {
    keys.split_whitespace()
        .flat_map(|key| registry.feed(Stroke::parse(key).expect(key), contexts, at))
        .collect()
}

fn ran(owner: &str, command: &str) -> KeyOutcome {
    KeyOutcome::Run {
        owner: owner.to_owned(),
        command: command.to_owned(),
    }
}

#[test]
fn layered_plugin_chords_resolve_report_conflicts_and_never_shadow_recovery() {
    let mut keys = PluginKeymapRegistry::with_timeout(Duration::from_millis(500));
    let at = Instant::now();
    let _goto = keys
        .register(PluginBinding::new("vim", "goto-tab", "g t").unwrap())
        .unwrap();
    let _go = keys
        .register(PluginBinding::new("vim", "go", "g").unwrap())
        .unwrap();
    let _find = keys
        .register(
            PluginBinding::new("finder", "find", "space f")
                .unwrap()
                .when("BrowserWindow && !TextInput")
                .unwrap(),
        )
        .unwrap();
    let _palette_a = keys
        .register(PluginBinding::new("a", "palette", "cmd+shift+a").unwrap())
        .unwrap();
    let _palette_b = keys
        .register(
            PluginBinding::new("b", "palette", "cmd-shift-a")
                .unwrap()
                .layer(KeyLayer::PluginOverride),
        )
        .unwrap();

    assert_eq!(
        feed(&mut keys, "g t", &["BrowserWindow"], at),
        vec![KeyOutcome::Pending, ran("vim", "goto-tab")]
    );
    assert_eq!(feed(&mut keys, "g", &[], at), vec![KeyOutcome::Pending]);
    assert_eq!(
        keys.tick(at + Duration::from_millis(600)),
        Some(ran("vim", "go")),
        "a lone prefix fires its own binding when the chord times out"
    );
    assert_eq!(
        feed(&mut keys, "space f", &["BrowserWindow"], at),
        vec![KeyOutcome::Pending, ran("finder", "find")]
    );
    assert_eq!(
        feed(&mut keys, "space f", &["BrowserWindow", "TextInput"], at),
        vec![KeyOutcome::Unmatched, KeyOutcome::Unmatched],
        "when-scoped bindings stay out of text fields"
    );
    assert_eq!(
        feed(&mut keys, "cmd+shift+a", &[], at),
        vec![ran("b", "palette")],
        "a higher layer wins"
    );

    let conflicts = keys.conflicts();
    let exact = conflicts
        .iter()
        .find(|conflict| !conflict.prefix)
        .expect("the palette clash is reported");
    assert_eq!(exact.winner, ("b".to_owned(), "palette".to_owned()));
    assert_eq!(exact.shadowed, vec![("a".to_owned(), "palette".to_owned())]);
    assert!(
        conflicts
            .iter()
            .any(|conflict| conflict.prefix && conflict.keys == "g"),
        "{conflicts:?}"
    );

    assert_eq!(
        keys.register(PluginBinding::new("evil", "trap", "ctrl+alt+shift+s").unwrap()),
        Err(KeymapError::Reserved(ReservedKey::SafeMode))
    );
    let _escape = keys
        .register(PluginBinding::new("vim", "normal-mode", "escape").unwrap())
        .unwrap();
    assert_eq!(
        feed(&mut keys, "escape", &[], at),
        vec![ran("vim", "normal-mode")]
    );
    assert_eq!(
        feed(&mut keys, "escape", &[], at),
        vec![ran("vim", "normal-mode")]
    );
    assert_eq!(
        feed(&mut keys, "escape", &[], at),
        vec![KeyOutcome::Reserved(ReservedKey::EscapeRecovery)],
        "three escapes always reach native recovery"
    );
    assert_eq!(feed(&mut keys, "g", &[], at), vec![KeyOutcome::Pending]);
    assert_eq!(
        keys.feed(safe_mode_stroke(), &[], at),
        vec![KeyOutcome::Reserved(ReservedKey::SafeMode)]
    );
    assert!(keys.pending().is_empty());
    assert_eq!(keys.unregister_owner("vim"), 3);
}

fn key_down(keys: &'static str) -> gpui::KeyDownEvent {
    gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(keys).expect("a keystroke"),
        is_held: false,
        prefer_character_input: false,
    }
}

fn frame_wrap(
    selector: &'static str,
) -> impl Fn(&chrome_slots::SlotContext<'_>, Option<AnyElement>) -> AnyElement {
    move |_, inner| {
        div()
            .debug_selector(move || selector.to_owned())
            .size_full()
            .relative()
            .children(inner)
            .into_any_element()
    }
}

fn page_center(opened: &Opened, cx: &mut TestAppContext) -> gpui::Point<Pixels> {
    let page = opened
        .handle
        .read_with(cx, |view, _| view.chrome_layout().expect("a layout").page())
        .expect("the window is open");
    point(px(page.x + page.w / 2.0), px(page.y + page.h / 2.0))
}

#[gpui::test]
fn safe_mode_recovers_while_a_native_page_holds_keyboard_focus(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    opened
        .host
        .set_native_views(first, Some(handle_of(PAGE_A)), None);
    opened.settle(cx);
    let wrap = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "frame",
                SlotId::WindowRoot,
                Composition::Wrap,
                frame_wrap("plugin-frame"),
            ),
            cx,
        )
    });
    opened.settle(cx);
    let me = opened.gpui_window();
    assert!(opened.bounds(cx, "plugin-frame").is_some());
    assert_eq!(owner_of(cx, PAGE_A), Some(me));
    let window: gpui::AnyWindowHandle = opened.handle.into();
    let center = page_center(&opened, cx);
    let page = cx
        .hit_test_native_view(window, center)
        .expect("the page's native view is under the page");
    cx.simulate_native_view_focused(window, page);
    cx.run_until_parked();

    assert!(
        cx.simulate_key_down_before_native_view(window, key_down("ctrl-alt-shift-s")),
        "Ardia takes the Safe Mode chord before the focused page sees it"
    );
    opened.settle(cx);
    assert!(opened.bounds(cx, "plugin-frame").is_none());
    assert!(cx.read(|cx| chrome_slots::is_muted(SlotId::WindowRoot, cx)));
    assert_eq!(owner_of(cx, PAGE_A), Some(me), "the stock page stays");

    cx.update(|cx| assert!(chrome_slots::set_muted(SlotId::WindowRoot, false, cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "plugin-frame").is_some());
    let page_escape = |cx: &mut TestAppContext| {
        assert!(
            !cx.simulate_key_down_before_native_view(window, key_down("escape")),
            "a plain Escape stays with the page"
        );
        opened
            .handle
            .update(cx, |_, window, cx| {
                window.dispatch_action(
                    ardia_ui::keybindings::action_for(ardia_ui::keybindings::PAGE_ESCAPE_COMMAND),
                    cx,
                )
            })
            .expect("the window is open");
        cx.run_until_parked();
    };
    page_escape(cx);
    page_escape(cx);
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "plugin-frame").is_some(),
        "two Escapes the page left unclaimed are not yet a recovery"
    );
    page_escape(cx);
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "plugin-frame").is_none(),
        "a third Escape the page left unclaimed recovers stock chrome"
    );
    cx.update(|cx| {
        chrome_slots::set_muted(SlotId::WindowRoot, false, cx);
        assert!(wrap.dispose(cx));
    });
}

struct WrapFrame;

impl Render for WrapFrame {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "wrap-frame".to_owned())
            .size_full()
            .relative()
            .child(native_slot(None))
    }
}

#[gpui::test]
fn window_root_wrap_prepend_append_and_replace_compose_around_the_stock_chrome(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened.settle(cx);
    let me = opened.gpui_window();
    let icon = format!("tab-icon:{first}");
    let stock_icon = opened.bounds(cx, &icon).expect("a stock tab row");
    let stock_card = opened.card(cx);
    let frame = cx.update(|cx| cx.new(|_| WrapFrame));
    let mut handles = cx.update(|cx| {
        vec![
            chrome_slots::register(
                view_contribution(
                    "wrapper",
                    SlotId::WindowRoot,
                    Composition::Wrap,
                    frame.into(),
                ),
                cx,
            ),
            chrome_slots::register(
                Contribution::new(
                    "behind",
                    SlotId::WindowRoot,
                    Composition::Prepend,
                    |_, inner| {
                        assert!(inner.is_none());
                        div()
                            .debug_selector(|| "root-behind".to_owned())
                            .size_full()
                            .into_any_element()
                    },
                ),
                cx,
            ),
            chrome_slots::register(
                Contribution::new("hud", SlotId::WindowRoot, Composition::Append, |_, _| {
                    div()
                        .debug_selector(|| "root-hud".to_owned())
                        .absolute()
                        .top_0()
                        .right_0()
                        .size(px(30.0))
                        .into_any_element()
                }),
                cx,
            ),
        ]
    });
    opened.settle(cx);
    let wrapped = opened.bounds(cx, "wrap-frame").expect("the Wrap renders");
    let inside = opened
        .bounds(cx, &icon)
        .expect("the stock chrome renders inside the Wrap's NativeSlot");
    assert_eq!(
        inside, stock_icon,
        "a full-size Wrap leaves the chrome in place"
    );
    assert!(wrapped.contains(&inside.center()));
    assert_eq!(
        owner_of(cx, PAGE_A),
        Some(me),
        "the wrapped stock chrome keeps its page"
    );
    assert_eq!(opened.card(cx), stock_card);
    let behind = opened.bounds(cx, "root-behind").expect("a prepended layer");
    let hud = opened.bounds(cx, "root-hud").expect("an appended layer");
    assert!(
        behind.contains(&inside.center()),
        "a prepended layer spans the window"
    );
    assert!(hud.size.width == px(30.0) && hud.right() >= wrapped.right() - px(1.0));

    handles.push(cx.update(|cx| {
        chrome_slots::register(
            Contribution::new("zen", SlotId::WindowRoot, Composition::Replace, |_, _| {
                div()
                    .debug_selector(|| "zen-root".to_owned())
                    .size_full()
                    .into_any_element()
            }),
            cx,
        )
    }));
    opened.settle(cx);
    let zen = opened
        .bounds(cx, "zen-root")
        .expect("the replacement renders");
    let wrapped = opened
        .bounds(cx, "wrap-frame")
        .expect("the Wrap wraps the replacement");
    assert!(wrapped.contains(&zen.center()));
    assert!(
        opened.bounds(cx, &icon).is_none(),
        "Replace drops the stock chrome"
    );
    assert_eq!(owner_of(cx, PAGE_A), None);

    opened.visual(cx).simulate_keystrokes("ctrl-alt-shift-s");
    opened.settle(cx);
    for gone in ["zen-root", "wrap-frame", "root-behind", "root-hud"] {
        assert!(opened.bounds(cx, gone).is_none(), "Safe Mode hides {gone}");
    }
    assert_eq!(opened.bounds(cx, &icon), Some(stock_icon));
    assert_eq!(owner_of(cx, PAGE_A), Some(me));
    cx.update(|cx| {
        chrome_slots::set_muted(SlotId::WindowRoot, false, cx);
        for handle in handles {
            assert!(handle.dispose(cx));
        }
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, "window-root-layer").is_none());
    assert_eq!(opened.bounds(cx, &icon), Some(stock_icon));
}

struct Toggle {
    tab: TabId,
    show: bool,
}

impl Render for Toggle {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .right_0()
            .w(px(200.0))
            .h(px(200.0))
            .children(self.show.then(|| tab_viewport(self.tab.clone())))
    }
}

#[gpui::test]
fn an_idle_plugin_dropping_a_viewport_releases_the_page_and_remounts_with_a_fresh_focus_watch(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    opened.settle(cx);
    let me = opened.gpui_window();
    let toggle = cx.update(|cx| {
        cx.new(|_| Toggle {
            tab: second.clone(),
            show: true,
        })
    });
    let handle = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "p",
                SlotId::WindowRoot,
                Composition::Append,
                toggle.clone().into(),
            ),
            cx,
        )
    });
    opened.settle(cx);
    let watches = |cx: &mut TestAppContext| {
        opened
            .handle
            .read_with(cx, |view, _| view.watches_page_focus(handle_of(PAGE_B)))
            .expect("the window is open")
    };
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    assert!(watches(cx));
    assert_eq!(opened.host.mounted_viewports(&opened.window), vec![second]);

    cx.update(|cx| {
        toggle.update(cx, |toggle, cx| {
            toggle.show = false;
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(
        owner_of(cx, PAGE_B),
        None,
        "the page is released without another render from Ardia"
    );
    assert!(!watches(cx), "releasing the page drops its focus watch");
    assert!(opened.host.mounted_viewports(&opened.window).is_empty());
    assert!(opened.report(cx).mounted.is_empty());

    cx.update(|cx| {
        toggle.update(cx, |toggle, cx| {
            toggle.show = true;
            cx.notify();
        })
    });
    cx.run_until_parked();
    opened.settle(cx);
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    assert!(watches(cx), "a remounted page watches its new focus handle");
    assert_eq!(opened.active(), first, "mounting never activates the tab");
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn the_stock_page_is_reserved_even_without_a_native_view(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    let first = opened.active();
    opened.settle(cx);
    let tab = first.clone();
    let handle = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "thief",
                SlotId::WindowRoot,
                Composition::Append,
                move |_, _| {
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size(px(120.0))
                        .child(tab_viewport(tab.clone()))
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    assert!(
        opened
            .bounds(cx, &format!("tab-viewport-duplicate:{first}"))
            .is_some(),
        "the stock page is reserved whether or not it has a native view"
    );
    let report = opened.report(cx);
    assert!(
        report.mounted.is_empty() && report.duplicates > 0,
        "{report:?}"
    );
    let slots = opened.host.measured_page_slots();
    assert_eq!(
        slots.iter().filter(|(tab, _)| *tab == first).count(),
        1,
        "only the stock page publishes a frame for the tab: {slots:?}"
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn content_overlay_surfaces_cut_page_holes_on_their_own(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    let first = opened.active();
    opened.settle(cx);
    assert!(opened.host.measured_page_holes_for(&first).is_empty());
    let handle = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "overlay",
                SlotId::ContentOverlay,
                Composition::Append,
                |_, _| {
                    div()
                        .debug_selector(|| "overlay-card".to_owned())
                        .absolute()
                        .top(px(20.0))
                        .left(px(30.0))
                        .w(px(120.0))
                        .h(px(60.0))
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    let card = opened
        .bounds(cx, "overlay-card")
        .expect("the overlay renders");
    let scale = opened
        .handle
        .update(cx, |_, window, _| window.scale_factor())
        .expect("the window is open") as f64;
    let holes = opened.host.measured_page_holes_for(&first);
    let page = opened
        .handle
        .read_with(cx, |view, _| view.chrome_layout().expect("a layout").page())
        .expect("the window is open");
    assert!(
        holes.iter().any(|hole| {
            (hole.frame.x - f64::from(f32::from(card.left())) * scale).abs() <= 1.0
                && (hole.frame.width - 120.0 * scale).abs() <= 2.0
                && (hole.frame.height - 60.0 * scale).abs() <= 2.0
        }),
        "the overlay cuts a hole of its own size: {holes:?} {card:?}"
    );
    assert!(
        holes
            .iter()
            .all(|hole| hole.frame.width < f64::from(page.w) * scale),
        "the hole never covers the whole page: {holes:?}"
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
    opened.settle(cx);
    assert!(opened.host.measured_page_holes_for(&first).is_empty());
}

#[gpui::test]
fn a_dock_panel_moved_from_right_to_bottom_renders_in_the_bottom_rail(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let (_, chat) = panel(cx, DockEdge::Right, "chat");
    let (_, notes) = panel(cx, DockEdge::Right, "notes");
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-tab-right-chat").is_some());
    assert!(opened.bounds(cx, "dock-rail-bottom").is_none());
    opened.act(
        cx,
        Action::Dock {
            window: opened.window.clone(),
            op: DockOp::MovePanel {
                panel: "chat".into(),
                edge: DockEdge::Bottom,
                index: 0,
            },
        },
    );
    opened.settle(cx);
    let bottom = opened
        .bounds(cx, "dock-rail-bottom")
        .expect("the moved panel opens the bottom rail");
    assert!(opened.bounds(cx, "dock-tab-bottom-chat").is_some());
    assert!(opened.bounds(cx, "dock-tab-right-chat").is_none());
    let body = opened
        .bounds(cx, "panel:chat")
        .expect("the moved panel renders");
    assert!(bottom.contains(&body.center()), "{bottom:?} {body:?}");
    assert!(
        opened.bounds(cx, "dock-tab-right-notes").is_some(),
        "the panel left behind stays on the right"
    );
    cx.update(|cx| {
        assert!(chat.dispose(cx));
        assert!(notes.dispose(cx));
    });
}

#[gpui::test]
fn safe_mode_hides_dock_panels_and_unmuting_brings_them_back(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    opened.settle(cx);
    let stock = opened.card(cx);
    let (_, chat) = panel(cx, DockEdge::Right, "chat");
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-rail-right").is_some());
    opened.visual(cx).simulate_keystrokes("ctrl-alt-shift-s");
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-rail-right").is_none());
    assert!(cx.read(|cx| chrome_slots::is_muted(SlotId::DockRight, cx)));
    assert_eq!(opened.card(cx), stock, "a muted dock gives its room back");
    cx.update(|cx| assert!(chrome_slots::set_muted(SlotId::DockRight, false, cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-rail-right").is_some());
    assert!(opened.bounds(cx, "panel:chat").is_some());
    cx.update(|cx| assert!(chat.dispose(cx)));
}

#[gpui::test]
fn dock_slot_contributions_draw_without_registered_panels(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    opened.settle(cx);
    let stock = opened.card(cx);
    let contrib = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "slot-dock",
                SlotId::DockRight,
                Composition::Replace,
                |_, _| {
                    div()
                        .debug_selector(|| "custom-dock-slot".to_owned())
                        .size_full()
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, "custom-dock-slot").is_some());
    assert!(opened.card(cx).w < stock.w);
    cx.update(|cx| assert!(contrib.dispose(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "custom-dock-slot").is_none());
    assert_eq!(opened.card(cx), stock);
}

#[gpui::test]
fn tab_viewport_renders_internal_and_new_tab_pages_in_replaced_root(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let bookmarks = opened.new_tab(cx, "ardia://bookmarks");
    let ntp = opened.new_tab(cx, "ardia://newtab");
    opened.settle(cx);
    let left = bookmarks.clone();
    let right = ntp.clone();
    let replace = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "tiler",
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, _| {
                    div()
                        .flex()
                        .flex_row()
                        .size_full()
                        .child(div().flex_1().h_full().child(tab_viewport(left.clone())))
                        .child(div().flex_1().h_full().child(tab_viewport(right.clone())))
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    let report = opened
        .handle
        .read_with(cx, |view, _| view.viewport_report())
        .expect("the window is open");
    assert_eq!(report.mounted, vec![bookmarks.clone(), ntp.clone()]);
    assert_eq!(report.live, vec![bookmarks, ntp]);
    assert!(opened.bounds(cx, "bookmarks-page").is_some());
    cx.update(|cx| assert!(replace.dispose(cx)));
}

const SUBMIT_CLEAR: &str = r##"
import { TextInput } from "ardia/widgets";
export default function Composer(_props: any, cx: any) {
  const [draft, setDraft] = cx.useState("");
  const [sent, setSent] = cx.useState("");
  return (
    <div class="flex flex-col size-full">
      <TextInput
        placeholder="Ask"
        value={draft}
        onChange={(value: string) => setDraft(value)}
        onSubmit={(value: string) => {
          setSent(value);
          setDraft("");
        }}
      />
      {sent ? <div class="h-6">{sent}</div> : null}
    </div>
  );
}
"##;

#[gpui::test]
fn text_input_widget_clears_when_submit_resets_controlled_value_while_focused(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let source = MemorySource::new();
    source.insert("composer.tsx", SUBMIT_CLEAR);
    let runtime =
        ShellRuntime::spawn(RuntimeConfig::memory(source).widgets(Arc::new(ardia_widgets())))
            .expect("the shell runtime starts");
    let spec = MountSpec::new("composer.tsx");
    let shell = cx.update(|cx| cx.new(|cx| ShellView::manual(runtime.clone(), spec, cx)));
    let root = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "composer",
                SlotId::WindowRoot,
                Composition::Replace,
                shell.clone().into(),
            ),
            cx,
        )
    });
    let pump_shell = |cx: &mut TestAppContext| {
        let deadline = Instant::now() + SHELL_TIMEOUT;
        loop {
            let live = cx.update(|cx| {
                shell.update(cx, |view, cx| {
                    view.flush(SHELL_TIMEOUT, cx);
                    view.snapshot().is_some() || view.failure().is_some()
                })
            });
            opened.settle(cx);
            if live {
                break;
            }
            assert!(Instant::now() < deadline, "the shell view never rendered");
        }
    };
    pump_shell(cx);
    let field = opened
        .bounds(cx, "shell-text-input")
        .expect("the input renders");
    opened.visual(cx).simulate_mouse_down(
        field.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    opened.visual(cx).simulate_mouse_up(
        field.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    opened.visual(cx).simulate_input("hi");
    pump_shell(cx);
    opened.visual(cx).simulate_keystrokes("enter");
    pump_shell(cx);
    opened.visual(cx).simulate_input("x");
    pump_shell(cx);
    let second_sent = cx.update(|cx| {
        shell.update(cx, |view, cx| {
            view.flush(SHELL_TIMEOUT, cx);
            view.snapshot().map(|snap| format!("{snap:?}"))
        })
    });
    opened.visual(cx).simulate_keystrokes("enter");
    pump_shell(cx);
    let after = cx
        .read(|cx| shell.read(cx).snapshot().map(|snap| format!("{snap:?}")))
        .expect("snapshot exists");
    assert!(
        after.contains("\"x\"") && !after.contains("\"hix\""),
        "second submit saw only the new text after reset: before={second_sent:?} after={after}"
    );
    cx.update(|cx| assert!(root.dispose(cx)));
    assert!(runtime.shutdown(SHELL_TIMEOUT));
}
