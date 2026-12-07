use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tungstenite::Message;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};

use super::bridge_shim::BridgeConfig;
use super::staging::valid_extension_id;

pub const MAX_CLIENTS: usize = 8;
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
pub const MAX_QUEUE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_TOPIC_BYTES: usize = 128;
pub const AUTH_WINDOW: Duration = Duration::from_secs(3);
pub const READ_WAIT: Duration = Duration::from_millis(40);
pub const ACCEPT_WAIT: Duration = Duration::from_millis(100);
pub const CLOSE_BUDGET: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub enum BridgeEvent {
    Connected {
        client: u64,
        extension: String,
    },
    Message {
        client: u64,
        topic: String,
        payload: Value,
        source: String,
        request: Option<u64>,
    },
    Disconnected {
        client: u64,
    },
}

impl BridgeEvent {
    pub fn to_json(&self) -> Value {
        match self {
            BridgeEvent::Connected { client, extension } => {
                json!({ "client": client, "extension": extension })
            }
            BridgeEvent::Message {
                client,
                topic,
                payload,
                source,
                request,
            } => json!({
                "client": client,
                "topic": topic,
                "payload": payload,
                "source": source,
                "requestId": request,
            }),
            BridgeEvent::Disconnected { client } => json!({ "client": client }),
        }
    }
}

pub type Events = Arc<dyn Fn(BridgeEvent) + Send + Sync>;

