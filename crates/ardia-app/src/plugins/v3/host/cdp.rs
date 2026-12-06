use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Weak};

use ardia_shell::{HostModule, Signature};
use ardia_state::TabId;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::super::env::DevtoolsOp;
use super::{PluginCtx, STOPPED, number_arg, text_arg};

pub const MODULE: &str = "ardia/cdp";
pub const MAX_SESSIONS: usize = 8;

static ROUTES: LazyLock<Mutex<HashMap<i64, Weak<PluginCtx>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn owner_for(id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(id.as_bytes());
    let short: String = digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("v3.{short}")
}

pub fn route(payload: &Value) -> bool {
    let Some(session) = payload.get("session").and_then(Value::as_i64) else {
        return false;
    };
    let target = ROUTES.lock().get(&session).cloned();
    let Some(target) = target else {
        return false;
    };
    let Some(ctx) = target.upgrade() else {
        ROUTES.lock().remove(&session);
        return true;
    };
    if let Some(reason) = payload.get("closed") {
        ROUTES.lock().remove(&session);
        ctx.emit(
            MODULE,
            "detached",
            &json!({ "session": session, "reason": reason }),
        );
        return true;
    }
    let Some(method) = payload.get("method").and_then(Value::as_str) else {
        return true;
    };
    let mut event = Map::new();
    event.insert("session".into(), json!(session));
    event.insert("method".into(), json!(method));
    if payload.get("cut") == Some(&Value::Bool(true)) {
        event.insert("cut".into(), Value::Bool(true));
    } else {
        event.insert(
            "params".into(),
            payload.get("params").cloned().unwrap_or(json!({})),
        );
    }
    if let Some(child) = payload.get("sessionId").filter(|value| value.is_string()) {
        event.insert("sessionId".into(), child.clone());
    }
    ctx.emit(MODULE, "event", &Value::Object(event));
    true
}

#[derive(Default)]
struct Sessions {
    live: Mutex<HashMap<i64, String>>,
}

