mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use ardia_shell::{
    Coalesce, EngineLimits, ErrorKind, HostModule, MemorySource, MountSpec, Responder,
    RuntimeConfig, Signature,
};
use common::*;
use gpui::{Modifiers, TestAppContext};
use parking_lot::Mutex;
use serde_json::json;

fn engine_starts(runtime: &ardia_shell::ShellRuntime) -> u64 {
    runtime.stats().engine_starts.load(Ordering::Relaxed)
}

const PARKED_CALL: &str = r#"
import { park } from "ardia/park";
import { firstRun } from "ardia/once";
import { text } from "ardia/ui";
export default function App(props, cx) {
  const [value, setValue] = cx.useState("pending");
  const started = cx.useRef(false);
  if (!started.current) {
    started.current = true;
    park().then(setValue, (error) => setValue(`rejected ${error.message}`));
  }
  if (firstRun()) {
    const hoard = [];
    while (true) hoard.push(new Array(100000).fill(hoard.length));
  }
  return text(`value ${value}`);
}
"#;

#[gpui::test]
fn a_late_host_answer_from_a_previous_engine_never_settles_a_fresh_engines_call(
    app: &mut TestAppContext,
) {
    let parked: Arc<Mutex<Vec<Responder>>> = Arc::default();
    let shelf = parked.clone();
    let park = HostModule::new("ardia/park").async_fn(
        "park",
        Signature::new().returns("string"),
        move |_, responder| shelf.lock().push(responder),
    );
    let limits = EngineLimits {
        memory_bytes: 16 * 1024 * 1024,
        turn_budget: Duration::from_secs(5),
        ..EngineLimits::default()
    };
    let runtime = spawn(
        config(&[("parked.js", PARKED_CALL)])
            .limits(limits)
            .host_module(park)
            .host_module(once_module()),
    );
    let (view, mut cx) = open(app, &runtime, MountSpec::new("parked.js"));
    let (kind, message) = failure(&view, &mut cx).expect("the first engine ran out of memory");
    assert_eq!(kind, ErrorKind::OutOfMemory, "{message}");
    assert_eq!(parked.lock().len(), 1);
    view.update(&mut cx, |view, cx| view.reload(cx));
    wait_for_text(&view, &mut cx, "value pending");
    assert_eq!(engine_starts(&runtime), 2);
    assert_eq!(parked.lock().len(), 2);
    let stale = parked.lock().remove(0);
    stale.resolve(json!("stale"));
    settle(&view, &mut cx);
    settle(&view, &mut cx);
    assert_eq!(view_texts(&view, &mut cx), vec!["value pending"]);
    let fresh = parked.lock().remove(0);
    fresh.resolve(json!("fresh"));
    wait_for_text(&view, &mut cx, "value fresh");
}

const RENDER_TIME_STATE: &str = r#"
import { text } from "ardia/ui";
export default function App(props, cx) {
  const [phase, setPhase] = cx.useState("first");
  const [later, setLater] = cx.useState("waiting");
  if (phase === "first") setPhase("second");
  const queued = cx.useRef(false);
  if (!queued.current) {
    queued.current = true;
    Promise.resolve().then(() => setLater("microtask"));
  }
  return text(`${phase} ${later}`);
}
"#;

const SELF_INVALIDATING: &str = r#"
import { text } from "ardia/ui";
let renders = 0;
export default function App(props, cx) {
  renders += 1;
  cx.notify();
  return text(`renders ${renders}`);
}
"#;

