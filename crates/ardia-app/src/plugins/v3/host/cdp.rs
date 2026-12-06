use std::collections::HashMap;
use std::sync::{Arc, Weak};

use ardia_shell::{HostModule, Responder, Signature};
use ardia_state::TabId;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::super::env::DevtoolsOp;
use super::{PluginCtx, STOPPED, number_arg, text_arg};

pub const MODULE: &str = "ardia/cdp";
pub const MAX_SESSIONS: usize = 8;

pub fn owner_for(id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(id.as_bytes());
    let short: String = digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("v3.{short}")
}

#[derive(Default)]
pub struct Routes {
    live: Mutex<HashMap<i64, Weak<PluginCtx>>>,
}

impl Routes {
    fn insert(&self, session: i64, ctx: Weak<PluginCtx>) {
        self.live.lock().insert(session, ctx);
    }

    fn remove(&self, session: i64) {
        self.live.lock().remove(&session);
    }

    pub fn route(&self, payload: &Value) -> bool {
        let Some(session) = payload.get("session").and_then(Value::as_i64) else {
            return false;
        };
        let target = self.live.lock().get(&session).cloned();
        let Some(target) = target else {
            return false;
        };
        let Some(ctx) = target.upgrade() else {
            self.remove(session);
            return true;
        };
        if let Some(reason) = payload.get("closed") {
            self.remove(session);
            ctx.cdp.forget(session);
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
}

#[derive(Default)]
struct Book {
    live: HashMap<i64, String>,
    opening: usize,
}

#[derive(Default)]
pub struct Sessions {
    book: Mutex<Book>,
}

impl Sessions {
    fn reserve(&self) -> bool {
        let mut book = self.book.lock();
        if book.live.len() + book.opening >= MAX_SESSIONS {
            return false;
        }
        book.opening += 1;
        true
    }

    fn settle(&self, opened: Option<(i64, String)>, alive: impl FnOnce() -> bool) -> bool {
        let mut book = self.book.lock();
        book.opening = book.opening.saturating_sub(1);
        let Some((session, profile)) = opened else {
            return false;
        };
        if !alive() {
            return false;
        }
        book.live.insert(session, profile);
        true
    }

    pub fn profile(&self, session: i64) -> Option<String> {
        self.book.lock().live.get(&session).cloned()
    }

    fn forget(&self, session: i64) -> Option<String> {
        self.book.lock().live.remove(&session)
    }

    fn drain(&self) -> Vec<(i64, String)> {
        self.book.lock().live.drain().collect()
    }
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

fn close_quietly(ctx: &PluginCtx, session: i64, profile: String) {
    ctx.env.devtools(
        DevtoolsOp::Close {
            session,
            owner: owner_for(&ctx.id),
            profile,
        },
        Box::new(|_| {}),
    );
}

fn attach(ctx: &Arc<PluginCtx>, args: &[Value], responder: Responder) {
    if !ctx.alive() {
        return responder.reject(STOPPED);
    }
    let tab = match text_arg(args, 0, "tabId") {
        Ok(tab) => TabId::new(tab),
        Err(problem) => return responder.reject(problem),
    };
    if !ctx.cdp.reserve() {
        return responder.reject(format!(
            "a plugin keeps at most {MAX_SESSIONS} DevTools sessions"
        ));
    }
    let weak = Arc::downgrade(ctx);
    let opener = Arc::clone(ctx);
    ctx.env.devtools(
        DevtoolsOp::Open {
            tab,
            owner: owner_for(&ctx.id),
        },
        Box::new(move |outcome| {
            let opened = match outcome {
                Ok(opened) => opened,
                Err(problem) => {
                    opener.cdp.settle(None, || false);
                    return responder.reject(problem);
                }
            };
            let session = opened["session"].as_i64().unwrap_or(0);
            let profile = opened["profile"].as_str().unwrap_or_default().to_owned();
            let kept = opener.cdp.settle(Some((session, profile.clone())), || {
                if !opener.alive() {
                    return false;
                }
                opener.cdp_routes.insert(session, weak);
                true
            });
            if !kept {
                close_quietly(&opener, session, profile);
                return responder.reject(STOPPED);
            }
            ardia_telemetry::plugins_v3::note(ardia_telemetry::plugins_v3::Event::CdpSessionOpened);
            responder.resolve(json!({
                "session": session,
                "targetId": opened["targetId"].clone(),
            }));
        }),
    );
}

fn prepared_send(ctx: &PluginCtx, args: &[Value]) -> Result<DevtoolsOp, String> {
    let session = number_arg(args, 0, "session")? as i64;
    let profile = ctx
        .cdp
        .profile(session)
        .ok_or_else(|| format!("there's no DevTools session {session}"))?;
    let method = text_arg(args, 1, "method")?;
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
        owner: owner_for(&ctx.id),
        profile,
        method,
        params,
        child,
    })
}

fn settled(responder: Responder) -> super::super::env::Done {
    Box::new(move |outcome| match outcome {
        Ok(value) => responder.resolve(value),
        Err(problem) => responder.reject(problem),
    })
}

pub fn module(ctx: &Arc<PluginCtx>) -> HostModule {
    {
        let weak = Arc::downgrade(ctx);
        ctx.teardown.on_close(Box::new(move || {
            let Some(ctx) = weak.upgrade() else {
                return;
            };
            for (session, profile) in ctx.cdp.drain() {
                ctx.cdp_routes.remove(session);
                close_quietly(&ctx, session, profile);
            }
        }));
    }
    let attach_ctx = Arc::clone(ctx);
    let send_ctx = Arc::clone(ctx);
    let detach_ctx = Arc::clone(ctx);
    HostModule::new(MODULE)
        .doc("Chrome DevTools Protocol sessions on tabs. Private tabs are never reachable.")
        .async_fn(
            "attach",
            Signature::new()
                .param("tabId", "string")
                .returns("{ session: number; targetId: string | null }"),
            move |args, responder| attach(&attach_ctx, &args, responder),
        )
        .async_fn(
            "send",
            Signature::new()
                .param("session", "number")
                .param("method", "string")
                .param("params", "Record<string, unknown>")
                .param("sessionId", "string")
                .returns("unknown"),
            move |args, responder| match prepared_send(&send_ctx, &args) {
                Ok(op) => send_ctx.env.devtools(op, settled(responder)),
                Err(problem) => responder.reject(problem),
            },
        )
        .async_fn(
            "detach",
            Signature::new().param("session", "number").returns("boolean"),
            move |args, responder| {
                let session = match number_arg(&args, 0, "session") {
                    Ok(session) => session as i64,
                    Err(problem) => return responder.reject(problem),
                };
                let Some(profile) = detach_ctx.cdp.forget(session) else {
                    return responder.resolve(Value::Bool(false));
                };
                detach_ctx.cdp_routes.remove(session);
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
        assert!(
            !Routes::default()
                .route(&json!({ "session": 999_999, "method": "Page.loadEventFired" }))
        );
    }

    fn held(sessions: &Sessions) -> usize {
        let book = sessions.book.lock();
        book.live.len() + book.opening
    }

    #[test]
    fn reserved_slots_cap_concurrent_opens_and_a_failed_open_gives_its_slot_back() {
        let sessions = Sessions::default();
        for _ in 0..MAX_SESSIONS {
            assert!(sessions.reserve());
        }
        assert!(!sessions.reserve(), "pending opens count against the cap");
        assert!(!sessions.settle(None, || true));
        assert!(sessions.reserve(), "a failed open frees its slot");
        assert!(sessions.settle(Some((7, "p".into())), || true));
        assert_eq!(held(&sessions), MAX_SESSIONS);
        assert!(!sessions.settle(Some((8, "p".into())), || false));
        assert_eq!(held(&sessions), MAX_SESSIONS - 1);
        assert_eq!(sessions.forget(7), Some("p".into()));
        assert_eq!(held(&sessions), MAX_SESSIONS - 2);
    }
}