pub fn fresh_token() -> String {
    let mut hasher = Sha256::new();
    for _ in 0..3 {
        hasher.update(uuid::Uuid::new_v4().as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn same_secret(expected: &str, given: &str) -> bool {
    let expected = expected.as_bytes();
    let given = given.as_bytes();
    let mut differs = expected.len() ^ given.len();
    for (index, byte) in expected.iter().enumerate() {
        differs |= usize::from(byte ^ given.get(index).copied().unwrap_or(0));
    }
    differs == 0
}

pub fn extension_origin(origin: Option<&str>) -> Option<String> {
    let id = origin?.strip_prefix("chrome-extension://")?;
    valid_extension_id(id).then(|| id.to_owned())
}

pub fn handshake_refusal(request: &Request, port: u16) -> Option<&'static str> {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    if header("host") != Some(format!("127.0.0.1:{port}").as_str()) {
        return Some("wrong host");
    }
    if extension_origin(header("origin")).is_none() {
        return Some("only a Chrome extension may connect");
    }
    None
}

#[path = "bridge_local.rs"]
mod local;

use local::{Live, LiveGuard};

pub type LocalSink = Arc<dyn Fn(Value) + Send + Sync>;

enum Outlet {
    Socket {
        outgoing: Sender<String>,
        queued: Arc<AtomicUsize>,
        stream: TcpStream,
    },
    Local(LocalSink),
}

impl Outlet {
    fn shut(&self) {
        if let Outlet::Socket { stream, .. } = self {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

struct Client {
    extension: String,
    outlet: Outlet,
    authed: bool,
}

struct Shared {
    plugin_id: String,
    token: String,
    port: u16,
    closed: AtomicBool,
    next: AtomicU64,
    clients: Mutex<BTreeMap<u64, Client>>,
    events: Events,
    live: Arc<Live>,
    accepter: Mutex<Option<std::thread::Thread>>,
}

pub struct Bridge {
    shared: Arc<Shared>,
}

fn socket_config() -> tungstenite::protocol::WebSocketConfig {
    tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES))
        .max_write_buffer_size(MAX_QUEUE_BYTES)
}

impl Bridge {
    pub fn start(plugin_id: &str, events: Events) -> Result<Arc<Bridge>, String> {
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| error.to_string())?;
        let port = listener
            .local_addr()
            .map_err(|error| error.to_string())?
            .port();
        let shared = Arc::new(Shared {
            plugin_id: plugin_id.to_owned(),
            token: fresh_token(),
            port,
            closed: AtomicBool::new(false),
            next: AtomicU64::new(1),
            clients: Mutex::new(BTreeMap::new()),
            events,
            live: Arc::default(),
            accepter: Mutex::new(None),
        });
        let accepting = Arc::clone(&shared);
        let guard = LiveGuard::take(&shared.live);
        crate::counted::thread_under(
            &format!("ardia-plugin-bridge-{plugin_id}"),
            crate::counted::token(),
            move || {
                let _guard = guard;
                accept_all(&listener, &accepting);
            },
        )
        .map_err(|error| error.to_string())?;
        Ok(Arc::new(Bridge { shared }))
    }

    pub fn config(&self) -> BridgeConfig {
        BridgeConfig {
            port: self.shared.port,
            token: self.shared.token.clone(),
            plugin_id: self.shared.plugin_id.clone(),
        }
    }

    pub fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire)
    }

    pub fn live_threads(&self) -> usize {
        *self.shared.live.count.lock()
    }

    pub fn clients(&self) -> Vec<Value> {
        self.shared
            .clients
            .lock()
            .iter()
            .filter(|(_, client)| client.authed)
            .map(|(id, client)| json!({ "client": id, "extension": client.extension }))
            .collect()
    }

    fn deliver(&self, client: u64, frame: &Value) -> Result<(), String> {
        let text = frame.to_string();
        let clients = self.shared.clients.lock();
        let target = clients
            .get(&client)
            .filter(|client| client.authed)
            .ok_or_else(|| format!("there's no bridge client {client}"))?;
        let (outgoing, queued) = match &target.outlet {
            Outlet::Socket {
                outgoing, queued, ..
            } => (outgoing, queued),
            Outlet::Local(sink) => {
                if text.len() > MAX_MESSAGE_BYTES {
                    return Err("the message is too large for the page".into());
                }
                let sink = Arc::clone(sink);
                drop(clients);
                sink(frame.clone());
                return Ok(());
            }
        };
        let charged = queued.fetch_add(text.len(), Ordering::AcqRel) + text.len();
        if text.len() > MAX_MESSAGE_BYTES || charged > MAX_QUEUE_BYTES {
            queued.fetch_sub(text.len(), Ordering::AcqRel);
            return Err("the extension isn't keeping up; the message was dropped".into());
        }
        let length = text.len();
        outgoing.send(text).map_err(|_| {
            queued.fetch_sub(length, Ordering::AcqRel);
            "the extension disconnected".to_owned()
        })
    }

    pub fn send(&self, client: u64, topic: &str, payload: Value) -> Result<(), String> {
        check_topic(topic)?;
        self.deliver(
            client,
            &json!({ "type": "message", "topic": topic, "payload": payload }),
        )
    }

    pub fn respond(
        &self,
        client: u64,
        request: u64,
        outcome: Result<Value, String>,
    ) -> Result<(), String> {
        let frame = match outcome {
            Ok(payload) => {
                json!({ "type": "response", "id": request, "ok": true, "payload": payload })
            }
            Err(error) => json!({ "type": "response", "id": request, "ok": false, "error": error }),
        };
        self.deliver(client, &frame)
    }

    pub fn broadcast(&self, topic: &str, payload: Value) -> Result<usize, String> {
        check_topic(topic)?;
        let ids: Vec<u64> = self
            .shared
            .clients
            .lock()
            .iter()
            .filter(|(_, client)| client.authed)
            .map(|(id, _)| *id)
            .collect();
        let frame = json!({ "type": "message", "topic": topic, "payload": payload });
        let mut sent = 0;
        for id in ids {
            if self.deliver(id, &frame).is_ok() {
                sent += 1;
            }
        }
        Ok(sent)
    }

    pub fn close(&self) -> bool {
        if self.shared.closed.swap(true, Ordering::AcqRel) {
            return self.wait_idle();
        }
        let clients = std::mem::take(&mut *self.shared.clients.lock());
        for client in clients.values() {
            client.outlet.shut();
        }
        if let Some(accepter) = self.shared.accepter.lock().as_ref() {
            accepter.unpark();
        }
        let wake = SocketAddr::from((Ipv4Addr::LOCALHOST, self.shared.port));
        let _ = TcpStream::connect_timeout(&wake, Duration::from_millis(200));
        self.wait_idle()
    }

    fn wait_idle(&self) -> bool {
        let deadline = Instant::now() + CLOSE_BUDGET;
        let mut count = self.shared.live.count.lock();
        while *count > 0 {
            if self
                .shared
                .live
                .idle
                .wait_until(&mut count, deadline)
                .timed_out()
            {
                return false;
            }
        }
        true
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.close();
    }
}