#[gpui::test]
fn state_raised_during_render_commits_in_the_same_turn_and_self_invalidation_is_bounded(
    app: &mut TestAppContext,
) {
    let runtime = spawn(config(&[
        ("render_state.js", RENDER_TIME_STATE),
        ("spin.js", SELF_INVALIDATING),
    ]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("render_state.js"));
    assert_eq!(view_texts(&view, &mut cx), vec!["second microtask"]);
    let (spin, mut spin_cx) = open(app, &runtime, MountSpec::new("spin.js"));
    let before = runtime.stats().js_renders();
    settle(&spin, &mut spin_cx);
    let rendered = runtime.stats().js_renders() - before;
    assert!(
        (1..=ardia_shell::runtime::MAX_CASCADE_RENDERS as u64).contains(&rendered),
        "{rendered} renders in one turn"
    );
    assert!(failure(&spin, &mut spin_cx).is_none());
    assert!(
        view_texts(&spin, &mut spin_cx)
            .first()
            .is_some_and(|text| text.starts_with("renders "))
    );
}

const COUNTER: &str = r#"
import { div, text } from "ardia/ui";
export default function Counter(props, cx) {
  const [count, setCount] = cx.useState(0);
  return div().class("size-full").onClick(() => setCount((n) => n + 1)).child(text(`count ${count}`));
}
"#;

#[gpui::test]
fn stale_events_from_an_earlier_mount_never_reach_a_reloaded_view(app: &mut TestAppContext) {
    let runtime = spawn(config(&[("counter.js", COUNTER)]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("counter.js"));
    let first = snapshot(&view, &mut cx).unwrap();
    let handler = click_handler(&first).unwrap();
    let id = view_id(&view, &mut cx);
    view.update(&mut cx, |view, cx| view.reload(cx));
    wait_for(&view, &mut cx, "the remount", |view| {
        view.snapshot()
            .is_some_and(|snapshot| snapshot.generation > first.generation)
    });
    assert!(runtime.dispatch(id, first.generation, handler, &json!({})));
    settle(&view, &mut cx);
    assert_eq!(view_texts(&view, &mut cx), vec!["count 0"]);
    let current = snapshot(&view, &mut cx).unwrap();
    let handler = click_handler(&current).unwrap();
    assert!(runtime.dispatch(id, current.generation, handler, &json!({})));
    wait_for_text(&view, &mut cx, "count 1");
}

const GATED_MOVES: &str = r#"
import { hold, record } from "ardia/gate";
import { div } from "ardia/ui";
export default function App() {
  return div().class("size-full")
    .onClick(() => hold())
    .onMouseMove((payload) => record(payload.x));
}
"#;

#[gpui::test]
fn pointer_floods_coalesce_per_handler_and_still_commit(app: &mut TestAppContext) {
    let (entered_tx, entered_rx): (Sender<()>, Receiver<()>) = channel();
    let (release_tx, release_rx): (Sender<()>, Receiver<()>) = channel();
    let entered = Mutex::new(entered_tx);
    let release = Mutex::new(release_rx);
    let moves = Arc::new(AtomicU64::new(0));
    let last = Arc::new(AtomicU64::new(0));
    let (moves_seen, last_seen) = (moves.clone(), last.clone());
    let gate = HostModule::new("ardia/gate")
        .sync_fn("hold", Signature::new(), move |_| {
            let _ = entered.lock().send(());
            let _ = release.lock().recv_timeout(Duration::from_secs(20));
            Ok(json!(null))
        })
        .sync_fn("record", Signature::new(), move |args| {
            moves_seen.fetch_add(1, Ordering::SeqCst);
            let x = args.first().and_then(|value| value.as_u64()).unwrap_or(0);
            last_seen.store(x, Ordering::SeqCst);
            Ok(json!(null))
        });
    let limits = EngineLimits {
        turn_budget: Duration::from_secs(20),
        ..EngineLimits::default()
    };
    let runtime = spawn(
        config(&[("gated.js", GATED_MOVES)])
            .limits(limits)
            .host_module(gate),
    );
    let (view, mut cx) = open(app, &runtime, MountSpec::new("gated.js"));
    let snapshot = snapshot(&view, &mut cx).unwrap();
    let root = &snapshot.nodes[0];
    let click = root.handlers.click.unwrap();
    let mouse_move = root.handlers.mouse_move.unwrap();
    let id = view_id(&view, &mut cx);
    assert!(runtime.dispatch(id, snapshot.generation, click, &json!({})));
    entered_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("the click handler is holding the worker");
    let sink = runtime.event_sink(id);
    let flood: u64 = 1000;
    for x in 0..flood {
        sink.send_coalesced(
            snapshot.generation,
            mouse_move,
            &json!({ "x": x }),
            Coalesce::Latest,
        );
    }
    release_tx.send(()).unwrap();
    settle(&view, &mut cx);
    assert_eq!(
        last.load(Ordering::SeqCst),
        flood - 1,
        "the latest move wins"
    );
    let delivered = moves.load(Ordering::SeqCst);
    let batches = flood.div_ceil(ardia_shell::runtime::MAX_BATCH as u64) + 1;
    assert!(
        (1..=batches).contains(&delivered),
        "{delivered} of {flood} moves reached JS"
    );
    assert!(failure(&view, &mut cx).is_none());
}

#[gpui::test]
fn reload_rereads_edited_sources_after_load_and_render_failures(app: &mut TestAppContext) {
    let sources =
        Arc::new(MemorySource::new().with("main.js", r#"throw new Error("broken at load");"#));
    let runtime = spawn(RuntimeConfig::new(sources.clone()));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("main.js"));
    let (_, message) = failure(&view, &mut cx).expect("the module failed to load");
    assert!(message.contains("broken at load"), "{message}");
    let click_reload = |cx: &mut gpui::VisualTestContext| {
        let reload = cx
            .debug_bounds("shell-reload")
            .expect("the error card shows a Reload button");
        cx.simulate_click(reload.center(), Modifiers::none());
    };
    sources.insert(
        "main.js",
        r#"export default () => { throw new Error("broken in render"); };"#,
    );
    click_reload(&mut cx);
    wait_for(&view, &mut cx, "the render failure", |view| {
        view.failure()
            .is_some_and(|failure| failure.error.message.contains("broken in render"))
    });
    sources.insert(
        "main.js",
        r#"import { label } from "./part.js"; import { text } from "ardia/ui"; export default () => text(label);"#,
    );
    sources.insert("part.js", r#"export const label = "fixed v1";"#);
    click_reload(&mut cx);
    wait_for_text(&view, &mut cx, "fixed v1");
    sources.insert("part.js", r#"export const label = "fixed v2";"#);
    view.update(&mut cx, |view, cx| view.reload(cx));
    wait_for_text(&view, &mut cx, "fixed v2");
    assert_eq!(engine_starts(&runtime), 1);
}

const SUBSCRIBER: &str = r#"
import { tick, seen } from "ardia/feed";
import { View, text } from "ardia/ui";
export default class Subscriber extends View {
  constructor(props, cx) {
    super(props, cx);
    tick.on((n) => seen("constructor", n));
  }
  render(cx) {
    const subscribed = cx.useRef(false);
    if (!subscribed.current) {
      subscribed.current = true;
      tick.on((n) => seen("render", n));
    }
    return text("listening");
  }
}
"#;

#[gpui::test]
fn host_event_subscriptions_die_with_their_view(app: &mut TestAppContext) {
    let deliveries = Arc::new(AtomicU64::new(0));
    let counter = deliveries.clone();
    let feed = HostModule::new("ardia/feed")
        .event("tick", "number")
        .sync_fn("seen", Signature::new(), move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(json!(null))
        });
    let runtime = spawn(config(&[("subscriber.js", SUBSCRIBER)]).host_module(feed));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("subscriber.js"));
    assert_eq!(view_texts(&view, &mut cx), vec!["listening"]);
    let emitter = runtime.emitter("ardia/feed", "tick").unwrap();
    assert!(emitter.emit(&json!(1)));
    settle(&view, &mut cx);
    assert_eq!(deliveries.load(Ordering::SeqCst), 2);
    view.update(&mut cx, |view, cx| view.reload(cx));
    wait_for_text(&view, &mut cx, "listening");
    assert!(emitter.emit(&json!(2)));
    settle(&view, &mut cx);
    assert_eq!(deliveries.load(Ordering::SeqCst), 4);
    runtime.unmount(view_id(&view, &mut cx));
    assert!(emitter.emit(&json!(3)));
    settle(&view, &mut cx);
    assert_eq!(deliveries.load(Ordering::SeqCst), 4);
}

const ICONS: &str = r#"
import { v_flex, svg, img, text } from "ardia/ui";
export default function Icons(props, cx) {
  const [clicks, setClicks] = cx.useState(0);
  const bump = () => setClicks((n) => n + 1);
  const target = props.target === "img"
    ? img(props.src).class("flex-1 w-full hover:opacity-50").onClick(bump)
    : svg("icons/close.svg").class("flex-1 w-full text-accent active:opacity-50").onClick(bump);
  return v_flex().size_full().child(text(`clicks ${clicks}`)).child(target);
}
"#;

#[gpui::test]
fn svg_and_image_nodes_take_clicks_and_styles(app: &mut TestAppContext) {
    let runtime = spawn(config(&[("icons.js", ICONS)]));
    for props in [
        json!({ "target": "svg" }),
        json!({ "target": "img", "src": "brand/logo.png" }),
        json!({ "target": "img", "src": "https://tracker.example/pixel.png" }),
    ] {
        let (view, mut cx) = open(
            app,
            &runtime,
            MountSpec::new("icons.js").props(props.clone()),
        );
        assert_eq!(view_texts(&view, &mut cx), vec!["clicks 0"], "{props}");
        let snapshot = snapshot(&view, &mut cx).unwrap();
        let target = snapshot.nodes.last().unwrap();
        assert!(target.handlers.click.is_some(), "{props}");
        assert!(snapshot.style(target).is_some(), "{props}");
        click_center(&mut cx);
        wait_for_text(&view, &mut cx, "clicks 1");
    }
}

const KEYED: &str = r#"
function Row(props: { label: string }) {
  return <div class="p-1">{props.label}</div>;
}
export default function List() {
  return (
    <div>
      {["a", "b"].map((label) => <Row key={`row-${label}`} label={label} />)}
      <Row key={7} label="seven" />
    </div>
  );
}
"#;

#[gpui::test]
fn jsx_keys_survive_function_components(app: &mut TestAppContext) {
    let runtime = spawn(config(&[("keyed.tsx", KEYED)]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("keyed.tsx"));
    let snapshot = snapshot(&view, &mut cx).unwrap();
    let keys: Vec<String> = snapshot
        .nodes
        .iter()
        .filter_map(|node| node.key.as_ref().map(|key| key.to_string()))
        .collect();
    assert_eq!(keys, vec!["row-a", "row-b", "7"]);
}

#[gpui::test]
fn script_errors_that_mention_memory_never_poison_the_engine(app: &mut TestAppContext) {
    let plain = r#"export default () => { throw new Error("not out of memory"); };"#;
    let spoofed = r#"
export default () => {
  const error = new Error("out of memory");
  error.name = "InternalError";
  throw error;
};
"#;
    let runtime = spawn(config(&[
        ("plain.js", plain),
        ("spoofed.js", spoofed),
        (
            "healthy.js",
            r#"import { text } from "ardia/ui"; export default () => text("healthy");"#,
        ),
    ]));
    for file in ["plain.js", "spoofed.js"] {
        let (view, mut cx) = open(app, &runtime, MountSpec::new(file));
        let (kind, message) = failure(&view, &mut cx).expect("the view threw");
        assert_eq!(kind, ErrorKind::Exception, "{file}: {message}");
        assert!(message.contains("out of memory"), "{message}");
    }
    let (healthy, mut healthy_cx) = open(app, &runtime, MountSpec::new("healthy.js"));
    assert_eq!(view_texts(&healthy, &mut healthy_cx), vec!["healthy"]);
    assert_eq!(engine_starts(&runtime), 1);
}
