use ardia_state::BrowserState;
use ardia_state::actions::Action;
use ardia_state::model::Orientation;
use ardia_state::splits::{SplitSlot, SplitView};
use ardia_state::{SplitId, TabId};
use serde_json::{Value, json};

use super::kit::{ANY_WINDOW, bad, didnt, expect, now, shown, tab_of, window_of};
use super::old;
use super::table::{Run, SocketMethod};
use crate::control_methods::eligible_kind;
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

fn number(n: f64) -> Value {
    ardia_state::json::js_number(n)
}

fn split_row(v: &SplitView) -> Value {
    let panes: Vec<Value> = v
        .slots
        .iter()
        .map(|slot| match slot {
            SplitSlot::Pane { size, tab_id } => json!({ "size": number(*size), "tab": tab_id }),
            SplitSlot::Stack {
                size,
                stack,
                stack_sizes,
            } => json!({
                "size": number(*size),
                "stack": stack,
                "stackSizes": [number(stack_sizes[0]), number(stack_sizes[1])],
            }),
        })
        .collect();
    json!({
        "id": v.id,
        "window": v.window_id,
        "orientation": v.orientation.key(),
        "tabs": v.tab_ids(),
        "panes": panes,
    })
}

fn split_arg(state: &BrowserState, value: Option<&Value>) -> Result<SplitView, ControlError> {
    value
        .and_then(Value::as_str)
        .and_then(|id| state.splits.get(&SplitId::new(id)))
        .filter(|v| eligible_kind(state, v.window_id.as_str()).is_some())
        .map(|v| (**v).clone())
        .ok_or_else(|| {
            ControlError::new("no_window", format!("There's no split {}.", shown(value)))
        })
}

fn row_of(c: &AppCoordinator, split: &SplitId) -> Result<Value, ControlError> {
    now(c)
        .splits
        .get(split)
        .map(|v| split_row(v))
        .ok_or_else(|| didnt(format!("split {split} is gone.")))
}

fn act(c: &AppCoordinator, action: Action) -> Result<ardia_state::actions::Outcome, ControlError> {
    c.dispatch_action(action).map_err(|e| didnt(e.to_string()))
}

fn list(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let only = match p.get("window") {
        Some(w) => Some(window_of(&s, Some(w), ANY_WINDOW)?.id.clone()),
        None => None,
    };
    Ok(Value::Array(
        s.splits
            .values()
            .filter(|v| eligible_kind(&s, v.window_id.as_str()).is_some())
            .filter(|v| only.as_ref().is_none_or(|w| v.window_id == *w))
            .map(|v| split_row(v))
            .collect(),
    ))
}