fn check_topic(topic: &str) -> Result<(), String> {
    if topic.is_empty() || topic.len() > MAX_TOPIC_BYTES || topic.chars().any(char::is_control) {
        return Err(format!("topic must be 1 to {MAX_TOPIC_BYTES} bytes"));
    }
    Ok(())
}

fn accept_all(listener: &TcpListener, shared: &Arc<Shared>) {
    *shared.accepter.lock() = Some(std::thread::current());
    let _ = listener.set_nonblocking(true);
    while !shared.closed.load(Ordering::Acquire) {
        let Ok((stream, _)) = listener.accept() else {
            std::thread::park_timeout(ACCEPT_WAIT);
            continue;
        };
        if shared.closed.load(Ordering::Acquire) {
            break;
        }
        let _ = stream.set_nonblocking(false);
        let local = stream.peer_addr().is_ok_and(|peer| peer.ip().is_loopback());
        let crowded = shared.clients.lock().len() >= MAX_CLIENTS;
        if !local || crowded {
            let _ = stream.shutdown(Shutdown::Both);
            if crowded {
                ardia_telemetry::counts::count("plugins_v3_bridge_crowded");
            }
            continue;
        }
        let id = shared.next.fetch_add(1, Ordering::AcqRel);
        let (outgoing, waiting) = std::sync::mpsc::channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let Ok(control) = stream.try_clone() else {
            continue;
        };
        shared.clients.lock().insert(
            id,
            Client {
                extension: String::new(),
                outlet: Outlet::Socket {
                    outgoing,
                    queued: Arc::clone(&queued),
                    stream: control,
                },
                authed: false,
            },
        );
        let serving = Arc::clone(shared);
        let guard = LiveGuard::take(&shared.live);
        let started = crate::counted::thread_under(
            &format!("ardia-plugin-bridge-client-{}", shared.plugin_id),
            crate::counted::token(),
            move || {
                let _guard = guard;
                serve(stream, id, &serving, &waiting, &queued);
                let was = serving.clients.lock().remove(&id);
                if was.is_some_and(|client| client.authed) {
                    (serving.events)(BridgeEvent::Disconnected { client: id });
                }
            },
        );
        if started.is_err() {
            shared.clients.lock().remove(&id);
            continue;
        }
        let watched = Arc::downgrade(shared);
        crate::counted::schedule_under("ardia-plugin-bridge-auth", AUTH_WINDOW, move || {
            if let Some(shared) = watched.upgrade()
                && let Some(client) = shared.clients.lock().get(&id)
                && !client.authed
            {
                client.outlet.shut();
            }
        });
    }
}

fn refuse(stream: &TcpStream, why: &str) {
    log::debug!(target: "ardia_app::plugins::v3", "the plugin bridge refused a connection: {why}");
    ardia_telemetry::counts::count("plugins_v3_bridge_refused");
    let _ = stream.shutdown(Shutdown::Both);
}

