use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use serde_json::Value as JsonValue;

use crate::engine::{CallId, Epoch, ErrorKind, ScriptError};
use crate::runtime::HostLink;

thread_local! {
    static ACTIVE_CALL: Cell<Option<(Epoch, CallId)>> = const { Cell::new(None) };
}

struct ActiveCallGuard(Option<(Epoch, CallId)>);

impl ActiveCallGuard {
    fn enter(epoch: Epoch, call: CallId) -> Self {
        Self(ACTIVE_CALL.with(|active| active.replace(Some((epoch, call)))))
    }
}

impl Drop for ActiveCallGuard {
    fn drop(&mut self) {
        ACTIVE_CALL.with(|active| active.set(self.0));
    }
}

pub(crate) fn drop_panic_payload(payload: Box<dyn std::any::Any + Send>) {
    if let Err(nested) = catch_unwind(AssertUnwindSafe(move || drop(payload))) {
        std::mem::forget(nested);
    }
}

pub(crate) fn with_safe_stamp<T, R>(
    stamp: Option<&(impl Fn() -> Option<T> + ?Sized)>,
    send: impl FnOnce(Option<T>) -> R,
) -> R {
    let (stamp, payload) = match stamp {
        Some(stamp) => match catch_unwind(AssertUnwindSafe(stamp)) {
            Ok(stamp) => (stamp, None),
            Err(payload) => (None, Some(payload)),
        },
        None => (None, None),
    };
    let result = send(stamp);
    if let Some(payload) = payload {
        drop_panic_payload(payload);
    }
    result
}

pub const BUILTIN_MODULES: &[&str] = &["ardia/ui", "ardia/ui/jsx-runtime", "ardia/widgets"];

pub type SyncHostFn = Arc<dyn Fn(Vec<JsonValue>) -> Result<JsonValue, String> + Send + Sync>;
pub type AsyncHostFn = Arc<dyn Fn(Vec<JsonValue>, Responder) + Send + Sync>;

#[derive(Clone)]
pub enum HostExportKind {
    Sync(SyncHostFn),
    Async(AsyncHostFn),
    Event,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Signature {
    pub params: Vec<(String, String)>,
    pub returns: String,
}

impl Signature {
    pub fn new() -> Self {
        Self {
            params: Vec::new(),
            returns: "void".to_owned(),
        }
    }

    pub fn param(mut self, name: impl Into<String>, ts_type: impl Into<String>) -> Self {
        self.params.push((name.into(), ts_type.into()));
        self
    }

    pub fn opt_param(mut self, name: impl Into<String>, ts_type: impl Into<String>) -> Self {
        let mut name = name.into();
        if !name.ends_with('?') {
            name.push('?');
        }
        self.params.push((name, ts_type.into()));
        self
    }

    pub fn returns(mut self, ts_type: impl Into<String>) -> Self {
        self.returns = ts_type.into();
        self
    }
}

#[derive(Clone)]
pub struct HostExport {
    pub name: String,
    pub kind: HostExportKind,
    pub signature: Signature,
}

#[derive(Clone)]
pub struct HostModule {
    pub name: String,
    pub doc: Option<String>,
    pub exports: Vec<HostExport>,
    on_load: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl HostModule {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            doc: None,
            exports: Vec::new(),
            on_load: None,
        }
    }

    pub fn on_first_load(mut self, start: impl FnOnce() + Send + 'static) -> Self {
        let start = Mutex::new(Some(start));
        self.on_load = Some(Arc::new(move || {
            let start = start.lock().take();
            if let Some(start) = start {
                start();
            }
        }));
        self
    }

    pub(crate) fn load(&self) -> String {
        if let Some(on_load) = &self.on_load {
            on_load();
        }
        self.js_source()
    }

    pub fn doc(mut self, text: impl Into<String>) -> Self {
        self.doc = Some(text.into());
        self
    }

    pub fn sync_fn(
        mut self,
        name: impl Into<String>,
        signature: Signature,
        function: impl Fn(Vec<JsonValue>) -> Result<JsonValue, String> + Send + Sync + 'static,
    ) -> Self {
        self.exports.push(HostExport {
            name: name.into(),
            kind: HostExportKind::Sync(Arc::new(function)),
            signature,
        });
        self
    }

    pub fn async_fn(
        mut self,
        name: impl Into<String>,
        signature: Signature,
        function: impl Fn(Vec<JsonValue>, Responder) + Send + Sync + 'static,
    ) -> Self {
        self.exports.push(HostExport {
            name: name.into(),
            kind: HostExportKind::Async(Arc::new(function)),
            signature,
        });
        self
    }

    pub fn event(mut self, name: impl Into<String>, payload_ts: impl Into<String>) -> Self {
        self.exports.push(HostExport {
            name: name.into(),
            kind: HostExportKind::Event,
            signature: Signature::new().param("payload", payload_ts),
        });
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        let name = self.name.as_str();
        if name.is_empty()
            || name.len() > 128
            || name.starts_with(['.', '/'])
            || name.contains(['\\', ':', '\0', '"', '\''])
            || name.chars().any(char::is_whitespace)
        {
            return Err(format!(
                "host module name {name:?} is not a bare module specifier"
            ));
        }
        if BUILTIN_MODULES.contains(&name) {
            return Err(format!(
                "host module name {name:?} is reserved by ardia-shell"
            ));
        }
        let mut seen = HashMap::new();
        for export in &self.exports {
            if !is_identifier(&export.name) {
                return Err(format!(
                    "{name}: export {:?} is not a valid JavaScript identifier",
                    export.name
                ));
            }
            if seen.insert(export.name.as_str(), ()).is_some() {
                return Err(format!(
                    "{name}: export {:?} is declared twice",
                    export.name
                ));
            }
        }
        Ok(())
    }

    pub fn js_source(&self) -> String {
        let module = json_string(&self.name);
        let mut prefix = String::from("__ardia_h");
        while self
            .exports
            .iter()
            .any(|export| export.name.starts_with(&prefix))
        {
            prefix.push('_');
        }
        let bridge = format!("{prefix}b");
        let mut source = format!("const {bridge} = globalThis.__ardiaHost;\n");
        for (index, export) in self.exports.iter().enumerate() {
            let name = &export.name;
            let local = format!("{prefix}{index}");
            let call = json_string(name);
            let _ = match export.kind {
                HostExportKind::Sync(_) => writeln!(
                    source,
                    "function {local}(...args) {{ return {bridge}.callSync({module}, {call}, args); }}\nexport {{ {local} as {name} }};"
                ),
                HostExportKind::Async(_) => writeln!(
                    source,
                    "function {local}(...args) {{ return {bridge}.callAsync({module}, {call}, args); }}\nexport {{ {local} as {name} }};"
                ),
                HostExportKind::Event => writeln!(
                    source,
                    "const {local} = {bridge}.event({module}, {call});\nexport {{ {local} as {name} }};"
                ),
            };
        }
        source
    }
}

pub fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned())
}

const RESERVED: &[&str] = &[
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_' || first == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
        && name.len() <= 128
        && !RESERVED.contains(&name)
}

pub struct HostRegistry {
    modules: Vec<HostModule>,
    by_name: HashMap<String, usize>,
}