fn create(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let listed = p
        .get("tabs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let tabs = listed
        .iter()
        .map(|t| tab_of(&s, Some(t)))
        .collect::<Result<Vec<_>, _>>()?;
    let windows: std::collections::HashSet<_> = tabs.iter().map(|t| &t.window_id).collect();
    if windows.len() != 1 {
        return Err(bad("A split's tabs are in one window."));
    }
    let ids: Vec<TabId> = tabs.iter().map(|t| t.id.clone()).collect();
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    if unique.len() != ids.len() {
        return Err(bad("A tab can be in a split once."));
    }
    if let Some((tab, split)) = ids
        .iter()
        .find_map(|t| s.split_of(t.as_str()).map(|v| (t, v.id.clone())))
    {
        return Err(bad(format!("Tab {tab} is already in split {split}.")));
    }
    let orientation = match p.get("orientation").and_then(Value::as_str) {
        Some("vertical") => Orientation::Vertical,
        _ => Orientation::Horizontal,
    };
    let made = act(
        c,
        Action::SplitTabs {
            tabs: ids.clone(),
            orientation,
        },
    )?;
    let made = made
        .split
        .or_else(|| now(c).split_of(ids[0].as_str()).map(|v| v.id.clone()));
    let Some(made) = made else {
        return Err(didnt("the split wasn't made."));
    };
    row_of(c, &made)
}

fn separate(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let v = split_arg(&now(c), p.get("split"))?;
    act(
        c,
        Action::Unsplit {
            split: v.id.clone(),
        },
    )?;
    expect(
        !now(c).splits.contains_key(&v.id),
        format!("split {} is still there.", v.id),
    )?;
    Ok(json!({ "ok": true }))
}

fn remove_tab(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let t = tab_of(&s, p.get("tab"))?;
    if s.split_of(t.id.as_str()).is_none() {
        return Err(bad(format!("Tab {} isn't in a split.", t.id)));
    }
    act(c, Action::RemoveFromSplit { tab: t.id.clone() })?;
    expect(
        now(c).split_of(t.id.as_str()).is_none(),
        format!("tab {} is still in its split.", t.id),
    )?;
    Ok(json!({ "ok": true }))
}

fn resize(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let v = split_arg(&now(c), p.get("split"))?;
    let sizes: Vec<f64> = p
        .get("sizes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .collect();
    if sizes.len() != v.slots.len() {
        return Err(bad(format!("Split {} has {} panes.", v.id, v.slots.len())));
    }
    let total: f64 = sizes.iter().sum();
    if !sizes
        .iter()
        .map(|n| n / total)
        .all(|n| n.is_finite() && n > 0.0)
    {
        return Err(bad(
            "sizes must be positive numbers whose shares are all above zero.",
        ));
    }
    act(
        c,
        Action::ResizeSplit {
            split: v.id.clone(),
            sizes,
        },
    )?;
    row_of(c, &v.id)
}

fn flip(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let v = split_arg(&now(c), p.get("split"))?;
    act(
        c,
        Action::ReverseSplit {
            split: v.id.clone(),
        },
    )?;
    row_of(c, &v.id)
}

fn set_orientation(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let v = split_arg(&now(c), p.get("split"))?;
    if p.get("orientation").and_then(Value::as_str) != Some(v.orientation.key()) {
        act(
            c,
            Action::FlipSplit {
                split: v.id.clone(),
            },
        )?;
    }
    row_of(c, &v.id)
}

pub const METHODS: &[SocketMethod] = &[
    SocketMethod {
        name: "splits.list",
        mutates: false,
        description: "Split views and their panes",
        params: || old::params("splits.list"),
        result: "[split]",
        run: Run::Now(list),
        wait: None,
    },
    SocketMethod {
        name: "splits.create",
        mutates: true,
        description: "Show tabs of one window side by side",
        params: || old::params("splits.create"),
        result: "split",
        run: Run::Now(create),
        wait: None,
    },
    SocketMethod {
        name: "splits.separate",
        mutates: true,
        description: "End a split view; its tabs stay open",
        params: || old::params("splits.separate"),
        result: "{ok}",
        run: Run::Now(separate),
        wait: None,
    },
    SocketMethod {
        name: "splits.removeTab",
        mutates: true,
        description: "Take one tab out of its split view",
        params: || old::params("splits.removeTab"),
        result: "{ok}",
        run: Run::Now(remove_tab),
        wait: None,
    },
    SocketMethod {
        name: "splits.resize",
        mutates: true,
        description: "Set the panes' sizes (any positive numbers; they're made proportional)",
        params: || old::params("splits.resize"),
        result: "split",
        run: Run::Now(resize),
        wait: None,
    },
    SocketMethod {
        name: "splits.flip",
        mutates: true,
        description: "Reverse the panes' order",
        params: || old::params("splits.flip"),
        result: "split",
        run: Run::Now(flip),
        wait: None,
    },
    SocketMethod {
        name: "splits.setOrientation",
        mutates: true,
        description: "Side by side or stacked",
        params: || old::params("splits.setOrientation"),
        result: "split",
        run: Run::Now(set_orientation),
        wait: None,
    },
];