#[allow(clippy::result_large_err)]
fn serve(
    stream: TcpStream,
    id: u64,
    shared: &Arc<Shared>,
    waiting: &Receiver<String>,
    queued: &AtomicUsize,
) {
    let control = match stream.try_clone() {
        Ok(control) => control,
        Err(_) => return,
    };
    let _ = stream.set_read_timeout(Some(READ_WAIT));
    let _ = stream.set_write_timeout(Some(AUTH_WINDOW));
    let deadline = Instant::now() + AUTH_WINDOW;
    let open = || Instant::now() < deadline && !shared.closed.load(Ordering::Acquire);
    let port = shared.port;
    let callback = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        match handshake_refusal(request, port) {
            None => Ok(response),
            Some(why) => {
                let mut refused = ErrorResponse::new(Some(why.to_owned()));
                *refused.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                Err(refused)
            }
        }
    };
    let mut origin = String::new();
    let watched = |request: &Request, response: Response| {
        origin = extension_origin(
            request
                .headers()
                .get("origin")
                .and_then(|value| value.to_str().ok()),
        )
        .unwrap_or_default();
        callback(request, response)
    };
    let mut attempt = tungstenite::accept_hdr_with_config(stream, watched, Some(socket_config()));
    let mut socket = loop {
        match attempt {
            Ok(socket) => break socket,
            Err(tungstenite::HandshakeError::Interrupted(mid)) if open() => {
                attempt = mid.handshake();
            }
            Err(_) => return refuse(&control, "the handshake failed"),
        }
    };
    let authed = loop {
        if !open() {
            break false;
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                let frame: Value = serde_json::from_str(text.as_str()).unwrap_or(Value::Null);
                let token = frame
                    .get("token")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let plugin = frame
                    .get("pluginId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                break frame.get("type").and_then(Value::as_str) == Some("auth")
                    && same_secret(&shared.token, token)
                    && plugin == shared.plugin_id;
            }
            Ok(Message::Ping(_) | Message::Pong(_)) => continue,
            Err(tungstenite::Error::Io(error))
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            _ => break false,
        }
    };
    if !authed {
        let _ = socket.close(None);
        return refuse(&control, "the first frame didn't carry the bridge secret");
    }
    {
        let mut clients = shared.clients.lock();
        match clients.get_mut(&id) {
            Some(client) => {
                client.authed = true;
                client.extension = origin.clone();
            }
            None => return,
        }
    }
    let _ = control.set_read_timeout(Some(READ_WAIT));
    let _ = control.set_write_timeout(Some(AUTH_WINDOW));
    if socket
        .send(Message::text(
            json!({ "type": "ready", "client": id }).to_string(),
        ))
        .is_err()
    {
        return;
    }
    (shared.events)(BridgeEvent::Connected {
        client: id,
        extension: origin,
    });
    loop {
        if shared.closed.load(Ordering::Acquire) {
            let _ = socket.close(None);
            return;
        }
        loop {
            match waiting.try_recv() {
                Ok(text) => {
                    queued.fetch_sub(text.len(), Ordering::AcqRel);
                    if socket.send(Message::text(text)).is_err() {
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                if let Some(event) = incoming(id, text.as_str()) {
                    (shared.events)(event);
                }
            }
            Ok(Message::Close(_)) => return,
            Ok(_) => {}
            Err(tungstenite::Error::Io(error))
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => return,
        }
    }
}

pub fn incoming(client: u64, text: &str) -> Option<BridgeEvent> {
    let frame: Value = serde_json::from_str(text).ok()?;
    let kind = frame.get("type").and_then(Value::as_str)?;
    let topic = frame.get("topic").and_then(Value::as_str)?;
    check_topic(topic).ok()?;
    let source = match frame.get("source").and_then(Value::as_str) {
        Some("main") => "main",
        Some("content") => "content",
        _ => "background",
    };
    let request = match kind {
        "send" => None,
        "request" => Some(frame.get("id").and_then(Value::as_u64)?),
        _ => return None,
    };
    Some(BridgeEvent::Message {
        client,
        topic: topic.to_owned(),
        payload: frame.get("payload").cloned().unwrap_or(Value::Null),
        source: source.to_owned(),
        request,
    })
}