impl HostRegistry {
    pub fn new(modules: Vec<HostModule>) -> Result<Self, ScriptError> {
        let mut by_name = HashMap::new();
        for (index, module) in modules.iter().enumerate() {
            module
                .validate()
                .map_err(|message| ScriptError::new(ErrorKind::Link, message))?;
            if by_name.insert(module.name.clone(), index).is_some() {
                return Err(ScriptError::new(
                    ErrorKind::Link,
                    format!("host module {:?} is registered twice", module.name),
                ));
            }
        }
        Ok(Self { modules, by_name })
    }

    pub fn empty() -> Self {
        Self {
            modules: Vec::new(),
            by_name: HashMap::new(),
        }
    }

    pub fn modules(&self) -> &[HostModule] {
        &self.modules
    }

    pub fn get(&self, name: &str) -> Option<&HostModule> {
        self.by_name.get(name).map(|index| &self.modules[*index])
    }

    fn export(&self, module: &str, name: &str) -> Option<&HostExport> {
        self.get(module)?
            .exports
            .iter()
            .find(|item| item.name == name)
    }

    pub fn call_sync(&self, module: &str, name: &str, args_json: &str) -> String {
        let outcome = match self.export(module, name).map(|export| &export.kind) {
            Some(HostExportKind::Sync(function)) => match parse_args(args_json) {
                Ok(args) => catch_unwind(AssertUnwindSafe(|| function(args)))
                    .unwrap_or_else(|_| Err(format!("{module}.{name} panicked in the host"))),
                Err(error) => Err(error),
            },
            _ => Err(format!(
                "{module}.{name} is not a synchronous host function"
            )),
        };
        encode_outcome(outcome)
    }

    pub fn call_async(
        &self,
        epoch: Epoch,
        call: CallId,
        module: &str,
        name: &str,
        args_json: &str,
        link: &HostLink,
    ) {
        match self.export(module, name).map(|export| &export.kind) {
            Some(HostExportKind::Async(function)) => match parse_args(args_json) {
                Ok(args) => {
                    let function = function.clone();
                    let label: Arc<str> = Arc::from(format!("{module}.{name}"));
                    let settled = Arc::new(AtomicBool::new(false));
                    let responder = Responder::new(
                        epoch,
                        call,
                        link.clone(),
                        Arc::clone(&label),
                        Arc::clone(&settled),
                    );
                    let _active = ActiveCallGuard::enter(epoch, call);
                    if let Err(payload) =
                        catch_unwind(AssertUnwindSafe(move || function(args, responder)))
                    {
                        settle_once(
                            &settled,
                            link,
                            epoch,
                            call,
                            Err(format!("{label} panicked in the host")),
                        );
                        drop_panic_payload(payload);
                    }
                }
                Err(error) => {
                    link.settle(epoch, call, Err(error));
                }
            },
            _ => {
                link.settle(
                    epoch,
                    call,
                    Err(format!(
                        "{module}.{name} is not an asynchronous host function"
                    )),
                );
            }
        }
    }
}

pub const MAX_HOST_ARGS_BYTES: usize = 16 * 1024 * 1024 + 64 * 1024;

fn parse_args(args_json: &str) -> Result<Vec<JsonValue>, String> {
    if args_json.len() > MAX_HOST_ARGS_BYTES {
        return Err(format!(
            "arguments exceed the {MAX_HOST_ARGS_BYTES}-byte limit"
        ));
    }
    serde_json::from_str::<Vec<JsonValue>>(args_json)
        .map_err(|error| format!("arguments are not JSON-serialisable: {error}"))
}

fn encode_outcome(outcome: Result<JsonValue, String>) -> String {
    let wrapped = match outcome {
        Ok(value) => serde_json::json!({ "v": value }),
        Err(message) => serde_json::json!({ "e": message }),
    };
    serde_json::to_string(&wrapped).unwrap_or_else(|_| "{\"e\":\"unencodable result\"}".to_owned())
}

fn settle_once(
    settled: &AtomicBool,
    link: &HostLink,
    epoch: Epoch,
    call: CallId,
    outcome: Result<String, String>,
) {
    if !settled.swap(true, Ordering::AcqRel) {
        let _active = ActiveCallGuard::enter(epoch, call);
        link.settle(epoch, call, outcome);
    }
}

pub struct Responder {
    epoch: Epoch,
    call: CallId,
    link: HostLink,
    label: Arc<str>,
    settled: Arc<AtomicBool>,
}

impl Responder {
    fn new(
        epoch: Epoch,
        call: CallId,
        link: HostLink,
        label: Arc<str>,
        settled: Arc<AtomicBool>,
    ) -> Self {
        Self {
            epoch,
            call,
            link,
            label,
            settled,
        }
    }

    pub fn resolve(self, value: JsonValue) {
        let encoded = serde_json::to_string(&value).unwrap_or_else(|_| "null".to_owned());
        settle_once(
            &self.settled,
            &self.link,
            self.epoch,
            self.call,
            Ok(encoded),
        );
    }

    pub fn reject(self, message: impl Into<String>) {
        let message = message.into();
        settle_once(
            &self.settled,
            &self.link,
            self.epoch,
            self.call,
            Err(message),
        );
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        if !self.settled.swap(true, Ordering::AcqRel) {
            let own_panic = std::thread::panicking()
                && ACTIVE_CALL.with(|active| {
                    active
                        .get()
                        .is_none_or(|current| current == (self.epoch, self.call))
                });
            let _active = ActiveCallGuard::enter(self.epoch, self.call);
            let outcome = if own_panic {
                Err(format!("{} panicked in the host", self.label))
            } else {
                Err("the host dropped this call without answering".to_owned())
            };
            self.link.settle(self.epoch, self.call, outcome);
        }
    }
}

#[derive(Clone)]
pub struct HostEmitter {
    module: Arc<str>,
    event: Arc<str>,
    link: HostLink,
}

impl HostEmitter {
    pub(crate) fn new(module: &str, event: &str, link: HostLink) -> Self {
        Self {
            module: Arc::from(module),
            event: Arc::from(event),
            link,
        }
    }

    pub fn emit(&self, payload: &JsonValue) -> bool {
        let encoded = serde_json::to_string(payload).unwrap_or_else(|_| "null".to_owned());
        self.link.emit(&self.module, &self.event, encoded)
    }

