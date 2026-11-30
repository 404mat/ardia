use ardia_state::actions::Action;
use serde_json::{Value, json};

use super::kit::{ANY_WINDOW, bad, didnt, expect, now, refused, tab_of, window_of};
use super::old;
use super::table::{Run, SocketMethod};
use crate::control_methods::{eligible_tab, shown_page};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

fn list(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    Ok(Value::Array(
        s.window_order
            .iter()
            .filter_map(|w| s.window(w.as_str()))
            .filter_map(|w| {
                let peek = w.chrome.peek.as_ref()?;
                let source = peek.source_tab_id.as_ref()?;
                let t = s.tab(peek.tab_id.as_str())?;
                if !eligible_tab(&s, source.as_str()) {
                    return None;
                }
                let (url, title) = shown_page(t);
                Some(json!({
                    "source": source,
                    "tab": peek.tab_id,
                    "window": t.window_id,
                    "url": url,
                    "title": title,
                }))
            })
            .collect(),
    ))
}

fn open(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let source = tab_of(&s, p.get("tab"))?;
    let url = match crate::control_ops::openable_url(
        p.get("url").and_then(Value::as_str).unwrap_or_default(),
    ) {
        Ok(url) if url.is_empty() => return Err(refused("Peek shows a page, not a New Tab.")),
        Ok(url) => url,
        Err(problem) => return Err(refused(problem)),
    };
    c.dispatch_action(Action::OpenPeek {
        window: source.window_id.clone(),
        url,
        source: Some(source.id.clone()),
    })
    .map_err(|_| didnt("the peek didn't open."))?;
    let after = now(c);
    let tab = after
        .window(source.window_id.as_str())
        .and_then(|w| w.chrome.peek.clone())
        .filter(|peek| peek.source_tab_id.as_ref() == Some(&source.id))
        .map(|peek| peek.tab_id);
    let Some(tab) = tab else {
        return Err(didnt("the peek didn't open."));
    };
    Ok(json!({ "source": source.id, "tab": tab }))
}

fn close(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let t = tab_of(&s, p.get("tab"))?;
    let has_peek = s
        .window(t.window_id.as_str())
        .and_then(|w| w.chrome.peek.as_ref())
        .is_some_and(|peek| peek.source_tab_id.as_ref() == Some(&t.id));
    if !has_peek {
        return Err(bad(format!("Tab {} has no peek.", t.id)));
    }
    c.dispatch_action(Action::ClosePeek {
        window: t.window_id.clone(),
    })
    .map_err(|e| didnt(e.to_string()))?;
    Ok(json!({ "ok": true }))
}

fn to_tab(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let w = window_of(&now(c), p.get("window"), ANY_WINDOW)?;
    let missing = format!("window {} has no peek shown.", w.id);
    let Some(peek) = w.chrome.peek.clone() else {
        return Err(didnt(missing));
    };
    c.dispatch_action(Action::PromotePeek {
        window: w.id.clone(),
    })
    .map_err(|_| didnt(&missing))?;
    let kept = now(c)
        .tab(peek.tab_id.as_str())
        .is_some_and(|t| !t.live.peek);
    expect(kept, missing)?;
    Ok(json!({ "tab": peek.tab_id }))
}

pub const METHODS: &[SocketMethod] = &[
    SocketMethod {
        name: "peek.list",
        mutates: false,
        description: "Open peeks: the tab each was opened from and the page it shows",
        params: || old::params("peek.list"),
        result: "[{source, tab, window, url, title}]",
        run: Run::Now(list),
        wait: None,
    },
    SocketMethod {
        name: "peek.open",
        mutates: true,
        description: "Peek a page over a tab",
        params: || old::params("peek.open"),
        result: "{source, tab}",
        run: Run::Now(open),
        wait: None,
    },
    SocketMethod {
        name: "peek.close",
        mutates: true,
        description: "Close the peek over a tab",
        params: || old::params("peek.close"),
        result: "{ok}",
        run: Run::Now(close),
        wait: None,
    },
    SocketMethod {
        name: "peek.toTab",
        mutates: true,
        description: "Keep the peek shown in a window as a tab",
        params: || old::params("peek.toTab"),
        result: "{tab}",
        run: Run::Now(to_tab),
        wait: None,
    },
];