fn method_name(method: &str) -> bool {
    let Some((domain, name)) = method.split_once('.') else {
        return false;
    };
    let part = |text: &str| {
        text.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && text.len() <= 64
            && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    part(domain) && part(name)
}

pub fn module(ctx: &Arc<PluginCtx>) -> HostModule {
    let sessions = Arc::new(Sessions::default());
    {
        let sessions = Arc::clone(&sessions);
        let env = Arc::clone(&ctx.env);
        let owner = owner_for(&ctx.id);
        ctx.teardown.on_close(Box::new(move || {
            let open: Vec<(i64, String)> = sessions.live.lock().drain().collect();
            let mut routes = ROUTES.lock();
            for (session, _) in &open {
                routes.remove(session);
            }
            drop(routes);
            for (session, profile) in open {
                env.devtools(
                    DevtoolsOp::Close {
                        session,
                        owner: owner.clone(),
                        profile,
                    },
                    Box::new(|_| {}),
                );
            }
        }));
    }
    let attach_ctx = Arc::clone(ctx);
    let attach_sessions = Arc::clone(&sessions);
    let send_ctx = Arc::clone(ctx);
    let send_sessions = Arc::clone(&sessions);
    let detach_ctx = Arc::clone(ctx);
    let detach_sessions = Arc::clone(&sessions);
    HostModule::new(MODULE)
        .doc("Chrome DevTools Protocol sessions on tabs. Private tabs are never reachable.")
        .async_fn(
            "attach",
            Signature::new()
                .param("tabId", "string")
                .returns("Promise<{ session: number; targetId: string | null }>"),
            move |args, responder| {
                if !attach_ctx.alive() {
                    return responder.reject(STOPPED);
                }
                if attach_sessions.live.lock().len() >= MAX_SESSIONS {
                    return responder.reject(format!(
                        "a plugin keeps at most {MAX_SESSIONS} DevTools sessions"
                    ));
                }
                let tab = match text_arg(&args, 0, "tabId") {
                    Ok(tab) => TabId::new(tab),
                    Err(problem) => return responder.reject(problem),
                };
                let weak = Arc::downgrade(&attach_ctx);
                let sessions = Arc::clone(&attach_sessions);
                let env = Arc::clone(&attach_ctx.env);
                let owner = owner_for(&attach_ctx.id);
                attach_ctx.env.devtools(
                    DevtoolsOp::Open {
                        tab,
                        owner: owner.clone(),
                    },
                    Box::new(move |outcome| {
                        let opened = match outcome {
                            Ok(opened) => opened,
                            Err(problem) => return responder.reject(problem),
                        };
                        let session = opened["session"].as_i64().unwrap_or(0);
                        let profile = opened["profile"].as_str().unwrap_or_default().to_owned();
                        let alive = weak.upgrade().is_some_and(|ctx| ctx.alive());
                        if !alive {
                            env.devtools(
                                DevtoolsOp::Close {
                                    session,
                                    owner,
                                    profile,
                                },
                                Box::new(|_| {}),
                            );
                            return responder.reject(STOPPED);
                        }
                        ROUTES.lock().insert(session, weak);
                        sessions.live.lock().insert(session, profile);
                        ardia_telemetry::plugins_v3::note(
                            ardia_telemetry::plugins_v3::Event::CdpSessionOpened,
                        );
                        responder.resolve(json!({
                            "session": session,
                            "targetId": opened["targetId"].clone(),
                        }));
                    }),
                );
            },
        )
        .async_fn(
            "send",
            Signature::new()
                .param("session", "number")
                .param("method", "string")
                .param("params", "Record<string, unknown>")
                .param("sessionId", "string")
                .returns("Promise<unknown>"),
            move |args, responder| {
                let prepared = (|| -> Result<DevtoolsOp, String> {
                    let session = number_arg(&args, 0, "session")? as i64;
                    let profile = send_sessions
                        .live
                        .lock()
                        .get(&session)
                        .cloned()
                        .ok_or_else(|| format!("there's no DevTools session {session}"))?;
                    let method = text_arg(&args, 1, "method")?;
                    if !method_name(&method) {
                        return Err("method must be a DevTools method like Page.navigate".into());
                    }
                    let params = match args.get(2) {
                        None | Some(Value::Null) => None,
                        Some(value @ Value::Object(_)) => Some(value.clone()),
                        Some(_) => return Err("params must be an object".into()),
                    };
                    let child = match args.get(3) {
                        None | Some(Value::Null) => None,
                        Some(Value::String(child))
                            if (1..=128).contains(&child.len())
                                && child.chars().all(|c| c.is_ascii_alphanumeric()) =>
                        {
                            Some(child.clone())
                        }
                        Some(_) => return Err("sessionId must come from Target.attachedToTarget".into()),
                    };
                    Ok(DevtoolsOp::Send {
                        session,
                        owner: owner_for(&send_ctx.id),
                        profile,
                        method,
                        params,
                        child,
                    })
                })();
                match prepared {
                    Ok(op) => send_ctx.env.devtools(
                        op,
                        Box::new(move |outcome| match outcome {
                            Ok(value) => responder.resolve(value),
                            Err(problem) => responder.reject(problem),
                        }),
                    ),
                    Err(problem) => responder.reject(problem),
                }
            },
        )
        .async_fn(
            "detach",
            Signature::new().param("session", "number").returns("Promise<boolean>"),
            move |args, responder| {
                let session = match number_arg(&args, 0, "session") {
                    Ok(session) => session as i64,
                    Err(problem) => return responder.reject(problem),
                };
                let Some(profile) = detach_sessions.live.lock().remove(&session) else {
                    return responder.resolve(Value::Bool(false));
                };
                ROUTES.lock().remove(&session);
                detach_ctx.env.devtools(
                    DevtoolsOp::Close {
                        session,
                        owner: owner_for(&detach_ctx.id),
                        profile,
                    },
                    Box::new(move |outcome| match outcome {
                        Ok(_) => responder.resolve(Value::Bool(true)),
                        Err(problem) => responder.reject(problem),
                    }),
                );
            },
        )
        .event(
            "event",
            "{ session: number; method: string; params?: unknown; sessionId?: string; cut?: boolean }",
        )
        .event("detached", "{ session: number; reason: unknown }")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_fit_the_engine_owner_rules_and_methods_are_checked() {
        let owner = owner_for(&"x".repeat(64));
        assert!(owner.len() <= 64);
        assert!(owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'));
        assert_ne!(owner_for("a"), owner_for("b"));
        assert!(method_name("Page.navigate"));
        assert!(method_name("Runtime.evaluate"));
        assert!(!method_name("Page"));
        assert!(!method_name("Page.navigate;rm"));
        assert!(!route(
            &json!({ "session": 999_999, "method": "Page.loadEventFired" })
        ));
    }
}
