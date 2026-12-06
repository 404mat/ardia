use std::any::Any;
use std::sync::{Arc, Weak};

use ardia_state::windows::{Toast, ToastKind};
use ardia_state::{Action, BrowserState, TabId};
use serde_json::{Value, json};

use ardia_ui::UiHost as _;

use crate::coordinator::AppCoordinator;

pub type Done = Box<dyn FnOnce(Result<Value, String>) + Send>;
pub type Guard = Box<dyn Any + Send>;
pub type Watcher = Box<dyn Fn(Arc<BrowserState>) + Send + Sync>;

#[derive(Clone, Debug, PartialEq)]
pub enum DevtoolsOp {
    Open {
        tab: TabId,
        owner: String,
    },
    Send {
        session: i64,
        owner: String,
        profile: String,
        method: String,
        params: Option<Value>,
        child: Option<String>,
    },
    Close {
        session: i64,
        owner: String,
        profile: String,
    },
}

pub trait V3Env: Send + Sync {
    fn state(&self) -> Option<Arc<BrowserState>>;

    fn watch(&self, changed: Watcher) -> Option<Guard>;

    fn dispatch(&self, action: Action) -> Result<Option<TabId>, String>;

    fn control(&self, method: &str, params: Value, done: Done);

    fn devtools(&self, op: DevtoolsOp, done: Done);

    fn changed(&self);

    fn toast(&self, title: &str, message: &str);
}

pub struct CoordinatorV3Env {
    coordinator: Weak<AppCoordinator>,
}

impl CoordinatorV3Env {
    pub fn new(coordinator: Weak<AppCoordinator>) -> Self {
        CoordinatorV3Env { coordinator }
    }

    fn with<T>(&self, use_it: impl FnOnce(&Arc<AppCoordinator>) -> T) -> Option<T> {
        self.coordinator.upgrade().map(|c| use_it(&c))
    }
}

fn engine_reply(
    c: &AppCoordinator,
    service: &'static str,
    profile: String,
    args: Value,
    shape: impl FnOnce(Value) -> Result<Value, String> + 'static,
    done: Done,
) {
    let Some(engine) = c.engine() else {
        return done(Err("Ardia's engine isn't running".into()));
    };
    let reply = engine.call_service(service, &profile, &args.to_string());
    c.spawn(async move {
        done(match reply.await {
            Ok(value) => shape(value),
            Err(error) => Err(error.to_string()),
        })
    });
}

pub fn plugin_open_args(chrome_tab: i32, owner: &str) -> Value {
    json!({ "tab": chrome_tab, "owner": owner, "scope": "full", "localFiles": false })
}

fn control_failure(error: crate::ipc::ControlError) -> String {
    format!("{}: {}", error.code, error.message)
}

fn answer_control(c: &AppCoordinator, method: &str, params: Value, done: Done) {
    use crate::control_ops::table::{self, Run};
    let Some((entry, later)) = table::find(method).and_then(|entry| match &entry.run {
        Run::Later(later) => Some((entry, *later)),
        Run::Now(_) => None,
    }) else {
        return done(c.answer_control(method, &params).map_err(control_failure));
    };
    if let Err(problem) = c
        .control_admits(0, method)
        .and_then(|()| entry.checked(&params))
    {
        return done(Err(control_failure(problem)));
    }
    later(
        c,
        0,
        params,
        Box::new(move |answer| done(answer.map_err(control_failure))),
    );
}

impl V3Env for CoordinatorV3Env {
    fn state(&self) -> Option<Arc<BrowserState>> {
        self.with(|c| c.store().snapshot())
    }

    fn watch(&self, changed: Watcher) -> Option<Guard> {
        self.with(|c| {
            let subscription = c.store().subscribe(
                ardia_state::Interest::Topics(ardia_state::Topics::ALL),
                move |update| changed(Arc::clone(&update.state)),
            );
            Box::new(subscription) as Guard
        })
    }

    fn dispatch(&self, action: Action) -> Result<Option<TabId>, String> {
        self.with(|c| {
            c.store()
                .dispatch(action)
                .map(|outcome| outcome.tab)
                .map_err(|error| error.to_string())
        })
        .unwrap_or_else(|| Err("Ardia is closing".into()))
    }

    fn control(&self, method: &str, params: Value, done: Done) {
        let Some(coordinator) = self.coordinator.upgrade() else {
            return done(Err("Ardia is closing".into()));
        };
        let method = method.to_owned();
        coordinator.post(move |c| answer_control(c, &method, params, done));
    }

    fn devtools(&self, op: DevtoolsOp, done: Done) {
        let Some(coordinator) = self.coordinator.upgrade() else {
            return done(Err("Ardia is closing".into()));
        };
        coordinator.post(move |c| match op {
            DevtoolsOp::Open { tab, owner } => {
                let state = c.store().snapshot();
                let private = state
                    .tab(tab.as_str())
                    .is_none_or(|listed| listed.profile_id.is_incognito());
                if private {
                    return done(Err("DevTools can't open on a private or missing tab".into()));
                }
                let Some(target) = crate::control_ops::tab_engine::engine_tab(c, &tab) else {
                    return done(Err(format!("tab {tab} has no page open")));
                };
                let profile = target.profile.clone();
                let args = plugin_open_args(target.chrome_tab, &owner);
                engine_reply(
                    c,
                    "ac_cli_devtools_open",
                    target.profile,
                    args,
                    move |opened| {
                        let session = opened.get("session").and_then(Value::as_i64).unwrap_or(0);
                        if session == 0 {
                            return Err("the DevTools session didn't open".into());
                        }
                        Ok(json!({
                            "session": session,
                            "targetId": opened.get("targetId").cloned().unwrap_or(Value::Null),
                            "profile": profile,
                        }))
                    },
                    done,
                );
            }
            DevtoolsOp::Send {
                session,
                owner,
                profile,
                method,
                params,
                child,
            } => {
                let mut args = json!({ "session": session, "owner": owner, "method": method });
                if let Some(params) = params {
                    args["params"] = params;
                }
                if let Some(child) = child {
                    args["sessionId"] = Value::String(child);
                }
                engine_reply(
                    c,
                    "ac_cli_devtools_send",
                    profile,
                    args,
                    |reply| match crate::control_ops::devtools::size_refusal(&reply) {
                        Some(message) => Err(message),
                        None => Ok(reply),
                    },
                    done,
                );
            }
            DevtoolsOp::Close {
                session,
                owner,
                profile,
            } => {
                let args = json!({ "session": session, "owner": owner });
                engine_reply(c, "ac_cli_devtools_close", profile, args, Ok, done);
            }
        });
    }

    fn changed(&self) {
        self.with(|c| {
            c.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
            c.wake();
        });
    }

    fn toast(&self, title: &str, message: &str) {
        let text = if message.is_empty() {
            title.to_owned()
        } else {
            format!("{title}\n{message}")
        };
        self.with(|c| {
            let state = c.store().snapshot();
            let Some(window) = state
                .focus_order
                .iter()
                .find(|window| crate::plugins::eligible(&state, window))
                .cloned()
            else {
                return;
            };
            let now = ardia_state::store::now_ms();
            c.dispatch(Action::PushToast {
                window,
                toast: Toast {
                    id: now.max(0) as u64,
                    kind: ToastKind::Info,
                    message: text,
                    action: None,
                    icon: None,
                    created_at: now,
                    expires_at: Some(now + 6_000),
                },
            });
        });
    }
}