    pub fn emit_waiting(
        &self,
        payload: &JsonValue,
        give_up: std::time::Instant,
        wanted: &dyn Fn() -> bool,
        keep_waiting: &dyn Fn() -> bool,
    ) -> crate::runtime::Emitted {
        let encoded = serde_json::to_string(payload).unwrap_or_else(|_| "null".to_owned());
        self.link.emit_waiting(
            &self.module,
            &self.event,
            encoded,
            give_up,
            wanted,
            keep_waiting,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_rejects_bad_names() {
        assert!(HostModule::new("ardia/ui").validate().is_err());
        assert!(HostModule::new("./x").validate().is_err());
        assert!(
            HostModule::new("ok")
                .sync_fn("default", Signature::new(), |_| Ok(JsonValue::Null))
                .validate()
                .is_err()
        );
        assert!(
            HostModule::new("ok")
                .event("a b", "number")
                .validate()
                .is_err()
        );
        assert!(
            HostModule::new("ok")
                .event("tick", "number")
                .event("tick", "number")
                .validate()
                .is_err()
        );
        assert!(
            HostModule::new("ardia/test")
                .event("tick", "number")
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn sync_calls_encode_values_errors_and_panics() {
        let registry = HostRegistry::new(vec![
            HostModule::new("m")
                .sync_fn("add", Signature::new(), |args| {
                    let sum: f64 = args.iter().filter_map(JsonValue::as_f64).sum();
                    Ok(serde_json::json!(sum))
                })
                .sync_fn("fail", Signature::new(), |_| Err("nope".to_owned()))
                .sync_fn("boom", Signature::new(), |_| panic!("host bug")),
        ])
        .unwrap();
        assert_eq!(registry.call_sync("m", "add", "[1,2]"), r#"{"v":3.0}"#);
        assert_eq!(registry.call_sync("m", "fail", "[]"), r#"{"e":"nope"}"#);
        assert!(registry.call_sync("m", "boom", "[]").contains("panicked"));
        assert!(
            registry
                .call_sync("m", "missing", "[]")
                .contains("not a synchronous")
        );
    }

    #[test]
    fn generated_source_exports_every_declared_name() {
        let module = HostModule::new("ardia/test")
            .sync_fn("add", Signature::new(), |_| Ok(JsonValue::Null))
            .async_fn("later", Signature::new(), |_, responder| {
                responder.resolve(JsonValue::Null)
            })
            .event("tick", "number");
        let source = module.js_source();
        assert!(source.contains(" as add };"), "{source}");
        assert!(source.contains(" as later };"), "{source}");
        assert!(source.contains(" as tick };"), "{source}");
    }

    #[test]
    fn async_calls_settle_once_across_panics_drops_and_answers() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc::channel;
        use std::time::Duration;

        use crate::loader::MemorySource;
        use crate::runtime::{RuntimeConfig, ShellRuntime};

        struct PanickingMessage;

        #[allow(clippy::fallible_impl_from)]
        impl From<PanickingMessage> for String {
            fn from(_: PanickingMessage) -> Self {
                panic!("reject message conversion panicked");
            }
        }

        let counting = Arc::new(AtomicBool::new(false));
        let queued_during_call = Arc::new(AtomicUsize::new(0));
        let panic_next_stamp = Arc::new(AtomicBool::new(false));
        let stored_responder = Arc::new(Mutex::new(None::<Responder>));
        let reentrant_drops = Arc::new(AtomicUsize::new(0));
        let (done_tx, done_rx) = channel::<JsonValue>();
        let done_tx = Mutex::new(done_tx);

        let (release_tx, release_rx) = channel::<()>();
        let release_tx = Mutex::new(Some(release_tx));
        let release_rx = Mutex::new(Some(release_rx));
        let late_handle = Arc::new(Mutex::new(None::<std::thread::JoinHandle<()>>));
        let late_handle_for_fn = Arc::clone(&late_handle);
        let bg_handles = Arc::new(Mutex::new(Vec::<std::thread::JoinHandle<()>>::new()));
        let bg_handles_drop = Arc::clone(&bg_handles);
        let bg_handles_boom = Arc::clone(&bg_handles);
        let bg_handles_early = Arc::clone(&bg_handles);

        let counting_stamp = Arc::clone(&counting);
        let queued_stamp = Arc::clone(&queued_during_call);
        let panic_stamp = Arc::clone(&panic_next_stamp);
        let panic_arm_reentrant = Arc::clone(&panic_next_stamp);
        let panic_arm_direct = Arc::clone(&panic_next_stamp);
        let stored_for_stamp = Arc::clone(&stored_responder);
        let stored_for_reentrant = Arc::clone(&stored_responder);
        let stored_for_reentrant_panic = Arc::clone(&stored_responder);
        let reentrant_drops_stamp = Arc::clone(&reentrant_drops);
        let counting_start = Arc::clone(&counting);
        let queued_start = Arc::clone(&queued_during_call);
        let counting_stop = Arc::clone(&counting);
        let queued_stop = Arc::clone(&queued_during_call);

        let module = HostModule::new("m")
            .event("tick", "number")
            .sync_fn("beginCount", Signature::new(), move |_| {
                queued_start.store(0, Ordering::Release);
                counting_start.store(true, Ordering::Release);
                Ok(JsonValue::Null)
            })
            .sync_fn("endCount", Signature::new(), move |_| {
                counting_stop.store(false, Ordering::Release);
                Ok(serde_json::json!(queued_stop.load(Ordering::Acquire)))
            })
            .sync_fn("joinLate", Signature::new(), move |_| {
                if let Some(tx) = release_tx.lock().take() {
                    let _ = tx.send(());
                }
                if let Some(handle) = late_handle.lock().take() {
                    let _ = handle.join();
                }
                Ok(JsonValue::Null)
            })
            .sync_fn("report", Signature::new(), move |args| {
                let _ = done_tx
                    .lock()
                    .send(args.into_iter().next().unwrap_or(JsonValue::Null));
                Ok(JsonValue::Null)
            })
            .async_fn("ok", Signature::new(), |_, responder| {
                responder.resolve(serde_json::json!("answered"));
            })
            .async_fn("refuse", Signature::new(), |_, responder| {
                responder.reject("host refused");
            })
            .async_fn("dropped", Signature::new(), |_, _responder| {})
            .async_fn("boom", Signature::new(), |_, _responder| {
                panic!("async host bug");
            })
            .async_fn("settleThenBoom", Signature::new(), |_, responder| {
                responder.resolve(serde_json::json!("before panic"));
                panic!("cleanup bug");
            })
            .async_fn("rejectIntoBoom", Signature::new(), |_, responder| {
                responder.reject(PanickingMessage);
            })
            .async_fn("bgDrop", Signature::new(), move |_, responder| {
                let handle = std::thread::spawn(move || {
                    let _held = responder;
                });
                bg_handles_drop.lock().push(handle);
            })
            .async_fn("bgBoom", Signature::new(), move |_, responder| {
                let handle = std::thread::spawn(move || {
                    let _held = responder;
                    panic!("background async host bug");
                });
                bg_handles_boom.lock().push(handle);
            })
            .async_fn("moveThenBoom", Signature::new(), move |_, responder| {
                let rx = release_rx.lock().take().unwrap();
                let handle = std::thread::spawn(move || {
                    let _ = rx.recv();
                    responder.resolve(serde_json::json!("late answer"));
                });
                *late_handle_for_fn.lock() = Some(handle);
                panic!("moved then panicked");
            })
            .async_fn(
                "moveAnswerThenBoom",
                Signature::new(),
                move |_, responder| {
                    let (answered_tx, answered_rx) = channel::<()>();
                    let handle = std::thread::spawn(move || {
                        responder.resolve(serde_json::json!("early answer"));
                        let _ = answered_tx.send(());
                    });
                    let _ = answered_rx.recv();
                    bg_handles_early.lock().push(handle);
                    panic!("answered on background then panicked");
                },
            )
            .async_fn(
                "reentrantDropInStamp",
                Signature::new(),
                move |_, responder| {
                    *stored_for_reentrant.lock() = Some(responder);
                    panic!("stored then panicked");
                },
            )
            .async_fn(
                "reentrantDropAndPanicInStamp",
                Signature::new(),
                move |_, responder| {
                    *stored_for_reentrant_panic.lock() = Some(responder);
                    panic_arm_reentrant.store(true, Ordering::Release);
                    panic!("stored then panicked with stamp panic");
                },
            );

        let source = MemorySource::new();
        source.insert(
            "app.js",
            r#"
import { beginCount, endCount, joinLate, report, ok, refuse, dropped, boom, settleThenBoom, rejectIntoBoom, bgDrop, bgBoom, moveThenBoom, moveAnswerThenBoom, reentrantDropInStamp, reentrantDropAndPanicInStamp } from "m";

async function runCase(fn, after) {
  beginCount();
  try {
    const value = await fn();
    if (after) after();
    const count = endCount();
    return { ok: true, value, count };
  } catch (error) {
    if (after) after();
    const count = endCount();
    return { ok: false, error: error.message, count };
  }
}

(async () => {
  report({
    ok: await runCase(ok),
    refuse: await runCase(refuse),
    dropped: await runCase(dropped),
    boom: await runCase(boom),
    settleThenBoom: await runCase(settleThenBoom),
    rejectIntoBoom: await runCase(rejectIntoBoom),
    bgDrop: await runCase(bgDrop),
    bgBoom: await runCase(bgBoom),
    moveThenBoom: await runCase(moveThenBoom, joinLate),
    moveAnswerThenBoom: await runCase(moveAnswerThenBoom),
    reentrantDropInStamp: await runCase(reentrantDropInStamp),
    reentrantDropAndPanicInStamp: await runCase(reentrantDropAndPanicInStamp),
  });
})();
"#,
        );

        let runtime = ShellRuntime::spawn(RuntimeConfig::memory(source).host_module(module).carry(
            move || {
                if counting_stamp.load(Ordering::Acquire) {
                    queued_stamp.fetch_add(1, Ordering::AcqRel);
                }
                if let Some(responder) = stored_for_stamp.lock().take() {
                    drop(responder);
                    reentrant_drops_stamp.fetch_add(1, Ordering::AcqRel);
                }
                if panic_stamp.swap(false, Ordering::AcqRel) {
                    panic!("transient stamp hook panic");
                }
                None
            },
            |_, run| run(),
        ))
        .unwrap();
        runtime
            .load_blocking("app.js", Duration::from_secs(30))
            .unwrap();
        let results = done_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        for handle in bg_handles.lock().drain(..) {
            let _ = handle.join();
        }

        let direct_link = runtime.emitter("m", "tick").unwrap().link;
        let direct_registry = HostRegistry::new(vec![HostModule::new("m").async_fn(
            "ok",
            Signature::new(),
            |_, responder| {
                responder.resolve(JsonValue::Null);
            },
        )])
        .unwrap();
        queued_during_call.store(0, Ordering::Release);
        counting.store(true, Ordering::Release);
        panic_arm_direct.store(true, Ordering::Release);
        direct_registry.call_async(99, 1, "m", "ok", "not-json", &direct_link);
        assert_eq!(queued_during_call.load(Ordering::Acquire), 1);
        assert!(!panic_arm_direct.load(Ordering::Acquire));

        queued_during_call.store(0, Ordering::Release);
        panic_arm_direct.store(true, Ordering::Release);
        direct_registry.call_async(99, 2, "m", "missing", "[]", &direct_link);
        counting.store(false, Ordering::Release);
        assert_eq!(queued_during_call.load(Ordering::Acquire), 1);
        assert!(!panic_arm_direct.load(Ordering::Acquire));

        assert!(runtime.shutdown(Duration::from_secs(30)));
        assert_eq!(reentrant_drops.load(Ordering::Acquire), 2);

        assert_eq!(
            results["ok"],
            serde_json::json!({ "ok": true, "value": "answered", "count": 1 })
        );
        assert_eq!(
            results["refuse"],
            serde_json::json!({ "ok": false, "error": "host refused", "count": 1 })
        );
        assert_eq!(
            results["dropped"],
            serde_json::json!({
                "ok": false,
                "error": "the host dropped this call without answering",
                "count": 1
            })
        );
        assert_eq!(
            results["boom"],
            serde_json::json!({
                "ok": false,
                "error": "m.boom panicked in the host",
                "count": 1
            })
        );
        assert_eq!(
            results["settleThenBoom"],
            serde_json::json!({
                "ok": true,
                "value": "before panic",
                "count": 1
            })
        );
        assert_eq!(
            results["rejectIntoBoom"],
            serde_json::json!({
                "ok": false,
                "error": "m.rejectIntoBoom panicked in the host",
                "count": 1
            })
        );
        assert_eq!(
            results["bgDrop"],
            serde_json::json!({
                "ok": false,
                "error": "the host dropped this call without answering",
                "count": 1
            })
        );
        assert_eq!(
            results["bgBoom"],
            serde_json::json!({
                "ok": false,
                "error": "m.bgBoom panicked in the host",
                "count": 1
            })
        );
        assert_eq!(
            results["moveThenBoom"],
            serde_json::json!({
                "ok": false,
                "error": "m.moveThenBoom panicked in the host",
                "count": 1
            })
        );
        assert_eq!(
            results["moveAnswerThenBoom"],
            serde_json::json!({
                "ok": true,
                "value": "early answer",
                "count": 1
            })
        );
        assert_eq!(
            results["reentrantDropInStamp"],
            serde_json::json!({
                "ok": false,
                "error": "m.reentrantDropInStamp panicked in the host",
                "count": 1
            })
        );
        assert_eq!(
            results["reentrantDropAndPanicInStamp"],
            serde_json::json!({
                "ok": false,
                "error": "m.reentrantDropAndPanicInStamp panicked in the host",
                "count": 1
            })
        );
    }

    #[test]
    fn async_calls_still_settle_when_carry_stamp_always_panics() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc::channel;
        use std::time::Duration;

        use crate::loader::MemorySource;
        use crate::runtime::{RuntimeConfig, ShellRuntime};

        let counting = Arc::new(AtomicBool::new(false));
        let queued_during_call = Arc::new(AtomicUsize::new(0));
        let stamp_panics = Arc::new(AtomicUsize::new(0));
        let (done_tx, done_rx) = channel::<JsonValue>();
        let done_tx = Mutex::new(done_tx);

        let (release_tx, release_rx) = channel::<()>();
        let release_tx = Mutex::new(Some(release_tx));
        let release_rx = Mutex::new(Some(release_rx));
        let late_handle = Arc::new(Mutex::new(None::<std::thread::JoinHandle<()>>));
        let late_handle_for_fn = Arc::clone(&late_handle);
        let bg_handles = Arc::new(Mutex::new(Vec::<std::thread::JoinHandle<()>>::new()));
        let bg_handles_drop = Arc::clone(&bg_handles);
        let bg_handles_boom = Arc::clone(&bg_handles);

        let counting_stamp = Arc::clone(&counting);
        let queued_stamp = Arc::clone(&queued_during_call);
        let stamp_panics_hook = Arc::clone(&stamp_panics);
        let counting_start = Arc::clone(&counting);
        let queued_start = Arc::clone(&queued_during_call);
        let counting_stop = Arc::clone(&counting);
        let queued_stop = Arc::clone(&queued_during_call);

        let module = HostModule::new("m")
            .sync_fn("beginCount", Signature::new(), move |_| {
                queued_start.store(0, Ordering::Release);
                counting_start.store(true, Ordering::Release);
                Ok(JsonValue::Null)
            })
            .sync_fn("endCount", Signature::new(), move |_| {
                counting_stop.store(false, Ordering::Release);
                Ok(serde_json::json!(queued_stop.load(Ordering::Acquire)))
            })
            .sync_fn("joinLate", Signature::new(), move |_| {
                if let Some(tx) = release_tx.lock().take() {
                    let _ = tx.send(());
                }
                if let Some(handle) = late_handle.lock().take() {
                    let _ = handle.join();
                }
                Ok(JsonValue::Null)
            })
            .sync_fn("report", Signature::new(), move |args| {
                let _ = done_tx
                    .lock()
                    .send(args.into_iter().next().unwrap_or(JsonValue::Null));
                Ok(JsonValue::Null)
            })
            .async_fn("ok", Signature::new(), |_, responder| {
                responder.resolve(serde_json::json!("answered"));
            })
            .async_fn("refuse", Signature::new(), |_, responder| {
                responder.reject("host refused");
            })
            .async_fn("dropped", Signature::new(), |_, _responder| {})
            .async_fn("boom", Signature::new(), |_, _responder| {
                panic!("async host bug");
            })
            .async_fn("settleThenBoom", Signature::new(), |_, responder| {
                responder.resolve(serde_json::json!("before panic"));
                panic!("cleanup bug");
            })
            .async_fn("bgDrop", Signature::new(), move |_, responder| {
                let handle = std::thread::spawn(move || {
                    let _held = responder;
                });
                bg_handles_drop.lock().push(handle);
            })
            .async_fn("bgBoom", Signature::new(), move |_, responder| {
                let handle = std::thread::spawn(move || {
                    let _held = responder;
                    panic!("background async host bug");
                });
                bg_handles_boom.lock().push(handle);
            })
            .async_fn("moveThenBoom", Signature::new(), move |_, responder| {
                let rx = release_rx.lock().take().unwrap();
                let handle = std::thread::spawn(move || {
                    let _ = rx.recv();
                    responder.resolve(serde_json::json!("late answer"));
                });
                *late_handle_for_fn.lock() = Some(handle);
                panic!("moved then panicked");
            });

        let source = MemorySource::new();
        source.insert(
            "app.js",
            r#"
import { beginCount, endCount, joinLate, report, ok, refuse, dropped, boom, settleThenBoom, bgDrop, bgBoom, moveThenBoom } from "m";

async function runCase(fn, after) {
  beginCount();
  try {
    const value = await fn();
    if (after) after();
    const count = endCount();
    return { ok: true, value, count };
  } catch (error) {
    if (after) after();
    const count = endCount();
    return { ok: false, error: error.message, count };
  }
}

(async () => {
  report({
    ok: await runCase(ok),
    refuse: await runCase(refuse),
    dropped: await runCase(dropped),
    boom: await runCase(boom),
    settleThenBoom: await runCase(settleThenBoom),
    bgDrop: await runCase(bgDrop),
    bgBoom: await runCase(bgBoom),
    moveThenBoom: await runCase(moveThenBoom, joinLate),
  });
})();
"#,
        );

        let runtime = ShellRuntime::spawn(RuntimeConfig::memory(source).host_module(module).carry(
            move || {
                if counting_stamp.load(Ordering::Acquire) {
                    queued_stamp.fetch_add(1, Ordering::AcqRel);
                }
                stamp_panics_hook.fetch_add(1, Ordering::AcqRel);
                panic!("persistent stamp hook panic");
            },
            |_, run| run(),
        ))
        .unwrap();
        runtime
            .load_blocking("app.js", Duration::from_secs(30))
            .unwrap();
        let results = done_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        for handle in bg_handles.lock().drain(..) {
            let _ = handle.join();
        }
        assert!(runtime.shutdown(Duration::from_secs(30)));
        assert!(stamp_panics.load(Ordering::Acquire) >= 8);

        assert_eq!(
            results["ok"],
            serde_json::json!({ "ok": true, "value": "answered", "count": 1 })
        );
        assert_eq!(
            results["refuse"],
            serde_json::json!({ "ok": false, "error": "host refused", "count": 1 })
        );
        assert_eq!(
            results["dropped"],
            serde_json::json!({
                "ok": false,
                "error": "the host dropped this call without answering",
                "count": 1
            })
        );
        assert_eq!(
            results["boom"],
            serde_json::json!({
                "ok": false,
                "error": "m.boom panicked in the host",
                "count": 1
            })
        );
        assert_eq!(
            results["settleThenBoom"],
            serde_json::json!({
                "ok": true,
                "value": "before panic",
                "count": 1
            })
        );
        assert_eq!(
            results["bgDrop"],
            serde_json::json!({
                "ok": false,
                "error": "the host dropped this call without answering",
                "count": 1
            })
        );
        assert_eq!(
            results["bgBoom"],
            serde_json::json!({
                "ok": false,
                "error": "m.bgBoom panicked in the host",
                "count": 1
            })
        );
        assert_eq!(
            results["moveThenBoom"],
            serde_json::json!({
                "ok": false,
                "error": "m.moveThenBoom panicked in the host",
                "count": 1
            })
        );
    }

    #[test]
    fn panic_on_drop_payload_during_unwind_does_not_abort() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc::channel;
        use std::time::Duration;

        use crate::loader::MemorySource;
        use crate::runtime::{RuntimeConfig, ShellRuntime};

        const CHILD_ENV: &str = "ARDIA_SHELL_PANIC_ON_DROP_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            let exe = std::env::current_exe().unwrap();
            let output = std::process::Command::new(exe)
                .env(CHILD_ENV, "1")
                .args([
                    "--exact",
                    "host_module::tests::panic_on_drop_payload_during_unwind_does_not_abort",
                    "--nocapture",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "child exited {:?}\nstdout:\n{}\nstderr:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            return;
        }

        struct PanicOnDrop;

        impl Drop for PanicOnDrop {
            fn drop(&mut self) {
                panic!("panic payload destructor panicked");
            }
        }

        let counting = Arc::new(AtomicBool::new(false));
        let queued_during_call = Arc::new(AtomicUsize::new(0));
        let stamp_panics = Arc::new(AtomicUsize::new(0));
        let (done_tx, done_rx) = channel::<JsonValue>();
        let done_tx = Mutex::new(done_tx);

        let (release_tx, release_rx) = channel::<()>();
        let release_tx = Mutex::new(Some(release_tx));
        let release_rx = Mutex::new(Some(release_rx));
        let late_handle = Arc::new(Mutex::new(None::<std::thread::JoinHandle<()>>));
        let late_handle_for_fn = Arc::clone(&late_handle);
        let bg_handles = Arc::new(Mutex::new(Vec::<std::thread::JoinHandle<()>>::new()));
        let bg_handles_boom = Arc::clone(&bg_handles);

        let counting_stamp = Arc::clone(&counting);
        let queued_stamp = Arc::clone(&queued_during_call);
        let stamp_panics_hook = Arc::clone(&stamp_panics);
        let counting_start = Arc::clone(&counting);
        let queued_start = Arc::clone(&queued_during_call);
        let counting_stop = Arc::clone(&counting);
        let queued_stop = Arc::clone(&queued_during_call);

        let module = HostModule::new("m")
            .sync_fn("beginCount", Signature::new(), move |_| {
                queued_start.store(0, Ordering::Release);
                counting_start.store(true, Ordering::Release);
                Ok(JsonValue::Null)
            })
            .sync_fn("endCount", Signature::new(), move |_| {
                counting_stop.store(false, Ordering::Release);
                Ok(serde_json::json!(queued_stop.load(Ordering::Acquire)))
            })
            .sync_fn("joinLate", Signature::new(), move |_| {
                if let Some(tx) = release_tx.lock().take() {
                    let _ = tx.send(());
                }
                if let Some(handle) = late_handle.lock().take()
                    && let Err(payload) = handle.join()
                {
                    std::mem::forget(payload);
                }
                Ok(JsonValue::Null)
            })
            .sync_fn("report", Signature::new(), move |args| {
                let _ = done_tx
                    .lock()
                    .send(args.into_iter().next().unwrap_or(JsonValue::Null));
                Ok(JsonValue::Null)
            })
            .async_fn("ok", Signature::new(), |_, responder| {
                responder.resolve(serde_json::json!("answered"));
            })
            .async_fn("boom", Signature::new(), |_, _responder| {
                std::panic::panic_any(PanicOnDrop);
            })
            .async_fn("bgBoom", Signature::new(), move |_, responder| {
                let handle = std::thread::spawn(move || {
                    let _held = responder;
                    std::panic::panic_any(PanicOnDrop);
                });
                bg_handles_boom.lock().push(handle);
            })
            .async_fn("moveThenBoom", Signature::new(), move |_, responder| {
                let rx = release_rx.lock().take().unwrap();
                let handle = std::thread::spawn(move || {
                    let _ = rx.recv();
                    responder.resolve(serde_json::json!("late answer"));
                });
                *late_handle_for_fn.lock() = Some(handle);
                std::panic::panic_any(PanicOnDrop);
            });

        let source = MemorySource::new();
        source.insert(
            "app.js",
            r#"
import { beginCount, endCount, joinLate, report, ok, boom, bgBoom, moveThenBoom } from "m";

async function runCase(fn, after) {
  beginCount();
  try {
    const value = await fn();
    if (after) after();
    const count = endCount();
    return { ok: true, value, count };
  } catch (error) {
    if (after) after();
    const count = endCount();
    return { ok: false, error: error.message, count };
  }
}

(async () => {
  report({
    ok: await runCase(ok),
    boom: await runCase(boom),
    bgBoom: await runCase(bgBoom),
    moveThenBoom: await runCase(moveThenBoom, joinLate),
  });
})();
"#,
        );

        let runtime = ShellRuntime::spawn(RuntimeConfig::memory(source).host_module(module).carry(
            move || {
                if counting_stamp.load(Ordering::Acquire) {
                    queued_stamp.fetch_add(1, Ordering::AcqRel);
                }
                stamp_panics_hook.fetch_add(1, Ordering::AcqRel);
                std::panic::panic_any(PanicOnDrop);
            },
            |_, run| run(),
        ))
        .unwrap();
        runtime
            .load_blocking("app.js", Duration::from_secs(30))
            .unwrap();
        let results = done_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        for handle in bg_handles.lock().drain(..) {
            if let Err(payload) = handle.join() {
                std::mem::forget(payload);
            }
        }
        assert!(runtime.shutdown(Duration::from_secs(30)));
        assert!(stamp_panics.load(Ordering::Acquire) >= 4);

        assert_eq!(
            results["ok"],
            serde_json::json!({ "ok": true, "value": "answered", "count": 1 })
        );
        assert_eq!(
            results["boom"],
            serde_json::json!({
                "ok": false,
                "error": "m.boom panicked in the host",
                "count": 1
            })
        );
        assert_eq!(
            results["bgBoom"],
            serde_json::json!({
                "ok": false,
                "error": "m.bgBoom panicked in the host",
                "count": 1
            })
        );
        assert_eq!(
            results["moveThenBoom"],
            serde_json::json!({
                "ok": false,
                "error": "m.moveThenBoom panicked in the host",
                "count": 1
            })
        );
    }

    #[test]
    fn exhaustive_state_space_of_concurrent_responder_settlement() {
        use std::sync::Barrier;
        use std::sync::mpsc::{Receiver, channel};

        use crate::runtime::{Queued, WorkerMsg};

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum ResponderAction {
            Resolve,
            Reject,
            RejectPanicking,
            DropQuiet,
            DropUnwinding,
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum StampBehavior {
            Normal,
            Panics,
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Interleaving {
            ResponderOnly,
            ResponderBeforePanic,
            PanicBeforeResponder,
            PanicDuringResponderSend,
            ResponderDuringPanicSend,
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum CallAsyncSchedule {
            BackgroundReturnsNormally,
            BackgroundWinsBeforePanic,
            PanicWinsBeforeBackground,
            OverlapWithPanic,
            CallerHoldsAndPanics,
        }

        struct PanickingMessage;

        #[allow(clippy::fallible_impl_from)]
        impl From<PanickingMessage> for String {
            fn from(_: PanickingMessage) -> Self {
                panic!("reject message conversion panicked");
            }
        }

        struct InterleavedMessage<F: FnOnce() -> String>(F);

        impl<F: FnOnce() -> String> From<InterleavedMessage<F>> for String {
            fn from(message: InterleavedMessage<F>) -> Self {
                (message.0)()
            }
        }

        const PANIC_ERROR: &str = "m.op panicked in the host";
        const DROP_ERROR: &str = "the host dropped this call without answering";

        fn expected_responder_outcome(action: ResponderAction) -> Result<String, String> {
            match action {
                ResponderAction::Resolve => Ok("\"bg\"".to_owned()),
                ResponderAction::Reject => Err("bg refused".to_owned()),
                ResponderAction::RejectPanicking | ResponderAction::DropUnwinding => {
                    Err(PANIC_ERROR.to_owned())
                }
                ResponderAction::DropQuiet => Err(DROP_ERROR.to_owned()),
            }
        }

        fn execute_action(action: ResponderAction, responder: Responder) {
            match action {
                ResponderAction::Resolve => responder.resolve(serde_json::json!("bg")),
                ResponderAction::Reject => responder.reject("bg refused"),
                ResponderAction::RejectPanicking => {
                    let _ = catch_unwind(AssertUnwindSafe(move || {
                        responder.reject(PanickingMessage);
                    }));
                }
                ResponderAction::DropQuiet => drop(responder),
                ResponderAction::DropUnwinding => {
                    let _ = catch_unwind(AssertUnwindSafe(move || {
                        let _held = responder;
                        panic!("responder unwind");
                    }));
                }
            }
        }

        fn drain_settlements(
            rx: &Receiver<Queued>,
        ) -> Vec<(Epoch, CallId, Result<String, String>)> {
            rx.try_iter()
                .map(|queued| match queued.into_message() {
                    WorkerMsg::Settle {
                        epoch,
                        call,
                        outcome,
                    } => (epoch, call, outcome),
                    _ => panic!("unexpected non-settle message queued"),
                })
                .collect()
        }

        type StampActionSlot = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

        fn make_channel(
            stamp_behavior: StampBehavior,
            on_stamp: Option<StampActionSlot>,
            hook_ran: Option<Arc<AtomicBool>>,
        ) -> (HostLink, Receiver<Queued>) {
            let stamp = match (stamp_behavior, on_stamp) {
                (StampBehavior::Normal, None) => None,
                (behavior, hook) => Some(Arc::new(move || {
                    if let Some(hook) = hook.as_ref()
                        && let Some(action) = hook.lock().take()
                    {
                        action();
                        if let Some(ran) = hook_ran.as_ref() {
                            ran.store(true, Ordering::Release);
                        }
                    }
                    if behavior == StampBehavior::Panics {
                        panic!("stamp hook panicked");
                    }
                    None
                })
                    as Arc<dyn Fn() -> crate::runtime::DispatchStamp + Send + Sync>),
            };
            HostLink::test_channel(stamp)
        }

        let actions = [
            ResponderAction::Resolve,
            ResponderAction::Reject,
            ResponderAction::RejectPanicking,
            ResponderAction::DropQuiet,
            ResponderAction::DropUnwinding,
        ];
        let stamp_behaviors = [StampBehavior::Normal, StampBehavior::Panics];
        let interleavings = [
            Interleaving::ResponderOnly,
            Interleaving::ResponderBeforePanic,
            Interleaving::PanicBeforeResponder,
            Interleaving::PanicDuringResponderSend,
            Interleaving::ResponderDuringPanicSend,
        ];

        let mut distinct_responder_wins = 0usize;
        let mut distinct_panic_wins = 0usize;
        let mut next_call: CallId = 1;

        for action in actions {
            for stamp_behavior in stamp_behaviors {
                for interleaving in interleavings {
                    let epoch: Epoch = 7;
                    let call = next_call;
                    next_call += 1;
                    let label: Arc<str> = Arc::from("m.op");
                    let settled = Arc::new(AtomicBool::new(false));
                    let on_stamp: StampActionSlot = Arc::new(Mutex::new(None));
                    let hook_ran = Arc::new(AtomicBool::new(false));
                    let needs_hook = matches!(
                        interleaving,
                        Interleaving::PanicDuringResponderSend
                            | Interleaving::ResponderDuringPanicSend
                    );
                    let (link, rx) = make_channel(
                        stamp_behavior,
                        needs_hook.then(|| Arc::clone(&on_stamp)),
                        needs_hook.then(|| Arc::clone(&hook_ran)),
                    );
                    let responder = Responder::new(
                        epoch,
                        call,
                        link.clone(),
                        Arc::clone(&label),
                        Arc::clone(&settled),
                    );

                    match interleaving {
                        Interleaving::ResponderOnly => {
                            execute_action(action, responder);
                        }
                        Interleaving::ResponderBeforePanic => {
                            execute_action(action, responder);
                            settle_once(&settled, &link, epoch, call, Err(PANIC_ERROR.to_owned()));
                        }
                        Interleaving::PanicBeforeResponder => {
                            settle_once(&settled, &link, epoch, call, Err(PANIC_ERROR.to_owned()));
                            execute_action(action, responder);
                        }
                        Interleaving::PanicDuringResponderSend => {
                            let fallback_settled = Arc::clone(&settled);
                            *on_stamp.lock() = Some(Box::new(move || {
                                settle_once(
                                    &fallback_settled,
                                    &link,
                                    epoch,
                                    call,
                                    Err(PANIC_ERROR.to_owned()),
                                );
                            }));
                            execute_action(action, responder);
                            assert!(
                                hook_ran.load(Ordering::Acquire),
                                "re-entrant panic fallback did not run for {action:?}/{stamp_behavior:?}"
                            );
                        }
                        Interleaving::ResponderDuringPanicSend => {
                            *on_stamp.lock() = Some(Box::new(move || {
                                execute_action(action, responder);
                            }));
                            settle_once(&settled, &link, epoch, call, Err(PANIC_ERROR.to_owned()));
                            assert!(
                                hook_ran.load(Ordering::Acquire),
                                "re-entrant responder action did not run for {action:?}/{stamp_behavior:?}"
                            );
                        }
                    }

                    assert!(settled.load(Ordering::Acquire));
                    let settlements = drain_settlements(&rx);
                    assert_eq!(
                        settlements.len(),
                        1,
                        "expected 1 settlement for {action:?}/{stamp_behavior:?}/{interleaving:?}, got {settlements:?}"
                    );
                    let expected = match interleaving {
                        Interleaving::ResponderOnly
                        | Interleaving::ResponderBeforePanic
                        | Interleaving::PanicDuringResponderSend => {
                            expected_responder_outcome(action)
                        }
                        Interleaving::PanicBeforeResponder
                        | Interleaving::ResponderDuringPanicSend => Err(PANIC_ERROR.to_owned()),
                    };
                    assert_eq!(
                        settlements[0],
                        (epoch, call, expected.clone()),
                        "wrong winner for {action:?}/{stamp_behavior:?}/{interleaving:?}"
                    );
                    if expected_responder_outcome(action) != Err(PANIC_ERROR.to_owned()) {
                        if expected == Err(PANIC_ERROR.to_owned()) {
                            distinct_panic_wins += 1;
                        } else {
                            distinct_responder_wins += 1;
                        }
                    }
                }
            }
        }

        for conversion_panics in [false, true] {
            for stamp_behavior in stamp_behaviors {
                let epoch: Epoch = 8;
                let call = next_call;
                next_call += 1;
                let settled = Arc::new(AtomicBool::new(false));
                let (link, rx) = make_channel(stamp_behavior, None, None);
                let responder = Responder::new(
                    epoch,
                    call,
                    link.clone(),
                    Arc::from("m.op"),
                    Arc::clone(&settled),
                );
                let fallback_settled = Arc::clone(&settled);
                let _ = catch_unwind(AssertUnwindSafe(move || {
                    responder.reject(InterleavedMessage(move || {
                        settle_once(
                            &fallback_settled,
                            &link,
                            epoch,
                            call,
                            Err(PANIC_ERROR.to_owned()),
                        );
                        if conversion_panics {
                            panic!("reject conversion panicked after fallback");
                        }
                        "bg refused".to_owned()
                    }));
                }));
                assert!(settled.load(Ordering::Acquire));
                let settlements = drain_settlements(&rx);
                assert_eq!(settlements.len(), 1);
                assert_eq!(settlements[0], (epoch, call, Err(PANIC_ERROR.to_owned())));
                distinct_panic_wins += 1;
            }
        }

        assert!(distinct_responder_wins > 0);
        assert!(distinct_panic_wins > 0);

        let schedules = [
            CallAsyncSchedule::BackgroundReturnsNormally,
            CallAsyncSchedule::BackgroundWinsBeforePanic,
            CallAsyncSchedule::PanicWinsBeforeBackground,
            CallAsyncSchedule::OverlapWithPanic,
            CallAsyncSchedule::CallerHoldsAndPanics,
        ];

        for action in actions {
            for stamp_behavior in stamp_behaviors {
                for schedule in schedules {
                    let rounds = match schedule {
                        CallAsyncSchedule::OverlapWithPanic => 8,
                        _ => 1,
                    };
                    for _ in 0..rounds {
                        let epoch: Epoch = 9;
                        let call = next_call;
                        next_call += 1;
                        let (link, rx) = make_channel(stamp_behavior, None, None);
                        let (release_tx, release_rx) = channel::<()>();
                        let release_rx = Arc::new(Mutex::new(Some(release_rx)));
                        let bg_handle = Arc::new(Mutex::new(None::<std::thread::JoinHandle<()>>));
                        let bg_handle_for_fn = Arc::clone(&bg_handle);
                        let release_rx_for_fn = Arc::clone(&release_rx);

                        let registry = HostRegistry::new(vec![HostModule::new("m").async_fn(
                            "op",
                            Signature::new(),
                            move |_, responder| match schedule {
                                CallAsyncSchedule::BackgroundReturnsNormally => {
                                    let handle = std::thread::spawn(move || {
                                        execute_action(action, responder);
                                    });
                                    *bg_handle_for_fn.lock() = Some(handle);
                                }
                                CallAsyncSchedule::BackgroundWinsBeforePanic => {
                                    let (done_tx, done_rx) = channel::<()>();
                                    let handle = std::thread::spawn(move || {
                                        execute_action(action, responder);
                                        let _ = done_tx.send(());
                                    });
                                    let _ = done_rx.recv();
                                    *bg_handle_for_fn.lock() = Some(handle);
                                    panic!("caller panicked after background settled");
                                }
                                CallAsyncSchedule::PanicWinsBeforeBackground => {
                                    let rx = release_rx_for_fn.lock().take().unwrap();
                                    let handle = std::thread::spawn(move || {
                                        let _ = rx.recv();
                                        execute_action(action, responder);
                                    });
                                    *bg_handle_for_fn.lock() = Some(handle);
                                    panic!("caller panicked before background settled");
                                }
                                CallAsyncSchedule::OverlapWithPanic => {
                                    let barrier = Arc::new(Barrier::new(2));
                                    let bg_barrier = Arc::clone(&barrier);
                                    let handle = std::thread::spawn(move || {
                                        bg_barrier.wait();
                                        execute_action(action, responder);
                                    });
                                    *bg_handle_for_fn.lock() = Some(handle);
                                    barrier.wait();
                                    panic!("caller panicked concurrently with background");
                                }
                                CallAsyncSchedule::CallerHoldsAndPanics => match action {
                                    ResponderAction::DropUnwinding => {
                                        let _held = responder;
                                        panic!("caller panicked holding responder");
                                    }
                                    ResponderAction::RejectPanicking => {
                                        responder.reject(PanickingMessage);
                                    }
                                    ResponderAction::Resolve
                                    | ResponderAction::Reject
                                    | ResponderAction::DropQuiet => {
                                        execute_action(action, responder);
                                        panic!("caller panicked after local settlement");
                                    }
                                },
                            },
                        )])
                        .unwrap();

                        registry.call_async(epoch, call, "m", "op", "[]", &link);
                        if schedule == CallAsyncSchedule::PanicWinsBeforeBackground {
                            let _ = release_tx.send(());
                        }
                        if let Some(handle) = bg_handle.lock().take() {
                            handle.join().unwrap();
                        }

                        let settlements = drain_settlements(&rx);
                        assert_eq!(
                            settlements.len(),
                            1,
                            "expected 1 settlement for {action:?}/{stamp_behavior:?}/{schedule:?}, got {settlements:?}"
                        );
                        assert_eq!(settlements[0].0, epoch);
                        assert_eq!(settlements[0].1, call);
                        let responder_outcome = expected_responder_outcome(action);
                        let panic_outcome = Err(PANIC_ERROR.to_owned());
                        match schedule {
                            CallAsyncSchedule::BackgroundReturnsNormally
                            | CallAsyncSchedule::BackgroundWinsBeforePanic
                            | CallAsyncSchedule::CallerHoldsAndPanics => {
                                assert_eq!(
                                    settlements[0].2, responder_outcome,
                                    "wrong winner for {action:?}/{stamp_behavior:?}/{schedule:?}"
                                );
                            }
                            CallAsyncSchedule::PanicWinsBeforeBackground => {
                                assert_eq!(
                                    settlements[0].2, panic_outcome,
                                    "wrong winner for {action:?}/{stamp_behavior:?}/{schedule:?}"
                                );
                            }
                            CallAsyncSchedule::OverlapWithPanic => {
                                assert!(
                                    settlements[0].2 == responder_outcome
                                        || settlements[0].2 == panic_outcome,
                                    "unexpected outcome {:?} for {action:?}/{stamp_behavior:?}/{schedule:?}",
                                    settlements[0].2
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unrelated_unwind_in_stamp_hook_preserves_quiet_drop_message() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc::channel;
        use std::time::Duration;

        use crate::loader::MemorySource;
        use crate::runtime::{RuntimeConfig, ShellRuntime};

        let stored_pending = Arc::new(Mutex::new(None::<Responder>));
        let arm_drop = Arc::new(AtomicBool::new(false));
        let dropped_while_panicking = Arc::new(AtomicUsize::new(0));
        let (done_tx, done_rx) = channel::<JsonValue>();
        let done_tx = Mutex::new(done_tx);
        let bg_handles = Arc::new(Mutex::new(Vec::<std::thread::JoinHandle<()>>::new()));

        let stored_for_pending = Arc::clone(&stored_pending);
        let stored_for_stamp = Arc::clone(&stored_pending);
        let arm_for_boom = Arc::clone(&arm_drop);
        let arm_for_bg_boom = Arc::clone(&arm_drop);
        let arm_for_stamp = Arc::clone(&arm_drop);
        let dropped_for_stamp = Arc::clone(&dropped_while_panicking);
        let bg_handles_for_fn = Arc::clone(&bg_handles);

        let module = HostModule::new("m")
            .sync_fn("report", Signature::new(), move |args| {
                let _ = done_tx
                    .lock()
                    .send(args.into_iter().next().unwrap_or(JsonValue::Null));
                Ok(JsonValue::Null)
            })
            .async_fn("pending", Signature::new(), move |_, responder| {
                *stored_for_pending.lock() = Some(responder);
            })
            .async_fn("boom", Signature::new(), move |_, _responder| {
                arm_for_boom.store(true, Ordering::Release);
                panic!("boom host bug");
            })
            .async_fn("bgBoom", Signature::new(), move |_, responder| {
                let arm = Arc::clone(&arm_for_bg_boom);
                let handle = std::thread::spawn(move || {
                    let _held = responder;
                    arm.store(true, Ordering::Release);
                    panic!("background boom host bug");
                });
                bg_handles_for_fn.lock().push(handle);
            });

        let source = MemorySource::new();
        source.insert(
            "app.js",
            r#"
import { report, pending, boom, bgBoom } from "m";

async function settleResult(promise) {
  try {
    return { ok: true, value: await promise };
  } catch (error) {
    return { ok: false, error: error.message };
  }
}

(async () => {
  const pendingSync = pending();
  const boomSync = boom();
  const [p1, b1] = await Promise.all([settleResult(pendingSync), settleResult(boomSync)]);

  const pendingBg = pending();
  const boomBg = bgBoom();
  const [p2, b2] = await Promise.all([settleResult(pendingBg), settleResult(boomBg)]);

  report({ pendingSync: p1, boomSync: b1, pendingBg: p2, boomBg: b2 });
})();
"#,
        );

        let runtime = ShellRuntime::spawn(RuntimeConfig::memory(source).host_module(module).carry(
            move || {
                if std::thread::panicking()
                    && arm_for_stamp.swap(false, Ordering::AcqRel)
                    && let Some(responder) = stored_for_stamp.lock().take()
                {
                    dropped_for_stamp.fetch_add(1, Ordering::AcqRel);
                    drop(responder);
                }
                None
            },
            |_, run| run(),
        ))
        .unwrap();

        runtime
            .load_blocking("app.js", Duration::from_secs(30))
            .unwrap();
        let results = done_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        for handle in bg_handles.lock().drain(..) {
            let _ = handle.join();
        }
        assert!(runtime.shutdown(Duration::from_secs(30)));
        assert_eq!(dropped_while_panicking.load(Ordering::Acquire), 2);
        assert_eq!(
            results["pendingSync"],
            serde_json::json!({
                "ok": false,
                "error": "the host dropped this call without answering"
            })
        );
        assert_eq!(
            results["boomSync"],
            serde_json::json!({
                "ok": false,
                "error": "m.boom panicked in the host"
            })
        );
        assert_eq!(
            results["pendingBg"],
            serde_json::json!({
                "ok": false,
                "error": "the host dropped this call without answering"
            })
        );
        assert_eq!(
            results["boomBg"],
            serde_json::json!({
                "ok": false,
                "error": "m.bgBoom panicked in the host"
            })
        );
    }
}
