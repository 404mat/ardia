use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use futures::channel::{mpsc as async_mpsc, oneshot};
use futures_lite::StreamExt;
use oo7::zbus;
use oo7::zbus::zvariant::{Structure, Value};
use parking_lot::{Condvar, Mutex};

use super::{
    IconPosted, NotificationResponse, Notifier, PostCancellation, PostDone, PostReport, Responder,
    RichNotification,
};

pub const DESTINATION: &str = "org.freedesktop.Notifications";
pub const PATH: &str = "/org/freedesktop/Notifications";
pub const INTERFACE: &str = "org.freedesktop.Notifications";
pub const MAX_TRACKED: usize = 64;
pub const MAX_EARLY: usize = 16;
pub const MAX_TITLE_BYTES: usize = 1024;
pub const MAX_BODY_BYTES: usize = 4096;
const EVICTION_WAIT: Duration = Duration::from_millis(250);
const WITHDRAWAL_SHUTDOWN_WAIT: Duration = Duration::from_millis(200);
const MAX_PENDING: usize = 16;
const CLOSED_BY_USER: u32 = 2;
const CALL_WAIT: Duration = Duration::from_secs(5);
const PORTAL_DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_INTERFACE: &str = "org.freedesktop.portal.Notification";
const ACTIVATION_WAIT: Duration = Duration::from_secs(5);
const CLOSE_ATTEMPTS: usize = 3;
const MAX_ICON_BYTES: u64 = 1024 * 1024;
static NEXT_ACTION: AtomicU32 = AtomicU32::new(1);
static NEXT_PORTAL_ID: AtomicU32 = AtomicU32::new(1);
static NEXT_WITHDRAWAL: AtomicU64 = AtomicU64::new(1);

fn dbus_text(text: &str, max: usize) -> String {
    cut(&text.replace('\0', ""), max)
}

fn desktop_entry() -> String {
    let id = crate::system_setup::desktop_id(std::env::var("FLATPAK_ID").ok().as_deref());
    id.strip_suffix(".desktop").unwrap_or(&id).to_owned()
}

pub fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let entity = match c {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            '\'' => "&apos;",
            c => {
                if out.len() + c.len_utf8() > MAX_BODY_BYTES {
                    break;
                }
                out.push(c);
                continue;
            }
        };
        if out.len() + entity.len() > MAX_BODY_BYTES {
            break;
        }
        out.push_str(entity);
    }
    out
}

pub fn shown_body(note: &RichNotification) -> String {
    let body = match note.subtitle.as_deref().filter(|s| !s.is_empty()) {
        Some(subtitle) if note.body.is_empty() => subtitle.to_owned(),
        Some(subtitle) => format!("{subtitle}\n{}", note.body),
        None => note.body.clone(),
    };
    cut(&body, MAX_BODY_BYTES)
}

#[derive(Clone, Debug, PartialEq)]
struct Shown {
    id: String,
    server: u32,
    dismissible: bool,
    info: Vec<(String, String)>,
    eligible: bool,
    closing: bool,
    clicked: bool,
    action: String,
    activation: Option<(Instant, String)>,
    since: Instant,
}

impl Shown {
    fn withdraw(&mut self) {
        self.eligible = false;
        self.closing = true;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signal {
    Activation(Instant, String),
    Action(String, Option<String>),
    Closed(u32),
}

impl Signal {
    fn matches(&self, expected: &str) -> bool {
        match self {
            Self::Action(action, _) => action == expected,
            _ => true,
        }
    }
}

#[derive(Default)]
pub struct Tracked {
    shown: VecDeque<Shown>,
    withdrawals: HashMap<u32, String>,
    closing_requests: HashMap<u32, u64>,
    early: VecDeque<(u32, Signal)>,
    posting: Option<(Option<u32>, String)>,
}

impl Tracked {
    pub fn forget_all(&mut self) {
        self.shown.clear();
        self.withdrawals.clear();
        self.closing_requests.clear();
        self.finish_post();
    }

    fn begin_post(&mut self, server: Option<u32>, action: &str) {
        self.posting = Some((server, action.to_owned()));
    }

    fn finish_post(&mut self) {
        self.posting = None;
        self.early.clear();
    }

    pub fn server_of(&self, id: &str) -> Option<u32> {
        self.shown
            .iter()
            .rev()
            .find(|s| s.id == id && !s.closing)
            .map(|s| s.server)
    }

    fn demote_eviction_candidate(&mut self, server: u32) {
        if let Some(entry) = self.shown.iter_mut().find(|entry| entry.server == server) {
            entry.since = Instant::now();
        }
    }

    fn defer_withdrawal(&mut self, server: u32) {
        if let Some(index) = self.shown.iter().position(|entry| entry.server == server)
            && let Some(entry) = self.shown.remove(index)
        {
            self.withdrawals.insert(server, entry.id);
        }
    }

    #[cfg(test)]
    fn add(
        &mut self,
        id: &str,
        server: u32,
        dismissible: bool,
        info: Vec<(String, String)>,
        eligible: bool,
    ) -> Option<NotificationResponse> {
        self.add_post(Shown {
            id: id.to_owned(),
            server,
            dismissible,
            info,
            eligible,
            closing: false,
            clicked: false,
            action: String::new(),
            activation: None,
            since: Instant::now(),
        })
    }

    fn add_post(&mut self, shown: Shown) -> Option<NotificationResponse> {
        let server = shown.server;
        self.forget_server(server);
        if shown.closing {
            self.withdrawals.insert(server, shown.id);
            return None;
        }
        if let Some(previous) = self.server_of(&shown.id) {
            self.defer_withdrawal(previous);
        }
        self.shown.push_back(shown);
        let early: Vec<_> = self.early.drain(..).collect();
        let mut answered = None;
        for (heard, signal) in early {
            if heard == server {
                let response = self.apply_signal(server, signal);
                answered = answered.or(response);
            }
        }
        answered
    }

    fn suppress(&mut self, ids: &[String]) {
        for shown in &mut self.shown {
            if ids.contains(&shown.id) {
                shown.withdraw();
            }
        }
    }

    fn closing_servers(&self, ids: Option<&HashSet<String>>) -> Vec<u32> {
        self.shown
            .iter()
            .filter(|shown| shown.closing && ids.is_none_or(|ids| ids.contains(&shown.id)))
            .map(|shown| shown.server)
            .chain(
                self.withdrawals
                    .iter()
                    .filter(|(_, id)| ids.is_none_or(|ids| ids.contains(*id)))
                    .map(|(server, _)| *server),
            )
            .collect()
    }

    fn replacement_needs_withdrawal_slot(&self, id: &str) -> bool {
        self.withdrawals.len() >= MAX_TRACKED && self.server_of(id).is_some()
    }

    fn forget_server(&mut self, server: u32) {
        self.shown.retain(|shown| shown.server != server);
        self.withdrawals.remove(&server);
        self.closing_requests.remove(&server);
    }

    pub fn response(&mut self, server: u32, signal: Signal) -> Option<NotificationResponse> {
        if self.withdrawals.contains_key(&server) {
            if matches!(signal, Signal::Closed(_)) {
                self.forget_server(server);
            }
            return None;
        }
        let matches = |shown: &Shown| shown.server == server && signal.matches(&shown.action);
        if self.shown.iter().any(matches) {
            return self.apply_signal(server, signal);
        }
        if self.posting.as_ref().is_some_and(|(expected, action)| {
            expected.is_none_or(|expected| server == expected) && signal.matches(action)
        }) {
            self.early.push_back((server, signal));
            if self.early.len() > MAX_EARLY {
                self.early.pop_front();
            }
        }
        None
    }

    fn apply_signal(&mut self, server: u32, signal: Signal) -> Option<NotificationResponse> {
        let at = self
            .shown
            .iter()
            .position(|shown| shown.server == server && signal.matches(&shown.action))?;
        let shown = &mut self.shown[at];
        if let Signal::Closed(reason) = signal {
            let shown = self.shown.remove(at)?;
            self.closing_requests.remove(&server);
            return (reason == CLOSED_BY_USER
                && shown.eligible
                && !shown.clicked
                && shown.dismissible)
                .then(|| NotificationResponse {
                    id: shown.id,
                    action: "close".into(),
                    activation_token: None,
                    info: shown.info,
                });
        }
        if !shown.eligible || shown.clicked {
            return None;
        }
        let token = match signal {
            Signal::Activation(received, token) => {
                if let Some(token) = valid_token(token) {
                    shown.activation = Some((received, token));
                }
                return None;
            }
            Signal::Action(_, token) => token,
            Signal::Closed(_) => unreachable!(),
        };
        shown.clicked = true;
        Some(NotificationResponse {
            id: shown.id.clone(),
            action: "click".into(),
            activation_token: token.or_else(|| {
                shown
                    .activation
                    .take()
                    .filter(|(at, _)| at.elapsed() < ACTIVATION_WAIT)
                    .map(|(_, token)| token)
            }),
            info: shown.info.clone(),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Backend {
    #[default]
    Desktop,
    Portal,
}

impl Backend {
    const ALL: [Self; 2] = [Self::Desktop, Self::Portal];

    fn other(self) -> Self {
        match self {
            Self::Desktop => Self::Portal,
            Self::Portal => Self::Desktop,
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Desktop => 0,
            Self::Portal => 1,
        }
    }

    fn endpoint(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Desktop => (DESTINATION, PATH, INTERFACE),
            Self::Portal => (PORTAL_DESTINATION, PORTAL_PATH, PORTAL_INTERFACE),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Service {
    backend: Backend,
    owner: Option<String>,
    markup: Option<bool>,
    portal_version: Option<u32>,
}

fn portal_id(id: u32) -> String {
    format!("ardia-{}-{id}", std::process::id())
}

#[derive(Default)]
struct BackendState {
    tracked: Mutex<Tracked>,
    service: Mutex<Service>,
}

struct Shared {
    states: [BackendState; 2],
    preferred: Mutex<Backend>,
    responder: Option<Responder>,
    bus: Option<String>,
    withdrawal_backoff: Duration,
}

async fn bus_of(address: Option<&str>) -> zbus::Result<zbus::Connection> {
    match address {
        Some(address) => zbus::connection::Builder::address(address)?.build().await,
        None => zbus::Connection::session().await,
    }
}

impl Shared {
    fn state(&self, backend: Backend) -> &BackendState {
        &self.states[backend.index()]
    }

    fn active_count(&self) -> usize {
        self.states
            .iter()
            .map(|state| state.tracked.lock().shown.len())
            .sum()
    }

    fn adopt(&self, backend: Backend, owner: Option<String>) {
        let state = self.state(backend);
        let mut known = state.service.lock();
        if known.owner != owner {
            state.tracked.lock().forget_all();
            *known = Service {
                backend,
                owner,
                markup: None,
                portal_version: None,
            };
        }
        if known.owner.is_some() {
            *self.preferred.lock() = backend;
        }
    }

    fn answer(&self, response: NotificationResponse) {
        if let Some(responder) = &self.responder {
            responder(response);
        }
    }
}

enum Job {
    Show(RichNotification, Option<PostDone>, Arc<PostCancellation>),
    Remove(HashSet<String>),
}

impl Job {
    fn rejected(self) {
        if let Self::Show(_, Some(done), _) = self {
            done(PostReport {
                failed: true,
                ..PostReport::default()
            });
        }
    }
}

#[derive(Default)]
struct Pending {
    posts: VecDeque<crate::counted::Counted<QueuedJob>>,
    removals: Option<crate::counted::Counted<QueuedJob>>,
    posting: Option<(String, Option<u64>, Arc<PostCancellation>)>,
    withdrawal_started: [u64; 2],
    withdrawal_completed: [u64; 2],
    closed: bool,
}

#[derive(Default)]
struct PostWait {
    waited: [bool; 2],
    pending: Option<(Capacity, u64)>,
}

#[derive(Clone, Copy)]
enum Capacity {
    Withdrawals(Backend),
    Shown(Backend),
}

impl Capacity {
    fn backend(self) -> Backend {
        match self {
            Self::Withdrawals(backend) | Self::Shown(backend) => backend,
        }
    }

    fn is_full(self, shared: &Shared) -> bool {
        match self {
            Self::Withdrawals(backend) => {
                shared.state(backend).tracked.lock().withdrawals.len() >= MAX_TRACKED
            }
            Self::Shown(_) => shared.active_count() >= MAX_TRACKED,
        }
    }
}

struct QueuedJob {
    job: Job,
    wait: PostWait,
}

impl QueuedJob {
    fn id(&self) -> &str {
        let Job::Show(note, _, _) = &self.job else {
            unreachable!();
        };
        &note.id
    }
}

#[derive(Default)]
struct JobQueue {
    pending: Mutex<Pending>,
    ready: Condvar,
}

impl JobQueue {
    fn push(&self, post: Job) {
        let mut pending = self.pending.lock();
        if pending.posts.len() == MAX_PENDING {
            drop(pending);
            post.rejected();
        } else {
            pending
                .posts
                .push_back(crate::counted::Counted::new(QueuedJob {
                    job: post,
                    wait: PostWait::default(),
                }));
            self.ready.notify_one();
        }
    }

    fn next_withdrawal_generation(&self, backend: Backend) -> u64 {
        self.pending.lock().withdrawal_started[backend.index()] + 1
    }

    fn withdrawal_started(&self, backend: Backend) -> u64 {
        let mut pending = self.pending.lock();
        let started = &mut pending.withdrawal_started[backend.index()];
        *started += 1;
        *started
    }

    fn withdrawal_finished(&self, backend: Backend, generation: u64) {
        let mut pending = self.pending.lock();
        let completed = &mut pending.withdrawal_completed[backend.index()];
        *completed = (*completed).max(generation);
        self.ready.notify_one();
    }

    fn withdrawal_slot_freed(&self) {
        let _pending = self.pending.lock();
        self.ready.notify_one();
    }

    fn flush_withdrawals(&self, generations: [u64; 2]) {
        let deadline = Instant::now() + WITHDRAWAL_SHUTDOWN_WAIT;
        let mut pending = self.pending.lock();
        while pending
            .withdrawal_completed
            .iter()
            .zip(generations)
            .any(|(&completed, requested)| completed < requested)
        {
            if self.ready.wait_until(&mut pending, deadline).timed_out() {
                break;
            }
        }
    }

    fn defer(&self, job: Job, wait: PostWait) {
        let mut pending = self.pending.lock();
        if let Job::Show(_, _, cancelled) = &job
            && cancelled.cancelled()
        {
            drop(pending);
            if let Job::Show(_, Some(done), cancelled) = job
                && !cancelled.explicitly_cancelled()
            {
                done(PostReport::default());
            }
            return;
        }
        if pending.closed || pending.posts.len() == MAX_PENDING {
            drop(pending);
            job.rejected();
        } else {
            pending
                .posts
                .push_front(crate::counted::Counted::new(QueuedJob { job, wait }));
        }
    }

    fn cancel_queued_post(&self, id: &str, token: u64) -> bool {
        let mut pending = self.pending.lock();
        let index = pending.posts.iter().position(|job| {
            matches!(&job.get().job, Job::Show(note, _, _) if note.id == id && note.post_token() == Some(token))
        });
        if index
            .and_then(|index| pending.posts.remove(index))
            .is_some()
        {
            self.ready.notify_one();
            return true;
        }
        pending
            .posting
            .as_ref()
            .is_some_and(|(active_id, active_token, cancellation)| {
                active_id == id && *active_token == Some(token) && cancellation.cancel()
            })
    }

    fn remove(&self, shared: &Shared, ids: &[String]) {
        let mut pending = self.pending.lock();
        let (cancelled, remaining): (VecDeque<_>, VecDeque<_>) = pending
            .posts
            .drain(..)
            .partition(|post| ids.iter().any(|id| id == post.get().id()));
        pending.posts = remaining;
        let posting = pending.posting.as_ref();
        if let Some((id, _, cancelled)) = posting
            && ids.contains(id)
        {
            cancelled.remove();
        }
        let mut relevant: HashSet<_> = ids
            .iter()
            .filter(|id| posting.is_some_and(|(posting, _, _)| posting == *id))
            .cloned()
            .collect();
        for state in &shared.states {
            let mut tracked = state.tracked.lock();
            tracked.suppress(ids);
            relevant.extend(
                tracked
                    .shown
                    .iter()
                    .map(|shown| &shown.id)
                    .chain(tracked.withdrawals.values())
                    .filter(|id| ids.contains(*id))
                    .cloned(),
            );
        }
        if !relevant.is_empty() {
            if let Some(removals) = pending.removals.as_mut()
                && let Job::Remove(ids) = &mut removals.get_mut().job
            {
                ids.extend(relevant);
            } else {
                pending.removals = Some(crate::counted::Counted::new(QueuedJob {
                    job: Job::Remove(relevant),
                    wait: PostWait::default(),
                }));
            }
            self.ready.notify_one();
        }
        if !cancelled.is_empty() {
            self.ready.notify_one();
        }
        drop(pending);
        for job in cancelled {
            job.run(|queued| {
                if let Job::Show(_, Some(done), _) = queued.job {
                    done(PostReport::default());
                }
            });
        }
    }

    fn next(&self, shared: &Shared) -> Option<crate::counted::Counted<QueuedJob>> {
        let mut pending = self.pending.lock();
        pending.posting = None;
        loop {
            if let Some(removals) = pending.removals.take() {
                return Some(removals);
            }
            let mut blocked = HashSet::new();
            let index = pending.posts.iter().position(|post| {
                if !pending.closed
                    && post
                        .get()
                        .wait
                        .pending
                        .is_some_and(|(capacity, generation)| {
                            pending.withdrawal_completed[capacity.backend().index()] < generation
                                && capacity.is_full(shared)
                        })
                {
                    blocked.insert(post.get().id());
                    return false;
                }
                !blocked.contains(post.get().id())
            });
            if let Some(post) = index.and_then(|index| pending.posts.remove(index)) {
                if let Job::Show(note, _, cancelled) = &post.get().job {
                    pending.posting = Some((note.id.clone(), note.post_token(), cancelled.clone()));
                }
                return Some(post);
            }
            if pending.closed {
                return None;
            }
            self.ready.wait(&mut pending);
        }
    }

    fn close(&self) {
        self.pending.lock().closed = true;
        self.ready.notify_one();
    }
}

pub struct DesktopNotifications {
    shared: Arc<Shared>,
    jobs: Mutex<Option<Arc<JobQueue>>>,
}

impl Drop for DesktopNotifications {
    fn drop(&mut self) {
        if let Some(jobs) = self.jobs.get_mut() {
            jobs.close();
        }
    }
}

impl Default for DesktopNotifications {
    fn default() -> Self {
        DesktopNotifications::answering(None, None)
    }
}

fn within_call_wait<T>(work: impl std::future::Future<Output = T>) -> Option<T> {
    async_io::block_on(within_wait(CALL_WAIT, work))
}

async fn within_wait<T>(wait: Duration, work: impl std::future::Future<Output = T>) -> Option<T> {
    futures_lite::future::or(async { Some(work.await) }, async {
        async_io::Timer::after(wait).await;
        None
    })
    .await
}

fn run<T>(work: impl std::future::Future<Output = zbus::Result<T>>) -> zbus::Result<T> {
    within_call_wait(work).unwrap_or_else(|| {
        Err(zbus::Error::Failure(
            "the notification service didn't answer".into(),
        ))
    })
}

async fn close(
    connection: &zbus::Connection,
    backend: Backend,
    owner: &str,
    server: u32,
) -> zbus::Result<()> {
    let (_, path, iface) = backend.endpoint();
    let reply = match backend {
        Backend::Desktop => {
            connection
                .call_method(
                    Some(owner),
                    path,
                    Some(iface),
                    "CloseNotification",
                    &(server,),
                )
                .await
        }
        Backend::Portal => {
            connection
                .call_method(
                    Some(owner),
                    path,
                    Some(iface),
                    "RemoveNotification",
                    &(portal_id(server),),
                )
                .await
        }
    };
    match reply {
        Ok(_) => Ok(()),
        Err(zbus::Error::MethodError(name, detail, _))
            if backend == Backend::Desktop
                && ((name.as_str() == "org.freedesktop.DBus.Error.Failed"
                    && detail.as_deref().is_none_or(str::is_empty))
                    || name.as_str() == "org.freedesktop.Notifications.InvalidNotification") =>
        {
            Ok(())
        }
        Err(problem) => Err(problem),
    }
}

async fn service_owner(connection: &zbus::Connection, name: &str) -> zbus::Result<Option<String>> {
    let reply = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &(name,),
        )
        .await;
    match reply {
        Ok(reply) => reply.body().deserialize::<String>().map(Some),
        Err(problem) if unavailable(&problem) => Ok(None),
        Err(problem) => Err(problem),
    }
}

fn unavailable(problem: &zbus::Error) -> bool {
    matches!(problem, zbus::Error::MethodError(name, _, _) if matches!(
        name.as_str(),
        "org.freedesktop.DBus.Error.NameHasNoOwner"
            | "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.AccessDenied"
            | "org.freedesktop.DBus.Error.UnknownMethod"
            | "org.freedesktop.DBus.Error.UnknownInterface"
            | "org.freedesktop.DBus.Error.UnknownObject"
    ))
}

async fn find_owner(
    connection: &zbus::Connection,
    backend: Backend,
    activate: bool,
) -> zbus::Result<Option<String>> {
    let (name, _, _) = backend.endpoint();
    let owner = service_owner(connection, name).await?;
    if owner.is_some() || !activate {
        return Ok(owner);
    }
    match connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "StartServiceByName",
            &(name, 0u32),
        )
        .await
    {
        Ok(_) => service_owner(connection, name).await,
        Err(problem) if unavailable(&problem) => Ok(None),
        Err(problem) => Err(problem),
    }
}

fn valid_token(token: String) -> Option<String> {
    (!token.is_empty() && token.len() <= 4096 && !token.contains('\0')).then_some(token)
}

fn portal_activation(parameters: &[Value<'_>]) -> Option<String> {
    parameters.iter().find_map(|parameter| {
        let token = match parameter {
            Value::Dict(dict) => dict.get::<_, String>(&"activation-token").ok().flatten()?,
            Value::Str(value) => value.to_string(),
            _ => return None,
        };
        valid_token(token)
    })
}

fn parse_signal(backend: Backend, message: &zbus::Message) -> Option<(u32, Signal)> {
    let header = message.header();
    let (_, path, iface) = backend.endpoint();
    if header.path()?.as_str() != path || header.interface()?.as_str() != iface {
        return None;
    }
    match (backend, header.member()?.as_str()) {
        (Backend::Desktop, "ActionInvoked") => {
            let (server, action) = message.body().deserialize::<(u32, String)>().ok()?;
            (action == "default").then_some((server, Signal::Action(action, None)))
        }
        (Backend::Desktop, "NotificationClosed") => {
            let (server, reason) = message.body().deserialize::<(u32, u32)>().ok()?;
            Some((server, Signal::Closed(reason)))
        }
        (Backend::Desktop, "ActivationToken") => {
            let (server, token) = message.body().deserialize::<(u32, String)>().ok()?;
            Some((server, Signal::Activation(Instant::now(), token)))
        }
        (Backend::Portal, "ActionInvoked") => {
            let body = message.body();
            let (id, action, parameters) = body
                .deserialize::<(String, String, Vec<Value<'_>>)>()
                .ok()?;
            let (_, server) = id.rsplit_once('-')?;
            let server = server.parse::<u32>().ok()?;
            (action.starts_with("open-") && id == portal_id(server)).then(|| {
                (
                    server,
                    Signal::Action(action, portal_activation(&parameters)),
                )
            })
        }
        _ => None,
    }
}

const SIGNAL_RULES: [&str; 4] = [
    "type='signal',interface='org.freedesktop.Notifications',path='/org/freedesktop/Notifications'",
    "type='signal',interface='org.freedesktop.portal.Notification',path='/org/freedesktop/portal/desktop'",
    "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.freedesktop.Notifications'",
    "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.freedesktop.portal.Desktop'",
];

async fn bus_match(connection: &zbus::Connection, method: &str, rule: &str) -> zbus::Result<()> {
    connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            method,
            &(rule,),
        )
        .await?;
    Ok(())
}

fn owner_changed(shared: &Shared, message: &zbus::Message) -> bool {
    let header = message.header();
    if header.sender().map(|sender| sender.as_str()) != Some("org.freedesktop.DBus")
        || header.interface().map(|interface| interface.as_str()) != Some("org.freedesktop.DBus")
        || header.member().map(|member| member.as_str()) != Some("NameOwnerChanged")
    {
        return false;
    }
    if let Ok((name, old, new)) = message.body().deserialize::<(String, String, String)>() {
        for backend in Backend::ALL {
            let state = shared.state(backend);
            let mut service = state.service.lock();
            if name == backend.endpoint().0
                && service.owner.as_deref() == Some(old.as_str())
                && old != new
            {
                state.tracked.lock().forget_all();
                service.owner = None;
                service.markup = None;
                service.portal_version = None;
            }
        }
    }
    true
}

fn listen(shared: &Arc<Shared>, connection: &zbus::Connection) -> zbus::Result<Arc<AtomicBool>> {
    let stream = zbus::MessageStream::from(connection);
    for (index, rule) in SIGNAL_RULES.iter().enumerate() {
        if let Err(problem) = run(bus_match(connection, "AddMatch", rule)) {
            for installed in &SIGNAL_RULES[..index] {
                let _ = run(bus_match(connection, "RemoveMatch", installed));
            }
            return Err(problem);
        }
    }
    let connection = connection.clone();
    let heard = shared.clone();
    let active = Arc::new(AtomicBool::new(true));
    let listening = active.clone();
    std::thread::Builder::new()
        .name("ardia-notification-responses".into())
        .spawn(move || {
            async_io::block_on(async {
                let mut stream = stream;
                while let Some(Ok(message)) = stream.next().await {
                    if owner_changed(&heard, &message) {
                        continue;
                    }
                    let response = Backend::ALL.into_iter().find_map(|backend| {
                        let (server, signal) = parse_signal(backend, &message)?;
                        let state = heard.state(backend);
                        let service = state.service.lock();
                        let header = message.header();
                        let sender = header.sender()?.as_str();
                        if service.owner.as_deref() != Some(sender) {
                            return None;
                        }
                        state.tracked.lock().response(server, signal)
                    });
                    if let Some(response) = response {
                        heard.answer(response);
                    }
                }
            });
            for rule in SIGNAL_RULES {
                let _ = run(bus_match(&connection, "RemoveMatch", rule));
            }
            listening.store(false, Ordering::Release);
        })
        .map_err(|problem| zbus::Error::Failure(problem.to_string()))?;
    Ok(active)
}

async fn markup_capable(connection: &zbus::Connection, owner: &str) -> zbus::Result<bool> {
    let reply = connection
        .call_method(Some(owner), PATH, Some(INTERFACE), "GetCapabilities", &())
        .await?;
    let capabilities = reply.body().deserialize::<Vec<String>>()?;
    Ok(capabilities.iter().any(|c| c == "body-markup"))
}

async fn notification_portal_version(
    connection: &zbus::Connection,
    owner: &str,
) -> zbus::Result<u32> {
    let reply = connection
        .call_method(
            Some(owner),
            PORTAL_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(PORTAL_INTERFACE, "version"),
        )
        .await?;
    u32::try_from(reply.body().deserialize::<zbus::zvariant::OwnedValue>()?)
        .map_err(zbus::Error::from)
}

fn require_silent_portal(
    shared: &Shared,
    connection: &zbus::Connection,
    owner: &str,
) -> zbus::Result<()> {
    let state = shared.state(Backend::Portal);
    let cached = {
        let service = state.service.lock();
        if service.backend == Backend::Portal && service.owner.as_deref() == Some(owner) {
            service.portal_version
        } else {
            None
        }
    };
    let version = match cached {
        Some(version) => version,
        None => {
            let version = run(notification_portal_version(connection, owner))?;
            let mut service = state.service.lock();
            if service.owner.as_deref() == Some(owner) && service.backend == Backend::Portal {
                service.portal_version = Some(version);
            }
            version
        }
    };
    if version < 2 {
        return Err(zbus::Error::Failure(
            "the notification portal cannot guarantee silence".into(),
        ));
    }
    Ok(())
}

fn adopt_service(
    shared: &Shared,
    connection: &zbus::Connection,
    backend: Backend,
    owner: String,
    capabilities: bool,
) -> Service {
    shared.adopt(backend, Some(owner.clone()));
    let state = shared.state(backend);
    let needs_markup =
        capabilities && backend == Backend::Desktop && state.service.lock().markup.is_none();
    if needs_markup && let Ok(markup) = run(markup_capable(connection, &owner)) {
        let mut known = state.service.lock();
        if known.owner.as_deref() == Some(&owner) && known.backend == backend {
            known.markup = Some(markup);
        }
    }
    state.service.lock().clone()
}

fn service_for_post(
    shared: &Shared,
    connection: &zbus::Connection,
    silent: bool,
) -> zbus::Result<Service> {
    let preferred = *shared.preferred.lock();
    let mut failure = None;
    for backend in [preferred, preferred.other()] {
        match run(find_owner(connection, backend, true)) {
            Ok(Some(owner)) => {
                if silent
                    && backend == Backend::Portal
                    && let Err(problem) = require_silent_portal(shared, connection, &owner)
                {
                    failure = Some(problem);
                    continue;
                }
                return Ok(adopt_service(shared, connection, backend, owner, true));
            }
            Ok(None) => shared.adopt(backend, None),
            Err(problem) => failure = Some(problem),
        }
    }
    Err(failure.unwrap_or_else(|| {
        zbus::Error::Failure("no desktop notification service is available".into())
    }))
}

fn icon_bytes(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_ICON_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (!bytes.is_empty() && bytes.len() as u64 <= MAX_ICON_BYTES).then_some(bytes)
}

fn inline_icon(bytes: &[u8]) -> Option<Value<'static>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let fitted = if decoded.width() > 128 || decoded.height() > 128 {
        decoded.thumbnail(128, 128)
    } else {
        decoded
    };
    let rgba = fitted.into_rgba8();
    let (width, height) = rgba.dimensions();
    Some(Value::from(Structure::from((
        width as i32,
        height as i32,
        (width * 4) as i32,
        true,
        8i32,
        4i32,
        rgba.into_raw(),
    ))))
}

struct WithdrawalLane {
    deadline: Arc<Mutex<Option<Instant>>>,
    wake: async_mpsc::Sender<crate::counted::Counted<()>>,
}

impl WithdrawalLane {
    fn new() -> (Self, async_mpsc::Receiver<crate::counted::Counted<()>>) {
        let (wake, changes) = async_mpsc::channel(1);
        (
            Self {
                deadline: Arc::default(),
                wake,
            },
            changes,
        )
    }

    fn schedule(&mut self, at: Instant) {
        let mut deadline = self.deadline.lock();
        if deadline.is_none_or(|previous| at < previous) {
            *deadline = Some(at);
            let _ = self.wake.try_send(crate::counted::Counted::new(()));
        }
    }
}

struct Withdrawals {
    lanes: [WithdrawalLane; 2],
    _shutdown: oneshot::Sender<()>,
}

impl Withdrawals {
    fn start(
        shared: Arc<Shared>,
        jobs: Arc<JobQueue>,
        connection: zbus::Connection,
    ) -> std::io::Result<Self> {
        let (desktop, desktop_changes) = WithdrawalLane::new();
        let (portal, portal_changes) = WithdrawalLane::new();
        let desktop_deadline = desktop.deadline.clone();
        let portal_deadline = portal.deadline.clone();
        let (shutdown, stopping) = oneshot::channel();
        crate::counted::thread_under(
            "ardia-notification-withdrawals",
            crate::counted::token(),
            move || {
                async_io::block_on(futures_lite::future::or(
                    async {
                        let _ = stopping.await;
                    },
                    async {
                        futures::future::join(
                            withdrawal_lane(
                                &shared,
                                &jobs,
                                &connection,
                                Backend::Desktop,
                                desktop_deadline,
                                desktop_changes,
                            ),
                            withdrawal_lane(
                                &shared,
                                &jobs,
                                &connection,
                                Backend::Portal,
                                portal_deadline,
                                portal_changes,
                            ),
                        )
                        .await;
                    },
                ))
            },
        )?;
        Ok(Self {
            lanes: [desktop, portal],
            _shutdown: shutdown,
        })
    }

    fn schedule(&mut self, backend: Backend, at: Instant) {
        self.lanes[backend.index()].schedule(at);
    }
}

async fn withdrawal_lane(
    shared: &Shared,
    jobs: &JobQueue,
    connection: &zbus::Connection,
    backend: Backend,
    deadline: Arc<Mutex<Option<Instant>>>,
    mut changes: async_mpsc::Receiver<crate::counted::Counted<()>>,
) {
    loop {
        let (at, due) = {
            let mut deadline = deadline.lock();
            if deadline.is_some_and(|at| at <= Instant::now()) {
                (deadline.take(), true)
            } else {
                (*deadline, false)
            }
        };
        if let Some(at) = at {
            if !due {
                let open =
                    futures_lite::future::or(async { changes.next().await.is_some() }, async {
                        async_io::Timer::at(at).await;
                        true
                    })
                    .await;
                if !open {
                    return;
                }
                continue;
            }
            let generation = jobs.withdrawal_started(backend);
            let state = shared.state(backend);
            let owner = state.service.lock().owner.clone();
            if let Some(owner) = owner {
                withdraw_batch(state, connection, backend, &owner, CLOSE_ATTEMPTS, || {
                    jobs.withdrawal_slot_freed();
                })
                .await;
                if !state.tracked.lock().closing_servers(None).is_empty() {
                    let mut deadline = deadline.lock();
                    deadline.get_or_insert_with(|| Instant::now() + shared.withdrawal_backoff);
                }
            }
            jobs.withdrawal_finished(backend, generation);
        } else if changes.next().await.is_none() {
            return;
        }
    }
}

async fn withdraw_batch(
    state: &BackendState,
    connection: &zbus::Connection,
    backend: Backend,
    owner: &str,
    attempts: usize,
    slot_freed: impl Fn(),
) {
    let claim = NEXT_WITHDRAWAL.fetch_add(1, Ordering::Relaxed);
    let servers = {
        let known = state.service.lock();
        if known.owner.as_deref() != Some(owner) {
            return;
        }
        let mut tracked = state.tracked.lock();
        let servers = tracked.closing_servers(None);
        for &server in &servers {
            tracked.closing_requests.insert(server, claim);
        }
        servers
    };
    let slot_freed = &slot_freed;
    futures::future::join_all(servers.into_iter().map(|server| async move {
        let mut closed = false;
        for attempt in 0..attempts {
            if state.tracked.lock().closing_requests.get(&server) != Some(&claim) {
                return;
            }
            match within_wait(CALL_WAIT, close(connection, backend, owner, server)).await {
                Some(Ok(())) => {
                    closed = true;
                    break;
                }
                None => break,
                Some(Err(_)) if attempt + 1 < attempts => {
                    async_io::Timer::after(Duration::from_millis(100)).await;
                }
                Some(Err(problem)) => {
                    log::debug!("[notifications] a withdrawal will be retried: {problem}");
                }
            }
        }
        {
            let mut tracked = state.tracked.lock();
            if tracked.closing_requests.get(&server) == Some(&claim) {
                tracked.closing_requests.remove(&server);
                if closed {
                    tracked.forget_server(server);
                }
            }
        }
        if closed {
            slot_freed();
        }
    }))
    .await;
}

enum Slot {
    Available,
    Evicted(Backend),
    Closing(Backend),
}

fn reserve_slot(
    shared: &Shared,
    connection: &zbus::Connection,
    id: &str,
    cancelled: &PostCancellation,
) -> zbus::Result<Slot> {
    if shared.active_count() < MAX_TRACKED
        || shared
            .states
            .iter()
            .any(|state| state.tracked.lock().server_of(id).is_some())
    {
        return Ok(Slot::Available);
    }
    if let Some(backend) = Backend::ALL.into_iter().find(|&backend| {
        shared
            .state(backend)
            .tracked
            .lock()
            .shown
            .iter()
            .any(|entry| entry.closing)
    }) {
        return Ok(Slot::Closing(backend));
    }
    let mut candidates = Vec::new();
    for backend in Backend::ALL {
        let state = shared.state(backend);
        let service = state.service.lock();
        let Some(owner) = &service.owner else {
            continue;
        };
        candidates.extend(
            state
                .tracked
                .lock()
                .shown
                .iter()
                .filter(|entry| entry.id != id && !entry.closing)
                .map(|entry| (entry.since, backend, owner.clone(), entry.server)),
        );
    }
    candidates.sort_by_key(|&(since, _, _, _)| since);
    let deadline = Instant::now() + CALL_WAIT;
    for (_, backend, owner, server) in candidates {
        if cancelled.cancelled() || shared.active_count() < MAX_TRACKED {
            return Ok(Slot::Available);
        }
        let tracker = &shared.state(backend).tracked;
        if tracker.lock().withdrawals.len() >= MAX_TRACKED - 1 {
            continue;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let result = async_io::block_on(within_wait(
            remaining.min(EVICTION_WAIT),
            close(connection, backend, &owner, server),
        ));
        let mut tracked = tracker.lock();
        match result {
            Some(Ok(())) => {
                tracked.forget_server(server);
                return Ok(Slot::Available);
            }
            Some(Err(zbus::Error::MethodError(..))) => tracked.demote_eviction_candidate(server),
            _ => {
                tracked.defer_withdrawal(server);
                return Ok(Slot::Evicted(backend));
            }
        }
    }
    if cancelled.cancelled() || shared.active_count() < MAX_TRACKED {
        return Ok(Slot::Available);
    }
    Err(zbus::Error::Failure(
        "no notification tracking slot is available".into(),
    ))
}

fn await_post<T>(
    tracked: &Mutex<Tracked>,
    work: impl std::future::Future<Output = zbus::Result<T>>,
    done: &mut Option<PostDone>,
) -> (Option<zbus::Result<T>>, bool) {
    let mut work = std::pin::pin!(work);
    if let Some(reply) = within_call_wait(work.as_mut()) {
        return (Some(reply), false);
    }
    tracked.lock().finish_post();
    if let Some(done) = done.take() {
        done(PostReport {
            failed: true,
            ..PostReport::default()
        });
    }
    (within_call_wait(work), true)
}

fn post_to(
    shared: &Shared,
    connection: &zbus::Connection,
    service: Service,
    note: &RichNotification,
    cancelled: &PostCancellation,
    done: &mut Option<PostDone>,
    withdrawals: &mut Withdrawals,
) -> zbus::Result<Option<Capacity>> {
    let owner = service
        .owner
        .as_deref()
        .ok_or_else(|| zbus::Error::Failure("notification service disappeared".into()))?;
    let state = shared.state(service.backend);
    let (_, path, iface) = service.backend.endpoint();
    let summary = dbus_text(&note.title, MAX_TITLE_BYTES);
    let body = shown_body(note).replace('\0', "");
    let icon = note.icon.as_deref().and_then(icon_bytes);
    let desktop = service.backend == Backend::Desktop;
    let previous_backend = service.backend.other();
    let previous = shared.state(previous_backend);
    if cancelled.cancelled() {
        return Ok(None);
    }
    if state.tracked.lock().withdrawals.len() >= MAX_TRACKED {
        return Ok(Some(Capacity::Withdrawals(service.backend)));
    }
    if previous
        .tracked
        .lock()
        .replacement_needs_withdrawal_slot(&note.id)
    {
        return Ok(Some(Capacity::Withdrawals(previous_backend)));
    }
    match reserve_slot(shared, connection, &note.id, cancelled)? {
        Slot::Available => {}
        Slot::Evicted(backend) => {
            withdrawals.schedule(backend, Instant::now() + shared.withdrawal_backoff)
        }
        Slot::Closing(backend) => return Ok(Some(Capacity::Shown(backend))),
    }
    if cancelled.cancelled() {
        return Ok(None);
    }
    let portal_server = (!desktop).then(|| NEXT_PORTAL_ID.fetch_add(1, Ordering::Relaxed));
    let action = if shared.responder.is_none() {
        String::new()
    } else if desktop {
        "default".to_owned()
    } else {
        format!("open-{}", NEXT_ACTION.fetch_add(1, Ordering::Relaxed))
    };
    state.tracked.lock().begin_post(portal_server, &action);
    let (posted, copied, late) = match service.backend {
        Backend::Desktop => {
            let body = if service.markup == Some(false) {
                body
            } else {
                escaped(&body)
            };
            let desktop = desktop_entry();
            let mut hints = HashMap::from([("desktop-entry", Value::from(desktop.as_str()))]);
            if note.silent {
                hints.insert("suppress-sound", Value::from(true));
            }
            let image = icon.as_deref().and_then(inline_icon);
            let copied = image.is_some();
            if let Some(image) = image {
                hints.insert("image-data", image);
            }
            let actions = if action.is_empty() {
                &[][..]
            } else {
                &[action.as_str(), "Open"][..]
            };
            let (posted, late) = await_post(
                &state.tracked,
                async {
                    if cancelled.cancelled() {
                        return Err(zbus::Error::Failure("notification post cancelled".into()));
                    }
                    let reply = connection
                        .call_method(
                            Some(owner),
                            path,
                            Some(iface),
                            "Notify",
                            &(
                                "Ardia",
                                0u32,
                                desktop.as_str(),
                                summary.as_str(),
                                body.as_str(),
                                actions,
                                hints,
                                -1i32,
                            ),
                        )
                        .await?;
                    reply.body().deserialize()
                },
                done,
            );
            (posted, copied, late)
        }
        Backend::Portal => {
            let server =
                portal_server.expect("the portal reserves its notification ID before posting");
            let id = portal_id(server);
            let mut hints = HashMap::from([
                ("title", Value::from(summary.as_str())),
                ("body", Value::from(body.as_str())),
            ]);
            if !action.is_empty() {
                hints.insert("default-action", Value::from(action.as_str()));
            }
            if note.silent {
                hints.insert("sound", Value::from("silent"));
            }
            let copied = icon.is_some();
            if let Some(icon) = icon {
                hints.insert(
                    "icon",
                    Value::from(Structure::from(("bytes", Value::from(icon)))),
                );
            }
            let (posted, late) = await_post(
                &state.tracked,
                async {
                    if cancelled.cancelled() {
                        return Err(zbus::Error::Failure("notification post cancelled".into()));
                    }
                    connection
                        .call_method(
                            Some(owner),
                            path,
                            Some(iface),
                            "AddNotification",
                            &(id, hints),
                        )
                        .await?;
                    Ok(server)
                },
                done,
            );
            let posted = posted.or(Some(Ok(server)));
            (posted, copied, late)
        }
    };
    let (answered, superseded, accepted) = {
        let known = state.service.lock();
        let mut tracked = state.tracked.lock();
        if known.owner.as_deref() != Some(owner) || known.backend != service.backend {
            tracked.finish_post();
            return Err(zbus::Error::Failure(
                "notification service changed while posting".into(),
            ));
        }
        let result = match posted {
            Some(result) if !late || result.is_ok() => result,
            _ => Err(zbus::Error::Failure(
                "the notification service didn't answer before cleanup ended".into(),
            )),
        };
        let added = result.map(|server| {
            let superseded = tracked
                .server_of(&note.id)
                .filter(|previous| *previous != server);
            let closing = late || !cancelled.commit();
            let answered = tracked.add_post(Shown {
                id: note.id.clone(),
                server,
                dismissible: note.dismissible,
                info: note.info.clone(),
                eligible: !closing,
                closing,
                clicked: false,
                action,
                activation: None,
                since: Instant::now(),
            });
            (
                answered,
                if closing { Some(server) } else { superseded },
                !closing,
            )
        });
        tracked.finish_post();
        added?
    };
    let icon = if copied {
        IconPosted::Copied
    } else if note.icon.is_some() {
        IconPosted::Rejected(None)
    } else {
        IconPosted::None
    };
    let cross_backend_predecessor = if accepted {
        let mut tracked = previous.tracked.lock();
        tracked
            .server_of(&note.id)
            .inspect(|server| tracked.defer_withdrawal(*server))
    } else {
        None
    };
    if !cancelled.explicitly_cancelled()
        && let Some(done) = done.take()
    {
        done(PostReport {
            icon,
            ..PostReport::default()
        });
    }
    if let Some(response) = answered {
        shared.answer(response);
    }
    if superseded.is_some() {
        withdrawals.schedule(service.backend, Instant::now());
    }
    if cross_backend_predecessor.is_some() {
        withdrawals.schedule(previous_backend, Instant::now());
    }
    Ok(None)
}

fn show(
    shared: &Shared,
    connection: &zbus::Connection,
    note: &RichNotification,
    cancelled: &PostCancellation,
    done: &mut Option<PostDone>,
    withdrawals: &mut Withdrawals,
) -> zbus::Result<Option<Capacity>> {
    let service = service_for_post(shared, connection, note.silent)?;
    let backend = service.backend;
    match post_to(
        shared,
        connection,
        service,
        note,
        cancelled,
        done,
        withdrawals,
    ) {
        Err(problem) if unavailable(&problem) => {
            let fallback = backend.other();
            let Some(owner) = run(find_owner(connection, fallback, true))? else {
                return Err(problem);
            };
            if note.silent && fallback == Backend::Portal {
                require_silent_portal(shared, connection, &owner)?;
            }
            let service = adopt_service(shared, connection, fallback, owner, true);
            post_to(
                shared,
                connection,
                service,
                note,
                cancelled,
                done,
                withdrawals,
            )
        }
        outcome => outcome,
    }
}

fn work(shared: Arc<Shared>, jobs: Arc<JobQueue>) {
    let mut connection: Option<zbus::Connection> = None;
    let mut listener = None;
    let mut withdrawals = None;
    let mut explicit_removals = [0; 2];
    while let Some(queued) = jobs.next(&shared) {
        queued.run(|QueuedJob { job, mut wait }| {
            if connection.as_ref().is_some_and(zbus::Connection::is_closed) {
                withdrawals = None;
                explicit_removals = [0; 2];
                connection = None;
                listener = None;
                for backend in Backend::ALL {
                    shared.adopt(backend, None);
                }
            }
            if connection.is_none() {
                connection = run(bus_of(shared.bus.as_deref()))
                    .inspect_err(|problem| {
                        log::warn!("[notifications] the session bus isn't reachable: {problem}")
                    })
                    .ok();
            }
            if let Some(connection) = &connection
                && listener
                    .as_ref()
                    .is_none_or(|listener: &Arc<AtomicBool>| !listener.load(Ordering::Acquire))
            {
                listener = listen(&shared, connection)
                    .inspect_err(|problem| {
                        log::warn!("[notifications] responses can't be heard: {problem}")
                    })
                    .ok();
            }
            if let Some(connection) = &connection
                && withdrawals.is_none()
            {
                withdrawals = Withdrawals::start(shared.clone(), jobs.clone(), connection.clone())
                    .inspect_err(|problem| {
                        log::warn!("[notifications] withdrawals can't be started: {problem}")
                    })
                    .ok();
            }
            match job {
                Job::Show(note, mut done, cancelled) => {
                    let shown = match (&connection, &mut withdrawals) {
                        (Some(connection), Some(withdrawals)) => {
                            match show(
                                &shared,
                                connection,
                                &note,
                                &cancelled,
                                &mut done,
                                withdrawals,
                            ) {
                                Ok(Some(capacity)) if !wait.waited[capacity.backend().index()] => {
                                    let backend = capacity.backend();
                                    wait.waited[backend.index()] = true;
                                    wait.pending =
                                        Some((capacity, jobs.next_withdrawal_generation(backend)));
                                    if !cancelled.explicitly_cancelled() {
                                        jobs.defer(Job::Show(note, done, cancelled), wait);
                                        withdrawals.schedule(backend, Instant::now());
                                    }
                                    return;
                                }
                                Ok(Some(_)) => Err(zbus::Error::Failure(
                                    "no notification withdrawal slot is available".into(),
                                )),
                                Ok(None) => Ok(()),
                                Err(problem) => Err(problem),
                            }
                        }
                        _ => Err(zbus::Error::Failure(
                            "no session bus or withdrawal worker".into(),
                        )),
                    };
                    if cancelled.explicitly_cancelled() {
                        return;
                    }
                    if let Err(problem) = &shown {
                        log::warn!("[notifications] a notification wasn't shown: {problem}");
                    }
                    if let Some(done) = done {
                        done(PostReport {
                            failed: shown.is_err(),
                            ..PostReport::default()
                        });
                    }
                }
                Job::Remove(ids) => {
                    if let Some(withdrawals) = &mut withdrawals {
                        for backend in Backend::ALL {
                            if !shared
                                .state(backend)
                                .tracked
                                .lock()
                                .closing_servers(Some(&ids))
                                .is_empty()
                            {
                                explicit_removals[backend.index()] =
                                    jobs.next_withdrawal_generation(backend);
                                withdrawals.schedule(backend, Instant::now());
                            }
                        }
                    }
                }
            }
        });
    }
    jobs.flush_withdrawals(explicit_removals);
    drop(withdrawals);
    if let Some(connection) = connection {
        let _ = run(connection.close());
    }
}

impl DesktopNotifications {
    pub(super) fn answering(responder: Option<Responder>, bus: Option<String>) -> Self {
        DesktopNotifications {
            shared: Arc::new(Shared {
                states: Default::default(),
                preferred: Mutex::default(),
                responder,
                bus,
                withdrawal_backoff: CALL_WAIT,
            }),
            jobs: Mutex::new(None),
        }
    }

    fn send(&self, job: Job) {
        let queue = {
            let mut jobs = self.jobs.lock();
            if let Some(queue) = jobs.as_ref() {
                queue.clone()
            } else {
                let queue = Arc::new(JobQueue::default());
                let worker_queue = queue.clone();
                let shared = self.shared.clone();
                let started = crate::counted::thread_under(
                    "ardia-notifications-worker",
                    crate::counted::token(),
                    move || work(shared, worker_queue),
                );
                if let Err(problem) = started {
                    log::warn!("[notifications] notifications can't be shown: {problem}");
                    drop(jobs);
                    job.rejected();
                    return;
                }
                *jobs = Some(queue.clone());
                queue
            }
        };
        queue.push(job);
    }
}

impl Notifier for DesktopNotifications {
    fn post(&self, id: &str, title: &str, body: &str) {
        self.post_rich(&RichNotification {
            id: id.to_owned(),
            title: title.to_owned(),
            body: body.to_owned(),
            ..RichNotification::default()
        });
    }

    fn post_rich(&self, note: &RichNotification) {
        self.send(Job::Show(note.clone(), None, Arc::default()));
    }

    fn post_rich_reporting(&self, note: &RichNotification, done: PostDone) {
        self.send(Job::Show(note.clone(), Some(done), Arc::default()));
    }

    fn cancel_queued_post(&self, id: &str, token: u64) -> bool {
        self.jobs
            .lock()
            .as_ref()
            .is_some_and(|queue| queue.cancel_queued_post(id, token))
    }

    fn remove(&self, ids: &[String]) {
        let queue = self.jobs.lock().clone();
        if let Some(queue) = queue {
            queue.remove(&self.shared, ids);
        }
    }

    fn app_active(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use oo7::zbus::zvariant::OwnedValue;

    use super::*;

    fn note(id: &str) -> RichNotification {
        RichNotification {
            id: id.to_owned(),
            title: "Standup".into(),
            body: "In 5 minutes".into(),
            subtitle: Some("Calendar".into()),
            dismissible: true,
            info: vec![("tabId".into(), "7".into())],
            ..RichNotification::default()
        }
    }

    #[test]
    fn text_is_cut_on_character_boundaries_and_the_subtitle_leads_the_body() {
        assert_eq!(cut("héllo", 2), "h");
        assert_eq!(cut("abc", 10), "abc");
        assert_eq!(shown_body(&note("a")), "Calendar\nIn 5 minutes");
        let mut bare = note("b");
        bare.subtitle = None;
        assert_eq!(shown_body(&bare), "In 5 minutes");
        bare.body = "é".repeat(MAX_BODY_BYTES);
        assert!(shown_body(&bare).len() <= MAX_BODY_BYTES);
    }

    #[test]
    fn at_most_64_are_tracked_and_only_user_closes_of_dismissible_ones_answer() {
        let mut tracked = Tracked::default();
        let mut evicted = Vec::new();
        for n in 0..(MAX_TRACKED as u32 + 2) {
            if tracked.shown.len() == MAX_TRACKED {
                evicted.push(tracked.shown.pop_front().unwrap().server);
            }
            tracked.add(&format!("n{n}"), n + 1, n % 2 == 0, Vec::new(), true);
        }
        assert_eq!(evicted, vec![1, 2]);
        assert_eq!(tracked.server_of("n0"), None);
        assert_eq!(tracked.server_of("n2"), Some(3));
        let click = tracked
            .response(3, Signal::Action(String::new(), None))
            .unwrap();
        assert_eq!((click.id.as_str(), click.action.as_str()), ("n2", "click"));
        assert_eq!(
            tracked.response(3, Signal::Action(String::new(), None)),
            None
        );
        assert_eq!(tracked.response(5, Signal::Closed(1)), None);
        assert_eq!(tracked.response(6, Signal::Closed(CLOSED_BY_USER)), None);
        let closed = tracked.response(7, Signal::Closed(CLOSED_BY_USER)).unwrap();
        assert_eq!(closed.action, "close");
        tracked.suppress(&["n8".into(), "missing".into()]);
        assert_eq!(tracked.closing_servers(None), vec![9]);
        tracked.forget_server(9);
        assert_eq!(tracked.server_of("n8"), None);
    }

    type NotifyCall = (
        String,
        u32,
        String,
        String,
        String,
        Vec<String>,
        HashMap<String, OwnedValue>,
        i32,
    );

    #[test]
    fn markup_characters_are_shown_as_text() {
        assert_eq!(
            escaped("<b>hi</b> & 'x' \"y\""),
            "&lt;b&gt;hi&lt;/b&gt; &amp; &apos;x&apos; &quot;y&quot;"
        );
        assert_eq!(escaped("plain"), "plain");
        let mut tracked = Tracked::default();
        tracked.add("a", 5, true, Vec::new(), true);
        assert_eq!(
            tracked.response(77, Signal::Action(String::new(), None)),
            None
        );
        tracked.forget_all();
        assert_eq!(tracked.server_of("a"), None);
        assert!(tracked.add("b", 77, true, Vec::new(), true).is_none());
    }

    #[test]
    fn a_replacement_click_waits_for_the_matching_post_and_keeps_the_native_id() {
        let mut tracked = Tracked::default();
        let make = |action: &str| Shown {
            id: "replace".into(),
            server: 51,
            dismissible: true,
            info: vec![("post".into(), action.into())],
            eligible: true,
            closing: false,
            clicked: false,
            action: action.into(),
            activation: None,
            since: Instant::now(),
        };
        tracked.add_post(make("open-1"));
        tracked.begin_post(Some(51), "open-3");
        assert!(
            tracked
                .response(
                    51,
                    Signal::Action("open-2".into(), Some("old-token".into()))
                )
                .is_none()
        );
        assert!(tracked.early.is_empty());
        assert!(
            tracked
                .response(51, Signal::Action("open-3".into(), None))
                .is_none()
        );
        let click = tracked.add_post(make("open-3")).unwrap();
        assert_eq!(click.info[0].1, "open-3");
        assert!(click.activation_token.is_none());
        assert!(
            tracked
                .response(51, Signal::Action("open-3".into(), None))
                .is_none()
        );
        assert_eq!(tracked.server_of("replace"), Some(51));
        assert!(
            tracked
                .response(51, Signal::Closed(CLOSED_BY_USER))
                .is_none()
        );
        assert_eq!(tracked.server_of("replace"), None);
    }

    #[test]
    fn markup_budget_keeps_complete_entities() {
        let escaped = escaped(&"&".repeat(MAX_BODY_BYTES));
        assert!(escaped.len() <= MAX_BODY_BYTES);
        assert_eq!(escaped, "&amp;".repeat(MAX_BODY_BYTES / 5));
    }

    #[test]
    fn a_click_heard_before_its_notification_was_recorded_still_answers() {
        let mut tracked = Tracked::default();
        assert_eq!(
            tracked.response(899, Signal::Action(String::new(), None)),
            None
        );
        tracked.begin_post(None, "");
        assert!(tracked.add("old", 899, false, Vec::new(), true).is_none());
        assert_eq!(
            tracked.response(900, Signal::Action(String::new(), None)),
            None
        );
        for foreign in 0..(MAX_EARLY as u32 + 4) {
            assert_eq!(tracked.response(1000 + foreign, Signal::Closed(1)), None);
        }
        assert!(tracked.add("late", 900, false, Vec::new(), true).is_none());
        assert_eq!(
            tracked.response(901, Signal::Action(String::new(), None)),
            None
        );
        let added = tracked.add("early", 901, false, vec![("k".into(), "v".into())], true);
        let answered = added.expect("the early click answers");
        assert_eq!(answered.id, "early");
        assert_eq!(answered.action, "click");
        assert_eq!(tracked.server_of("early"), Some(901));
    }

    #[test]
    fn an_early_close_is_applied_after_an_early_click() {
        let mut tracked = Tracked::default();
        tracked.begin_post(None, "");
        tracked.response(42, Signal::Action(String::new(), None));
        tracked.response(42, Signal::Closed(CLOSED_BY_USER));
        let response = tracked.add("closed", 42, true, Vec::new(), true).unwrap();
        assert_eq!(response.action, "click");
        assert_eq!(tracked.server_of("closed"), None);
    }

    #[test]
    fn buffering_a_token_does_not_refresh_its_age() {
        for age in [Duration::ZERO, ACTIVATION_WAIT] {
            let mut tracked = Tracked::default();
            tracked.begin_post(None, "");
            tracked.response(
                42,
                Signal::Activation(Instant::now() - age, "valid-token".into()),
            );
            tracked.response(42, Signal::Action(String::new(), None));
            let response = tracked.add("early", 42, true, Vec::new(), true).unwrap();
            assert_eq!(
                response.activation_token.as_deref(),
                age.is_zero().then_some("valid-token")
            );
        }
    }

    #[derive(Debug)]
    enum Heard {
        Notify {
            summary: String,
            body: String,
            replaces: u32,
            icon: String,
            image: Option<OwnedValue>,
            actions: Vec<String>,
        },
        Close(u32),
        Portal(String),
        RemovePortal(String),
    }

    struct PrivateBus {
        daemon: std::process::Child,
        address: String,
    }

    impl PrivateBus {
        fn start() -> PrivateBus {
            use std::io::BufRead;
            let mut daemon = std::process::Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("dbus-daemon starts a private bus for this test");
            let mut address = String::new();
            std::io::BufReader::new(daemon.stdout.take().unwrap())
                .read_line(&mut address)
                .expect("the private bus prints its address");
            PrivateBus {
                daemon,
                address: address.trim().to_owned(),
            }
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    fn fake_service(
        address: String,
        heard: mpsc::Sender<Heard>,
        ready: mpsc::Sender<()>,
    ) -> mpsc::Receiver<()> {
        fake_backend(Backend::Desktop, address, heard, ready)
    }

    fn fake_backend(
        backend: Backend,
        address: String,
        heard: mpsc::Sender<Heard>,
        ready: mpsc::Sender<()>,
    ) -> mpsc::Receiver<()> {
        let (gone, went) = mpsc::channel();
        std::thread::spawn(move || {
            async_io::block_on(async {
                let (destination, path, interface) = backend.endpoint();
                let connection = zbus::connection::Builder::address(address.as_str())?
                    .build()
                    .await?;
                let mut stream = zbus::MessageStream::from(&connection);
                connection.request_name(destination).await?;
                let _ = ready.send(());
                let mut next = 41u32;
                let mut deferred = None;
                let mut deferred_post = None;
                let mut failed_closes = 0usize;
                let mut hold_next_close = false;
                let mut hold_all_closes = false;
                let mut held_closes = VecDeque::new();
                let mut deferred_close = None;
                let mut portal_version = 2u32;
                let mut capabilities_attempts = 0;
                let mut portal_posts = 0;
                let mut slow_next_portal_removal = false;
                while let Some(message) = stream.next().await {
                    let Ok(message) = message else { continue };
                    let header = message.header();
                    if header.message_type() != zbus::message::Type::MethodCall {
                        continue;
                    }
                    match header.member().map(|m| m.as_str().to_owned()).as_deref() {
                        Some("Notify") => {
                            let (_, replaces, icon, summary, body, actions, mut hints, _): NotifyCall =
                                message.body().deserialize()?;
                            let click = actions.first().cloned().unwrap_or_default();
                            let hold_click = summary == "Wait for click";
                            let hold_post = summary == "Wait for post";
                            let fail = summary == "Failed post";
                            let denied = summary == "Denied post";
                            let _ = heard.send(Heard::Notify {
                                summary,
                                body,
                                replaces,
                                icon,
                                image: hints.remove("image-data"),
                                actions,
                            });
                            if fail || denied {
                                let error = if fail {
                                    "org.freedesktop.Notifications.Failed"
                                } else {
                                    "org.freedesktop.DBus.Error.AccessDenied"
                                };
                                connection
                                    .reply_error(
                                        &header,
                                        error,
                                        &("post failed",),
                                    )
                                    .await?;
                                continue;
                            }
                            next += 1;
                            let server = if replaces == 0 { next } else { replaces };
                            if hold_post {
                                deferred_post = Some((message.clone(), server, click));
                                continue;
                            }
                            connection.reply(&header, &(server,)).await?;
                            if hold_click {
                                deferred =
                                    Some((header.sender().map(|name| name.to_owned()), server, click));
                                continue;
                            }
                            let action = if next == 42 { click.as_str() } else { "other" };
                            if next == 42 {
                                connection
                                    .emit_signal(
                                        header.sender().cloned(),
                                        PATH,
                                        INTERFACE,
                                        "ActivationToken",
                                        &(server, "wayland-token"),
                                    )
                                    .await?;
                            }
                            connection
                                .emit_signal(
                                    header.sender().cloned(),
                                    PATH,
                                    INTERFACE,
                                    "ActionInvoked",
                                    &(server, action),
                                )
                                .await?;
                        }
                        Some("CloseNotification") => {
                            let (server,): (u32,) = message.body().deserialize()?;
                            let _ = heard.send(Heard::Close(server));
                            if hold_all_closes {
                                held_closes.push_back(message.clone());
                                continue;
                            }
                            if std::mem::take(&mut hold_next_close) {
                                deferred_close = Some(message.clone());
                                continue;
                            }
                            if server == 1001 {
                                connection
                                    .reply_error(&header, "org.freedesktop.DBus.Error.Failed", &())
                                    .await?;
                            } else if server == 1000 || failed_closes > 0 {
                                failed_closes = failed_closes.saturating_sub(1);
                                connection
                                    .reply_error(
                                        &header,
                                        "org.freedesktop.Notifications.Failed",
                                        &("close failed",),
                                    )
                                    .await?;
                            } else {
                                connection.reply(&header, &()).await?;
                            }
                        }
                        Some("GetCapabilities") => {
                            capabilities_attempts += 1;
                            if capabilities_attempts == 1 {
                                connection
                                    .reply_error(
                                        &header,
                                        "org.freedesktop.Notifications.Failed",
                                        &("capabilities failed",),
                                    )
                                    .await?;
                            } else {
                                connection.reply(&header, &(vec!["body-markup"],)).await?;
                            }
                        }
                        Some("FailNextClose") => {
                            failed_closes = 1;
                            connection.reply(&header, &()).await?;
                        }
                        Some("HoldClose") => {
                            hold_next_close = true;
                            connection.reply(&header, &()).await?;
                        }
                        Some("HoldAllCloses") => {
                            hold_all_closes = true;
                            connection.reply(&header, &()).await?;
                        }
                        Some("FinishOneClose") => {
                            if let Some(message) = held_closes.pop_front() {
                                connection.reply(&message.header(), &()).await?;
                            }
                            connection.reply(&header, &()).await?;
                        }
                        Some(method @ ("FinishClose" | "FailHeldClose")) => {
                            if let Some(message) = deferred_close.take() {
                                if method == "FailHeldClose" {
                                    connection
                                        .reply_error(
                                            &message.header(),
                                            "org.freedesktop.Notifications.Failed",
                                            &("close failed",),
                                        )
                                        .await?;
                                } else {
                                    connection.reply(&message.header(), &()).await?;
                                }
                            }
                            connection.reply(&header, &()).await?;
                        }
                        Some("FailCloseBatch") => {
                            failed_closes = CLOSE_ATTEMPTS;
                            connection.reply(&header, &()).await?;
                        }
                        Some("PortalV1") => {
                            portal_version = 1;
                            connection.reply(&header, &()).await?;
                        }
                        Some("Get") => {
                            let (interface, property): (String, String) =
                                message.body().deserialize()?;
                            assert_eq!((interface.as_str(), property.as_str()), (PORTAL_INTERFACE, "version"));
                            connection.reply(&header, &Value::from(portal_version)).await?;
                        }
                        Some("FinishPost") => {
                            if let Some((posted, server, action)) = deferred_post.take() {
                                let posted = posted.header();
                                connection
                                    .emit_signal(
                                        posted.sender().cloned(),
                                        PATH,
                                        INTERFACE,
                                        "ActionInvoked",
                                        &(server, action),
                                    )
                                    .await?;
                                connection.reply(&posted, &(server,)).await?;
                            }
                            connection.reply(&header, &()).await?;
                        }
                        Some("AddNotification") => {
                            let (id, hints): (String, HashMap<String, OwnedValue>) =
                                message.body().deserialize()?;
                            let action = hints.get("default-action").map(<&str>::try_from).transpose()?.unwrap_or_default();
                            let _ = heard.send(Heard::Portal(id.clone()));
                            match <&str>::try_from(&hints["title"])? {
                                "Hold portal reply" => continue,
                                "Rejected portal post" => {
                                    connection.reply_error(&header, "org.freedesktop.DBus.Error.Failed", &("rejected",)).await?;
                                    continue;
                                }
                                "Denied portal post" => {
                                    connection.reply_error(&header, "org.freedesktop.DBus.Error.UnknownMethod", &("unsupported",)).await?;
                                    continue;
                                }
                                _ => {}
                            }
                            connection.reply(&header, &()).await?;
                            portal_posts += 1;
                            if portal_posts == 2 {
                                connection
                                    .emit_signal(
                                        header.sender().cloned(),
                                        path,
                                        interface,
                                        "ActionInvoked",
                                        &(id, action, vec![Value::from(HashMap::from([
                                            ("activation-token", Value::from("portal-wayland-token"))
                                        ]))]),
                                    )
                                    .await?;
                            }
                        }
                        Some("RemoveNotification") => {
                            let (id,): (String,) = message.body().deserialize()?;
                            let _ = heard.send(Heard::RemovePortal(id));
                            if std::mem::take(&mut hold_next_close) {
                                deferred_close = Some(message.clone());
                                continue;
                            }
                            if failed_closes > 0 {
                                failed_closes -= 1;
                                connection
                                    .reply_error(&header, "org.freedesktop.DBus.Error.Failed", &("close failed",))
                                    .await?;
                                continue;
                            }
                            if std::mem::take(&mut slow_next_portal_removal) {
                                async_io::Timer::after(Duration::from_millis(175)).await;
                            }
                            connection.reply(&header, &()).await?;
                        }
                        Some("SlowNextPortalRemoval") => {
                            slow_next_portal_removal = true;
                            connection.reply(&header, &()).await?;
                        }
                        Some("ClickDeferred") => {
                            if let Some((recipient, server, action)) = deferred.take() {
                                let _ = connection
                                    .emit_signal(
                                        recipient,
                                        PATH,
                                        INTERFACE,
                                        "ActionInvoked",
                                        &(server, action),
                                    )
                                    .await;
                            }
                            connection.reply(&header, &()).await?;
                        }
                        Some("ReleaseAndClick") => {
                            connection.release_name(destination).await?;
                            if let Some((recipient, server, action)) = deferred.take() {
                                connection.emit_signal(recipient, path, interface, "ActionInvoked", &(server, action)).await?;
                            }
                            connection.reply(&header, &()).await?;
                        }
                        Some("Quit") => {
                            connection.release_name(destination).await?;
                            connection.reply(&header, &()).await?;
                            break;
                        }
                        _ => {}
                    }
                }
                zbus::Result::Ok(())
            })
            .expect("the fake notification service runs");
            let _ = gone.send(());
        });
        went
    }

    fn call_fake_service(address: &str, method: &str) {
        call_fake_backend(address, Backend::Desktop, method);
    }

    fn call_fake_backend(address: &str, backend: Backend, method: &str) {
        run(async {
            let connection = zbus::connection::Builder::address(address)?.build().await?;
            let (destination, path, interface) = backend.endpoint();
            connection
                .call_method(Some(destination), path, Some(interface), method, &())
                .await?;
            zbus::Result::Ok(())
        })
        .expect("the fake service answers");
    }

    #[test]
    fn a_restarted_service_that_reuses_an_id_answers_the_new_notification() {
        let bus = PrivateBus::start();
        let wait = std::time::Duration::from_secs(10);
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        let first = fake_service(bus.address.clone(), heard.clone(), ready.clone());
        readied
            .recv_timeout(wait)
            .expect("the first service starts");
        let (clicked, clicks) = mpsc::channel();
        let clicked = parking_lot::Mutex::new(clicked);
        let notifier = DesktopNotifications::answering(
            Some(Arc::new(move |response| {
                let _ = clicked.lock().send(response);
            })),
            Some(bus.address.clone()),
        );
        let mut before = note("before");
        before.title = "Wait for click".into();
        let (posted, posts) = mpsc::channel();
        notifier.post_rich_reporting(
            &before,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(wait).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(!posts.recv_timeout(wait).unwrap().failed);
        assert_eq!(
            notifier
                .shared
                .state(Backend::Desktop)
                .tracked
                .lock()
                .server_of("before"),
            Some(42)
        );
        call_fake_service(&bus.address, "Quit");
        first
            .recv_timeout(wait)
            .expect("the first service leaves the bus");
        let _second = fake_service(bus.address.clone(), heard, ready);
        readied
            .recv_timeout(wait)
            .expect("the restarted service starts");
        notifier.post_rich(&note("after"));
        assert!(matches!(
            hearing.recv_timeout(wait).unwrap(),
            Heard::Notify { replaces: 0, .. }
        ));
        let click = clicks
            .recv_timeout(wait)
            .expect("the restarted service's click comes back");
        assert_eq!(click.id, "after");
        assert_eq!(
            notifier
                .shared
                .state(Backend::Desktop)
                .tracked
                .lock()
                .server_of("before"),
            None
        );
        assert!(
            clicks
                .recv_timeout(std::time::Duration::from_millis(300))
                .is_err()
        );
    }

    #[test]
    fn a_daemon_that_releases_its_name_cannot_answer_even_while_connected() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let (clicked, clicks) = mpsc::channel();
        let notifier = DesktopNotifications::answering(
            Some(Arc::new(move |response| {
                let _ = clicked.send(response);
            })),
            Some(bus.address.clone()),
        );
        let mut held = note("released-owner");
        held.title = "Wait for click".into();
        let (posted, posts) = mpsc::channel();
        notifier.post_rich_reporting(&held, Box::new(move |report| posted.send(report).unwrap()));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(!posts.recv_timeout(CALL_WAIT).unwrap().failed);
        call_fake_service(&bus.address, "ReleaseAndClick");
        assert!(clicks.recv_timeout(Duration::from_millis(250)).is_err());
        assert_eq!(
            notifier
                .shared
                .state(Backend::Desktop)
                .tracked
                .lock()
                .server_of("released-owner"),
            None
        );
    }

    #[test]
    fn a_full_queue_fails_a_post_and_accepts_another_when_drained() {
        let queue = Arc::new(JobQueue::default());
        let notifier = DesktopNotifications::default();
        *notifier.jobs.lock() = Some(queue.clone());
        for id in 0..MAX_PENDING {
            notifier.post_rich(&note(&id.to_string()));
        }

        let (posted, posts) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("overflow"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(posts.try_recv().unwrap().failed);
        assert!(matches!(
            queue.next(&notifier.shared).unwrap().into_inner().job,
            Job::Show(note, _, _) if note.id == "0"
        ));
        notifier.post_rich(&note("accepted"));
        assert!(matches!(
            &queue.pending.lock().posts.back().unwrap().get().job,
            Job::Show(note, _, _) if note.id == "accepted"
        ));
    }

    #[test]
    fn closing_notices_takes_priority_over_a_full_post_queue() {
        let queue = Arc::new(JobQueue::default());
        let notifier = DesktopNotifications::default();
        *notifier.jobs.lock() = Some(queue.clone());
        notifier.shared.state(Backend::Desktop).tracked.lock().add(
            "shown",
            41,
            true,
            Vec::new(),
            true,
        );
        notifier.post_rich(&note("posting"));
        assert!(matches!(
            queue.next(&notifier.shared).unwrap().into_inner().job,
            Job::Show(note, _, _) if note.id == "posting"
        ));
        for id in 0..MAX_PENDING {
            notifier.post_rich(&note(&id.to_string()));
        }

        notifier.remove(&[
            "shown".into(),
            "posting".into(),
            "0".into(),
            "missing".into(),
        ]);
        notifier.post_rich(&note("shown"));

        assert!(matches!(
            queue.next(&notifier.shared).unwrap().into_inner().job,
            Job::Remove(ids) if ids == HashSet::from(["shown".into(), "posting".into()])
        ));
        assert!(matches!(
            queue.next(&notifier.shared).unwrap().into_inner().job,
            Job::Show(note, _, _) if note.id == "1"
        ));
        assert!(matches!(
            &queue.pending.lock().posts.back().unwrap().get().job,
            Job::Show(note, _, _) if note.id == "shown"
        ));
    }

    #[test]
    fn a_failed_post_keeps_earlier_notifications_clickable() {
        let bus = PrivateBus::start();
        let wait = Duration::from_secs(10);
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(wait).unwrap();
        let (clicked, clicks) = mpsc::channel();
        let notifier = DesktopNotifications::answering(
            Some(Arc::new(move |response| {
                let _ = clicked.send(response);
            })),
            Some(bus.address.clone()),
        );

        let mut earlier = note("earlier");
        earlier.title = "Wait for click".into();
        let (posted, posts) = mpsc::channel();
        notifier.post_rich_reporting(
            &earlier,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(wait).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(!posts.recv_timeout(wait).unwrap().failed);

        let mut later = note("later");
        later.title = "Failed post".into();
        let (posted, posts) = mpsc::channel();
        notifier.post_rich_reporting(&later, Box::new(move |report| posted.send(report).unwrap()));
        assert!(matches!(
            hearing.recv_timeout(wait).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(posts.recv_timeout(wait).unwrap().failed);

        call_fake_service(&bus.address, "ClickDeferred");
        assert_eq!(
            clicks
                .recv_timeout(wait)
                .expect("the first click comes back")
                .id,
            "earlier"
        );
    }

    #[test]
    fn notifications_reach_the_desktop_service_and_clicks_come_back() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the fake service owns org.freedesktop.Notifications");
        let (clicked, clicks) = mpsc::channel();
        let clicked = parking_lot::Mutex::new(clicked);
        let notifier = DesktopNotifications::answering(
            Some(Arc::new(move |response| {
                let _ = clicked.lock().send(response);
            })),
            Some(bus.address.clone()),
        );
        let icon_file = tempfile::NamedTempFile::new().unwrap();
        image::RgbaImage::new(4, 5)
            .save_with_format(icon_file.path(), image::ImageFormat::Png)
            .unwrap();
        let mut meeting = note("meeting");
        meeting.title = "Stand\0up".into();
        meeting.body = "In 5\0 minutes".into();
        meeting.icon = Some(icon_file.path().to_owned());
        let (posted, posts) = mpsc::channel();
        notifier.post_rich_reporting(
            &meeting,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        let wait = std::time::Duration::from_secs(10);
        match hearing.recv_timeout(wait).unwrap() {
            Heard::Notify {
                summary,
                body,
                replaces,
                icon,
                image,
                actions,
            } => {
                assert_eq!(actions, ["default", "Open"]);
                assert_eq!(summary, "Standup");
                assert_eq!(body, "Calendar\nIn 5 minutes");
                assert_eq!(replaces, 0);
                assert_eq!(icon, desktop_entry());
                let image = image.as_ref().unwrap();
                let fields = <&Structure<'_>>::try_from(image).unwrap().fields();
                assert_eq!(i32::try_from(&fields[0]).unwrap(), 4);
                assert_eq!(i32::try_from(&fields[1]).unwrap(), 5);
                assert_eq!(i32::try_from(&fields[2]).unwrap(), 16);
            }
            other => panic!("expected a notification, got {other:?}"),
        }
        let report = posts.recv_timeout(wait).expect("the post reports its icon");
        assert!(!report.failed);
        assert_eq!(report.icon, IconPosted::Copied);
        let click = clicks.recv_timeout(wait).expect("the click comes back");
        assert_eq!(click.id, "meeting");
        assert_eq!(click.action, "click");
        assert_eq!(click.activation_token.as_deref(), Some("wayland-token"));
        assert_eq!(click.info, vec![("tabId".to_owned(), "7".to_owned())]);
        notifier.post_rich(&note("kept"));
        assert!(matches!(
            hearing.recv_timeout(wait).unwrap(),
            Heard::Notify { .. }
        ));
        notifier.remove(&["kept".to_owned()]);
        assert!(matches!(
            hearing.recv_timeout(wait).unwrap(),
            Heard::Close(43)
        ));
        assert!(clicks.try_recv().is_err());
    }

    #[test]
    fn a_removed_inflight_post_cannot_answer_and_a_failed_close_retries() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        let wait = Duration::from_secs(10);
        readied.recv_timeout(wait).unwrap();
        let (clicked, clicks) = mpsc::channel();
        let notifier = DesktopNotifications::answering(
            Some(Arc::new(move |response| {
                let _ = clicked.send(response);
            })),
            Some(bus.address.clone()),
        );
        call_fake_service(&bus.address, "FailNextClose");
        let mut offered = note("inflight");
        offered.title = "Wait for post".into();
        notifier.post_rich(&offered);
        assert!(matches!(
            hearing.recv_timeout(wait).unwrap(),
            Heard::Notify { .. }
        ));
        let ids = ["inflight".to_owned()];
        notifier.remove(&ids);
        call_fake_service(&bus.address, "FinishPost");
        assert!(matches!(
            hearing.recv_timeout(wait).unwrap(),
            Heard::Close(42)
        ));
        assert!(matches!(
            hearing.recv_timeout(wait).unwrap(),
            Heard::Close(42)
        ));
        assert!(clicks.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn at_capacity_a_failed_replacement_preserves_the_previous_id() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let connection = run(bus_of(Some(&bus.address))).unwrap();
        let owner = run(find_owner(&connection, Backend::Desktop, false)).unwrap();
        notifier.shared.adopt(Backend::Desktop, owner);
        {
            let mut tracked = notifier.shared.state(Backend::Desktop).tracked.lock();
            for slot in 0..MAX_TRACKED {
                tracked.add(
                    &slot.to_string(),
                    1000 + slot as u32,
                    true,
                    Vec::new(),
                    true,
                );
            }
        }
        let mut replacement = note("0");
        replacement.title = "Failed post".into();
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &replacement,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(report.recv_timeout(CALL_WAIT).unwrap().failed);
        let mut tracked = notifier.shared.state(Backend::Desktop).tracked.lock();
        assert_eq!(tracked.server_of("0"), Some(1000));
        assert!(
            tracked
                .response(1000, Signal::Action(String::new(), None))
                .is_some()
        );
        assert_eq!(tracked.server_of("1"), Some(1001));
        assert_eq!(tracked.shown.len(), MAX_TRACKED);
        assert!(hearing.try_recv().is_err());
    }

    #[test]
    fn failed_evictions_stay_actionable_and_do_not_block_other_closes() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let shared = &notifier.shared;
        let connection = run(bus_of(Some(&bus.address))).unwrap();
        let owner = run(find_owner(&connection, Backend::Desktop, false))
            .unwrap()
            .unwrap();
        shared.adopt(Backend::Desktop, Some(owner.clone()));
        {
            let mut tracked = shared.state(Backend::Desktop).tracked.lock();
            for slot in 0..MAX_TRACKED {
                tracked.add(
                    &slot.to_string(),
                    1000 + slot as u32,
                    true,
                    Vec::new(),
                    true,
                );
            }
        }
        reserve_slot(shared, &connection, "new", &PostCancellation::default()).unwrap();
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(1000)
        ));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(1001)
        ));
        {
            let mut tracked = shared.state(Backend::Desktop).tracked.lock();
            assert!(
                tracked
                    .response(1000, Signal::Action(String::new(), None))
                    .is_some()
            );
            tracked.suppress(&["0".into(), "2".into()]);
        }
        async_io::block_on(withdraw_batch(
            shared.state(Backend::Desktop),
            &connection,
            Backend::Desktop,
            &owner,
            1,
            || {},
        ));
        let mut attempted = (0..2)
            .map(|_| match hearing.recv_timeout(CALL_WAIT).unwrap() {
                Heard::Close(id) => id,
                other => panic!("expected close, got {other:?}"),
            })
            .collect::<Vec<_>>();
        attempted.sort_unstable();
        assert_eq!(attempted, [1000, 1002]);
        assert_eq!(
            shared
                .state(Backend::Desktop)
                .tracked
                .lock()
                .closing_servers(None),
            [1000]
        );
    }

    #[test]
    fn cancelling_during_a_failed_eviction_keeps_the_other_slots() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let shared = &notifier.shared;
        let connection = run(bus_of(Some(&bus.address))).unwrap();
        shared.adopt(
            Backend::Desktop,
            run(find_owner(&connection, Backend::Desktop, false)).unwrap(),
        );
        let state = shared.state(Backend::Desktop);
        {
            let mut tracked = state.tracked.lock();
            for slot in 0..MAX_TRACKED {
                tracked.add(
                    &slot.to_string(),
                    2000 + slot as u32,
                    true,
                    Vec::new(),
                    true,
                );
            }
        }
        call_fake_service(&bus.address, "HoldClose");
        let mut new = note("new");
        new.info.push(("postToken".into(), "7".into()));
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(&new, Box::new(move |report| posted.send(report).unwrap()));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(2000)
        ));
        assert!(notifier.cancel_queued_post("new", 7));
        call_fake_service(&bus.address, "FailHeldClose");
        assert!(matches!(
            report.recv_timeout(CALL_WAIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        let tracked = state.tracked.lock();
        assert_eq!(tracked.shown.len(), MAX_TRACKED);
        assert_eq!(tracked.server_of("0"), Some(2000));
        assert_eq!(tracked.server_of("1"), Some(2001));
        assert!(hearing.try_recv().is_err());
    }

    #[test]
    fn an_unanswered_eviction_close_releases_one_slot_without_evicting_again() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let shared = &notifier.shared;
        let connection = run(bus_of(Some(&bus.address))).unwrap();
        let owner = run(find_owner(&connection, Backend::Desktop, false))
            .unwrap()
            .unwrap();
        shared.adopt(Backend::Desktop, Some(owner));
        for slot in 0..MAX_TRACKED {
            shared.state(Backend::Desktop).tracked.lock().add(
                &slot.to_string(),
                2000 + slot as u32,
                true,
                Vec::new(),
                true,
            );
        }
        call_fake_service(&bus.address, "HoldClose");
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("new"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(2000)
        ));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        call_fake_service(&bus.address, "FinishClose");
        let mut tracked = shared.state(Backend::Desktop).tracked.lock();
        assert_eq!(tracked.shown.len(), MAX_TRACKED);
        assert_eq!(tracked.server_of("1"), Some(2001));
        assert_eq!(tracked.server_of("new"), Some(42));
        assert_eq!(tracked.closing_servers(None), [2000]);
        assert!(
            tracked
                .response(2000, Signal::Action(String::new(), None))
                .is_none()
        );
        tracked.response(2000, Signal::Closed(3));
        assert!(tracked.closing_servers(None).is_empty());
    }

    #[test]
    fn a_replacement_reports_success_before_the_predecessor_closes() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        notifier.post_rich(&note("replace"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        call_fake_service(&bus.address, "HoldClose");
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("replace"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(42)
        ));
        assert!(!report.recv_timeout(Duration::from_secs(1)).unwrap().failed);
        call_fake_service(&bus.address, "FinishClose");
    }

    #[test]
    fn a_closed_predecessor_is_not_withdrawn_again() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        notifier.post_rich(&note("replace"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        let mut replacement = note("replace");
        replacement.title = "Wait for post".into();
        notifier.post_rich(&replacement);
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        notifier
            .shared
            .state(Backend::Desktop)
            .tracked
            .lock()
            .response(42, Signal::Closed(1));
        call_fake_service(&bus.address, "FinishPost");
        notifier.post_rich(&note("after"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
    }

    #[test]
    fn an_idle_worker_retries_a_failed_withdrawal_on_the_posting_backend() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let mut notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        Arc::get_mut(&mut notifier.shared)
            .unwrap()
            .withdrawal_backoff = Duration::from_millis(100);
        notifier.post_rich(&note("replacement"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        call_fake_service(&bus.address, "FailCloseBatch");
        notifier.post_rich(&note("replacement"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        for _ in 0..=CLOSE_ATTEMPTS {
            assert!(matches!(
                hearing.recv_timeout(Duration::from_secs(2)).unwrap(),
                Heard::Close(42)
            ));
        }
        notifier.remove(&["replacement".into()]);
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(43)
        ));
    }

    #[test]
    fn a_superseded_native_id_survives_a_failed_close_batch() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let mut notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        Arc::get_mut(&mut notifier.shared)
            .unwrap()
            .withdrawal_backoff = Duration::from_millis(500);
        let id = "replacement";
        notifier.post_rich(&note(id));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        call_fake_service(&bus.address, "FailCloseBatch");
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note(id),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        for _ in 0..CLOSE_ATTEMPTS {
            assert!(matches!(
                hearing.recv_timeout(CALL_WAIT).unwrap(),
                Heard::Close(42)
            ));
        }
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        assert_eq!(
            notifier
                .shared
                .state(Backend::Desktop)
                .tracked
                .lock()
                .closing_servers(None),
            vec![42]
        );
        notifier.post_rich(&note("other"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(42)
        ));
        wait_for_withdrawals(&notifier, Backend::Desktop);
        notifier.remove(&[id.into()]);
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(43)
        ));
    }

    #[test]
    fn a_late_notify_reply_is_withdrawn_after_reporting_the_timeout() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let (clicked, clicks) = mpsc::channel();
        let notifier = DesktopNotifications::answering(
            Some(Arc::new(move |response| clicked.send(response).unwrap())),
            Some(bus.address.clone()),
        );
        let mut offered = note("late");
        offered.title = "Wait for post".into();
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &offered,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        notifier.remove(&[offered.id]);
        assert!(
            report
                .recv_timeout(CALL_WAIT + Duration::from_secs(2))
                .unwrap()
                .failed
        );
        call_fake_service(&bus.address, "FinishPost");
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(42)
        ));
        assert!(clicks.try_recv().is_err());
    }

    #[test]
    fn an_unanswered_fresh_portal_post_is_withdrawn_using_its_reserved_id() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_backend(Backend::Portal, bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let mut offered = note("portal-timeout");
        offered.title = "Hold portal reply".into();
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &offered,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        let Heard::Portal(reserved) = hearing.recv_timeout(CALL_WAIT).unwrap() else {
            panic!("expected portal post");
        };
        assert!(
            report
                .recv_timeout(CALL_WAIT + Duration::from_secs(2))
                .unwrap()
                .failed
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT + Duration::from_secs(2)).unwrap(),
            Heard::RemovePortal(removed) if removed == reserved
        ));
    }

    #[test]
    fn an_unanswered_portal_replacement_withdraws_only_its_own_native_id() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_backend(Backend::Portal, bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier =
            DesktopNotifications::answering(Some(Arc::new(|_| {})), Some(bus.address.clone()));
        notifier.post_rich(&note("portal-replacement-timeout"));
        let Heard::Portal(original) = hearing.recv_timeout(CALL_WAIT).unwrap() else {
            panic!("expected the original portal post");
        };
        let mut offered = note("portal-replacement-timeout");
        offered.title = "Hold portal reply".into();
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &offered,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        let Heard::Portal(reserved) = hearing.recv_timeout(CALL_WAIT).unwrap() else {
            panic!("expected portal post");
        };
        assert_ne!(reserved, original);
        assert!(
            report
                .recv_timeout(CALL_WAIT + Duration::from_secs(2))
                .unwrap()
                .failed
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT + Duration::from_secs(2)).unwrap(),
            Heard::RemovePortal(removed) if removed == reserved
        ));
        {
            let mut tracked = notifier.shared.state(Backend::Portal).tracked.lock();
            let original_server = tracked
                .server_of("portal-replacement-timeout")
                .expect("the original post is still tracked");
            assert_eq!(portal_id(original_server), original);
            let original_action = tracked
                .shown
                .iter()
                .find(|entry| entry.server == original_server)
                .unwrap()
                .action
                .clone();
            assert!(
                tracked
                    .response(original_server, Signal::Action(original_action, None))
                    .is_some()
            );
        }
        notifier.remove(&["portal-replacement-timeout".into()]);
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::RemovePortal(removed) if removed == original
        ));
    }

    #[test]
    fn unsupported_silent_fallback_preserves_desktop_records_and_desktop_can_recover() {
        let bus = PrivateBus::start();
        let (desktop, from_desktop) = mpsc::channel();
        let (portal, from_portal) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), desktop, ready.clone());
        fake_backend(Backend::Portal, bus.address.clone(), portal, ready);
        for _ in 0..2 {
            readied.recv_timeout(CALL_WAIT).unwrap();
        }
        call_fake_backend(&bus.address, Backend::Portal, "PortalV1");
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        notifier.post_rich(&note("desktop-live"));
        assert!(matches!(
            from_desktop.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        let mut denied = note("new");
        denied.title = "Denied post".into();
        denied.silent = true;
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &denied,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            from_desktop.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(report.recv_timeout(CALL_WAIT).unwrap().failed);
        assert_eq!(
            notifier
                .shared
                .state(Backend::Desktop)
                .tracked
                .lock()
                .server_of("desktop-live"),
            Some(42)
        );
        assert!(from_portal.try_recv().is_err());

        let connection = run(bus_of(Some(&bus.address))).unwrap();
        let owner = run(find_owner(&connection, Backend::Portal, false)).unwrap();
        notifier.shared.adopt(Backend::Portal, owner);
        assert_eq!(
            service_for_post(&notifier.shared, &connection, true)
                .unwrap()
                .backend,
            Backend::Desktop
        );
    }

    #[test]
    fn successful_portal_fallback_keeps_other_desktop_posts_withdrawable() {
        let bus = PrivateBus::start();
        let (desktop, from_desktop) = mpsc::channel();
        let (portal, from_portal) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), desktop, ready.clone());
        fake_backend(Backend::Portal, bus.address.clone(), portal, ready);
        for _ in 0..2 {
            readied.recv_timeout(CALL_WAIT).unwrap();
        }
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        notifier.post_rich(&note("desktop-live"));
        assert!(matches!(
            from_desktop.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { actions, .. } if actions.is_empty()
        ));
        let mut fallback = note("portal-live");
        fallback.title = "Denied post".into();
        notifier.post_rich(&fallback);
        assert!(matches!(
            from_desktop.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        let Heard::Portal(portal_id) = from_portal.recv_timeout(CALL_WAIT).unwrap() else {
            panic!("expected fallback portal post");
        };
        notifier.remove(&["desktop-live".into(), "portal-live".into()]);
        assert!(matches!(
            from_desktop.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(42)
        ));
        assert!(
            matches!(from_portal.recv_timeout(CALL_WAIT).unwrap(), Heard::RemovePortal(id) if id == portal_id)
        );
    }

    #[test]
    fn a_withdrawal_batch_attempts_later_ids_while_the_first_reply_is_held() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        notifier.post_rich(&note("first"));
        notifier.post_rich(&note("second"));
        for _ in 0..2 {
            assert!(matches!(
                hearing.recv_timeout(CALL_WAIT).unwrap(),
                Heard::Notify { .. }
            ));
        }
        call_fake_service(&bus.address, "HoldClose");
        notifier.remove(&["first".into(), "second".into()]);
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(42)
        ));
        assert!(matches!(
            hearing.recv_timeout(Duration::from_secs(2)).unwrap(),
            Heard::Close(43)
        ));
        call_fake_service(&bus.address, "FinishClose");
    }

    #[test]
    fn a_denied_desktop_post_keeps_the_live_version_one_portal_session() {
        let bus = PrivateBus::start();
        let (portal, from_portal) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_backend(Backend::Portal, bus.address.clone(), portal, ready.clone());
        readied.recv_timeout(CALL_WAIT).unwrap();
        call_fake_backend(&bus.address, Backend::Portal, "PortalV1");
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        notifier.post_rich(&note("portal-live"));
        let Heard::Portal(original) = from_portal.recv_timeout(CALL_WAIT).unwrap() else {
            panic!("expected the original portal post");
        };
        let (desktop, from_desktop) = mpsc::channel();
        fake_service(bus.address.clone(), desktop, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let mut denied = note("silent");
        denied.title = "Denied post".into();
        denied.silent = true;
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &denied,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(report.recv_timeout(CALL_WAIT).unwrap().failed);
        assert!(matches!(
            from_desktop.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        notifier.remove(&["portal-live".into()]);
        assert!(matches!(
            from_portal.recv_timeout(CALL_WAIT).unwrap(),
            Heard::RemovePortal(id) if id == original
        ));
    }

    #[test]
    fn silent_notifications_require_a_version_two_portal() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_backend(Backend::Portal, bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        call_fake_backend(&bus.address, Backend::Portal, "PortalV1");
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let mut silent = note("silent");
        silent.silent = true;
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &silent,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(report.recv_timeout(CALL_WAIT).unwrap().failed);
        assert!(hearing.try_recv().is_err());
        notifier.post_rich(&note("audible"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Portal(_)
        ));
    }

    #[test]
    fn markup_lookup_retries_and_a_dead_listener_can_be_replaced() {
        let bus = PrivateBus::start();
        let (heard, _) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let connection = run(bus_of(Some(&bus.address))).unwrap();
        let owner = run(find_owner(&connection, Backend::Desktop, false))
            .unwrap()
            .unwrap();
        assert_eq!(
            adopt_service(
                &notifier.shared,
                &connection,
                Backend::Desktop,
                owner.clone(),
                true
            )
            .markup,
            None
        );
        assert_eq!(
            adopt_service(&notifier.shared, &connection, Backend::Desktop, owner, true).markup,
            Some(true)
        );

        let listening = listen(&notifier.shared, &connection).unwrap();
        run(connection.close()).unwrap();
        let end = Instant::now() + CALL_WAIT;
        while listening.load(Ordering::Acquire) {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
        let connection = run(bus_of(Some(&bus.address))).unwrap();
        assert!(
            listen(&notifier.shared, &connection)
                .unwrap()
                .load(Ordering::Acquire)
        );
        run(connection.close()).unwrap();
    }

    #[test]
    fn portal_admission_at_global_capacity_evicts_the_oldest_desktop_post() {
        let bus = PrivateBus::start();
        let (desktop, from_desktop) = mpsc::channel();
        let (portal, from_portal) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), desktop, ready.clone());
        fake_backend(Backend::Portal, bus.address.clone(), portal, ready);
        for _ in 0..2 {
            readied.recv_timeout(CALL_WAIT).unwrap();
        }
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let connection = run(bus_of(Some(&bus.address))).unwrap();
        let shared = &notifier.shared;
        for backend in Backend::ALL {
            let owner = run(find_owner(&connection, backend, false)).unwrap();
            shared.adopt(backend, owner);
        }
        {
            let mut tracked = shared.state(Backend::Desktop).tracked.lock();
            for slot in 0..MAX_TRACKED {
                tracked.add(
                    &slot.to_string(),
                    2000 + slot as u32,
                    true,
                    Vec::new(),
                    true,
                );
            }
        }
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("portal"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            from_desktop.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(2000)
        ));
        assert!(matches!(
            from_portal.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Portal(_)
        ));
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        assert_eq!(shared.active_count(), MAX_TRACKED);
    }

    #[test]
    fn replacing_a_portal_post_at_capacity_only_retires_an_accepted_predecessor() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_backend(Backend::Portal, bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let connection = run(bus_of(Some(&bus.address))).unwrap();
        let shared = &notifier.shared;
        let owner = run(find_owner(&connection, Backend::Portal, false)).unwrap();
        shared.adopt(Backend::Portal, owner);
        let state = shared.state(Backend::Portal);
        {
            let mut tracked = state.tracked.lock();
            for slot in 0..MAX_TRACKED {
                tracked.add(
                    &slot.to_string(),
                    2000 + slot as u32,
                    true,
                    Vec::new(),
                    true,
                );
            }
        }
        for failed in [true, false] {
            let mut replacement = note("1");
            if failed {
                replacement.title = "Rejected portal post".into();
            }
            let (posted, report) = mpsc::channel();
            notifier.post_rich_reporting(
                &replacement,
                Box::new(move |report| posted.send(report).unwrap()),
            );
            let Heard::Portal(new) = hearing.recv_timeout(CALL_WAIT).unwrap() else {
                panic!("the replacement must post before any withdrawal");
            };
            assert_ne!(new, portal_id(2001));
            assert_eq!(report.recv_timeout(CALL_WAIT).unwrap().failed, failed);
            if failed {
                assert!(hearing.try_recv().is_err());
                let tracked = state.tracked.lock();
                assert!(tracked.withdrawals.is_empty());
                for slot in 0..MAX_TRACKED {
                    assert_eq!(
                        tracked.server_of(&slot.to_string()),
                        Some(2000 + slot as u32)
                    );
                }
            } else {
                assert!(
                    matches!(hearing.recv_timeout(CALL_WAIT).unwrap(), Heard::RemovePortal(old) if old == portal_id(2001))
                );
                let tracked = state.tracked.lock();
                assert_eq!(tracked.server_of("0"), Some(2000));
                assert_eq!(
                    tracked.server_of("1").map(portal_id).as_deref(),
                    Some(new.as_str())
                );
                assert_eq!(tracked.shown.len(), MAX_TRACKED);
            }
        }
    }

    #[test]
    fn a_replacement_cancelled_during_cleanup_never_reaches_the_daemon() {
        let bus = PrivateBus::start();
        let (notifier, hearing) = desktop_and_portal(&bus);
        *notifier.shared.preferred.lock() = Backend::Desktop;
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("same-tag"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        {
            let mut tracked = notifier.shared.state(Backend::Desktop).tracked.lock();
            for slot in 0..MAX_TRACKED {
                let server = 2000 + slot as u32;
                tracked.add(&slot.to_string(), server, false, Vec::new(), false);
                tracked.defer_withdrawal(server);
            }
        }
        call_fake_service(&bus.address, "HoldAllCloses");
        let mut replacement = note("same-tag");
        replacement.info.push(("postToken".into(), "7".into()));
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &replacement,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(_)
        ));
        *notifier.shared.preferred.lock() = Backend::Portal;
        let (posted, unrelated) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("unrelated"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(
            !unrelated
                .recv_timeout(Duration::from_secs(1))
                .unwrap()
                .failed
        );
        assert!(notifier.cancel_queued_post("same-tag", 7));
        assert!(matches!(
            report.recv_timeout(CALL_WAIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        assert!(
            hearing
                .try_iter()
                .all(|event| matches!(event, Heard::Close(_) | Heard::Portal(_)))
        );
        assert_eq!(
            notifier
                .shared
                .state(Backend::Desktop)
                .tracked
                .lock()
                .server_of("same-tag"),
            Some(42)
        );
    }

    fn wait_for_withdrawals(notifier: &DesktopNotifications, backend: Backend) {
        let end = Instant::now() + Duration::from_secs(2);
        let state = notifier.shared.state(backend);
        while !state.tracked.lock().closing_servers(None).is_empty() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn desktop_and_portal(bus: &PrivateBus) -> (DesktopNotifications, mpsc::Receiver<Heard>) {
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard.clone(), ready.clone());
        fake_backend(Backend::Portal, bus.address.clone(), heard, ready);
        for _ in 0..2 {
            readied.recv_timeout(CALL_WAIT).unwrap();
        }
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let shared = &notifier.shared;
        let connection = run(bus_of(Some(&bus.address))).unwrap();
        for backend in Backend::ALL {
            shared.adopt(
                backend,
                run(find_owner(&connection, backend, false)).unwrap(),
            );
        }
        (notifier, hearing)
    }

    #[test]
    fn a_full_inactive_withdrawal_list_drains_before_replacing_its_notification() {
        let bus = PrivateBus::start();
        let (notifier, hearing) = desktop_and_portal(&bus);
        let shared = &notifier.shared;
        {
            let mut tracked = shared.state(Backend::Desktop).tracked.lock();
            tracked.add("replace", 1200, false, Vec::new(), false);
            for slot in 0..MAX_TRACKED {
                let server = 2000 + slot as u32;
                tracked.add(&slot.to_string(), server, false, Vec::new(), false);
                tracked.defer_withdrawal(server);
            }
            assert!(tracked.replacement_needs_withdrawal_slot("replace"));
        }
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("replace"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(server) if server >= 2000
        ));
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        assert!(
            shared
                .state(Backend::Portal)
                .tracked
                .lock()
                .server_of("replace")
                .is_some()
        );
        let desktop = shared.state(Backend::Desktop).tracked.lock();
        assert!(desktop.withdrawals.len() < MAX_TRACKED);
        assert_eq!(desktop.server_of("replace"), None);
    }

    #[test]
    fn a_slow_portal_withdrawal_frees_a_slot_for_a_desktop_replacement() {
        let bus = PrivateBus::start();
        let (notifier, hearing) = desktop_and_portal(&bus);
        let shared = &notifier.shared;
        let desktop = shared.state(Backend::Desktop);
        let owner = desktop.service.lock().owner.clone();
        shared.adopt(Backend::Desktop, owner);
        let portal = shared.state(Backend::Portal);
        {
            let mut tracked = portal.tracked.lock();
            tracked.add("replace", 1200, false, Vec::new(), false);
            for slot in 0..MAX_TRACKED {
                let server = 2000 + slot as u32;
                tracked.add(&slot.to_string(), server, false, Vec::new(), false);
                tracked.defer_withdrawal(server);
            }
            assert!(tracked.replacement_needs_withdrawal_slot("replace"));
        }
        call_fake_backend(&bus.address, Backend::Portal, "SlowNextPortalRemoval");
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("replace"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::RemovePortal(_)
        ));
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        assert_eq!(desktop.tracked.lock().server_of("replace"), Some(42));
        let tracked = portal.tracked.lock();
        assert!(tracked.withdrawals.len() < MAX_TRACKED);
        assert_eq!(tracked.server_of("replace"), None);
    }

    #[test]
    fn a_capacity_wait_ignores_the_batch_that_started_before_the_post() {
        let bus = PrivateBus::start();
        let (notifier, hearing) = desktop_and_portal(&bus);
        notifier.post_rich(&note("portal"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Portal(_)
        ));
        let portal = notifier.shared.state(Backend::Portal);
        {
            let mut tracked = portal.tracked.lock();
            tracked.add("first-batch", 1200, false, Vec::new(), false);
            tracked.defer_withdrawal(1200);
        }
        call_fake_backend(&bus.address, Backend::Portal, "HoldClose");
        notifier.remove(&["first-batch".into()]);
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::RemovePortal(id) if id == portal_id(1200)
        ));
        {
            let mut tracked = portal.tracked.lock();
            tracked.add("replace", 1201, false, Vec::new(), false);
            for slot in 0..MAX_TRACKED - 1 {
                let server = 2000 + slot as u32;
                tracked.add(&slot.to_string(), server, false, Vec::new(), false);
                tracked.defer_withdrawal(server);
            }
        }
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("replace"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        wait_for_capacity(&notifier);
        call_fake_backend(&bus.address, Backend::Portal, "FailCloseBatch");
        call_fake_backend(&bus.address, Backend::Portal, "FailHeldClose");
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        wait_for_withdrawals(&notifier, Backend::Portal);
    }

    fn wait_for_capacity(notifier: &DesktopNotifications) {
        let end = Instant::now() + Duration::from_secs(2);
        let jobs = notifier.jobs.lock().as_ref().unwrap().clone();
        while !jobs
            .pending
            .lock()
            .posts
            .iter()
            .any(|job| job.get().wait.pending.is_some())
        {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_post_at_capacity_waits_for_a_closing_slot_without_evicting() {
        for closing in [1, MAX_TRACKED] {
            let bus = PrivateBus::start();
            let (notifier, hearing) = desktop_and_portal(&bus);
            *notifier.shared.preferred.lock() = Backend::Desktop;
            let (posted, first) = mpsc::channel();
            notifier.post_rich_reporting(
                &note("first"),
                Box::new(move |report| posted.send(report).unwrap()),
            );
            assert!(matches!(
                hearing.recv_timeout(CALL_WAIT).unwrap(),
                Heard::Notify { .. }
            ));
            assert!(!first.recv_timeout(CALL_WAIT).unwrap().failed);
            let desktop = notifier.shared.state(Backend::Desktop);
            {
                let mut tracked = desktop.tracked.lock();
                for slot in 1..MAX_TRACKED {
                    tracked.add(
                        &slot.to_string(),
                        2000 + slot as u32,
                        false,
                        Vec::new(),
                        false,
                    );
                }
            }
            let ids: Vec<_> = std::iter::once("first".into())
                .chain((1..closing).map(|slot| slot.to_string()))
                .collect();
            call_fake_service(&bus.address, "HoldAllCloses");
            notifier.remove(&ids);
            let withdrawn: HashSet<_> = (0..closing)
                .map(|_| match hearing.recv_timeout(CALL_WAIT).unwrap() {
                    Heard::Close(server) => server,
                    event => panic!("expected a withdrawal, got {event:?}"),
                })
                .collect();
            let expected = std::iter::once(42)
                .chain((1..closing).map(|slot| 2000 + slot as u32))
                .collect();
            assert_eq!(withdrawn, expected);
            let (posted, report) = mpsc::channel();
            notifier.post_rich_reporting(
                &note("new"),
                Box::new(move |report| posted.send(report).unwrap()),
            );
            wait_for_capacity(&notifier);
            assert!(hearing.try_recv().is_err());
            call_fake_service(&bus.address, "FinishOneClose");
            assert!(!report.recv_timeout(Duration::from_secs(2)).unwrap().failed);
            let tracked = desktop.tracked.lock();
            assert_eq!(tracked.shown.len(), MAX_TRACKED);
            assert!(tracked.server_of("new").is_some());
            for slot in closing..MAX_TRACKED {
                assert_eq!(
                    tracked.server_of(&slot.to_string()),
                    Some(2000 + slot as u32)
                );
            }
        }
    }

    #[test]
    fn shutdown_sends_an_explicit_removal_and_stops_a_hung_withdrawal() {
        let bus = PrivateBus::start();
        let (notifier, hearing) = desktop_and_portal(&bus);
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("remove-on-drop"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        let Heard::Portal(server) = hearing.recv_timeout(CALL_WAIT).unwrap() else {
            panic!("expected a portal notification");
        };
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        call_fake_backend(&bus.address, Backend::Portal, "HoldClose");
        let shared = Arc::downgrade(&notifier.shared);
        notifier.remove(&["remove-on-drop".into()]);
        drop(notifier);
        assert!(matches!(
            hearing.recv_timeout(Duration::from_secs(2)).unwrap(),
            Heard::RemovePortal(id) if id == server
        ));
        let end = Instant::now() + Duration::from_secs(2);
        while shared.strong_count() != 0 {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn an_idle_worker_retries_a_timed_out_withdrawal_at_the_backoff_deadline() {
        let bus = PrivateBus::start();
        let (mut notifier, hearing) = desktop_and_portal(&bus);
        Arc::get_mut(&mut notifier.shared)
            .unwrap()
            .withdrawal_backoff = Duration::from_millis(500);
        notifier.post_rich(&note("first-portal"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Portal(_)
        ));
        {
            let mut tracked = notifier.shared.state(Backend::Desktop).tracked.lock();
            tracked.add("stalled", 1200, false, Vec::new(), false);
            tracked.defer_withdrawal(1200);
        }
        call_fake_service(&bus.address, "HoldClose");
        notifier.remove(&["stalled".into()]);
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(1200)
        ));
        notifier.post_rich(&note("last-portal"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Portal(_)
        ));
        assert!(matches!(
            hearing
                .recv_timeout(CALL_WAIT + Duration::from_secs(2))
                .unwrap(),
            Heard::Close(1200)
        ));
        wait_for_withdrawals(&notifier, Backend::Desktop);
        call_fake_service(&bus.address, "FinishClose");
    }

    #[test]
    fn an_unrelated_portal_post_does_not_wait_for_a_stalled_desktop_withdrawal() {
        let bus = PrivateBus::start();
        let (notifier, hearing) = desktop_and_portal(&bus);
        let shared = &notifier.shared;
        notifier.post_rich(&note("first-portal"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Portal(_)
        ));
        {
            let mut tracked = shared.state(Backend::Desktop).tracked.lock();
            tracked.add("stalled", 1200, false, Vec::new(), false);
            tracked.defer_withdrawal(1200);
        }
        call_fake_service(&bus.address, "HoldClose");
        notifier.remove(&["stalled".into()]);
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(1200)
        ));
        for id in ["healthy-portal", "another-portal"] {
            let (posted, report) = mpsc::channel();
            notifier.post_rich_reporting(
                &note(id),
                Box::new(move |report| posted.send(report).unwrap()),
            );
            assert!(matches!(
                hearing.recv_timeout(Duration::from_secs(2)).unwrap(),
                Heard::Portal(_)
            ));
            assert!(!report.recv_timeout(Duration::from_secs(2)).unwrap().failed);
        }
        assert!(hearing.try_recv().is_err());
        assert_eq!(
            shared
                .state(Backend::Desktop)
                .tracked
                .lock()
                .closing_servers(None),
            [1200]
        );
        call_fake_service(&bus.address, "FinishClose");
    }

    #[test]
    fn a_hung_portal_retry_does_not_block_a_burst_of_desktop_posts() {
        let bus = PrivateBus::start();
        let (mut notifier, hearing) = desktop_and_portal(&bus);
        Arc::get_mut(&mut notifier.shared)
            .unwrap()
            .withdrawal_backoff = Duration::from_millis(400);
        notifier.post_rich(&note("portal"));
        let Heard::Portal(predecessor) = hearing.recv_timeout(CALL_WAIT).unwrap() else {
            panic!("expected a portal notification");
        };
        call_fake_backend(&bus.address, Backend::Portal, "FailCloseBatch");
        notifier.post_rich(&note("portal"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Portal(_)
        ));
        for _ in 0..CLOSE_ATTEMPTS {
            assert!(matches!(
                hearing.recv_timeout(CALL_WAIT).unwrap(),
                Heard::RemovePortal(id) if id == predecessor
            ));
        }
        call_fake_backend(&bus.address, Backend::Portal, "HoldClose");
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::RemovePortal(id) if id == predecessor
        ));
        let desktop = notifier.shared.state(Backend::Desktop);
        let owner = desktop.service.lock().owner.clone();
        notifier.shared.adopt(Backend::Desktop, owner);
        let (posted, reports) = mpsc::channel();
        for index in 0..MAX_PENDING {
            let posted = posted.clone();
            notifier.post_rich_reporting(
                &note(&format!("desktop-{index}")),
                Box::new(move |report| posted.send(report).unwrap()),
            );
        }
        for _ in 0..MAX_PENDING {
            assert!(!reports.recv_timeout(Duration::from_secs(1)).unwrap().failed);
            assert!(matches!(
                hearing.recv_timeout(Duration::from_secs(1)).unwrap(),
                Heard::Notify { .. }
            ));
        }
        assert_eq!(
            notifier
                .shared
                .state(Backend::Portal)
                .tracked
                .lock()
                .withdrawals
                .len(),
            1
        );
        call_fake_backend(&bus.address, Backend::Portal, "FinishClose");
        wait_for_withdrawals(&notifier, Backend::Portal);
    }

    #[test]
    fn sustained_desktop_posts_do_not_starve_a_slow_portal_withdrawal() {
        let bus = PrivateBus::start();
        let (mut notifier, hearing) = desktop_and_portal(&bus);
        Arc::get_mut(&mut notifier.shared)
            .unwrap()
            .withdrawal_backoff = Duration::from_millis(400);
        notifier.post_rich(&note("portal"));
        let Heard::Portal(predecessor) = hearing.recv_timeout(CALL_WAIT).unwrap() else {
            panic!("expected a portal notification");
        };
        call_fake_backend(&bus.address, Backend::Portal, "FailCloseBatch");
        notifier.post_rich(&note("portal"));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Portal(_)
        ));
        for _ in 0..CLOSE_ATTEMPTS {
            assert!(matches!(
                hearing.recv_timeout(CALL_WAIT).unwrap(),
                Heard::RemovePortal(id) if id == predecessor
            ));
        }
        call_fake_backend(&bus.address, Backend::Portal, "SlowNextPortalRemoval");
        let desktop = notifier.shared.state(Backend::Desktop);
        let owner = desktop.service.lock().owner.clone();
        notifier.shared.adopt(Backend::Desktop, owner);
        let portal = notifier.shared.state(Backend::Portal);
        let end = Instant::now() + Duration::from_secs(2);
        let mut retried = false;
        for index in 0..MAX_TRACKED - 1 {
            let (posted, report) = mpsc::channel();
            notifier.post_rich_reporting(
                &note(&format!("desktop-{index}")),
                Box::new(move |report| posted.send(report).unwrap()),
            );
            assert!(!report.recv_timeout(Duration::from_secs(1)).unwrap().failed);
            for event in hearing.try_iter() {
                if let Heard::RemovePortal(id) = event {
                    assert_eq!(id, predecessor);
                    retried = true;
                }
            }
            if retried && portal.tracked.lock().withdrawals.is_empty() {
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(retried);
        assert!(portal.tracked.lock().withdrawals.is_empty());
    }

    #[test]
    fn a_portal_post_retries_a_desktop_withdrawal_after_the_daemon_recovers() {
        let bus = PrivateBus::start();
        let (desktop, from_desktop) = mpsc::channel();
        let (portal, from_portal) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), desktop, ready.clone());
        fake_backend(Backend::Portal, bus.address.clone(), portal, ready);
        for _ in 0..2 {
            readied.recv_timeout(CALL_WAIT).unwrap();
        }
        let mut notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        Arc::get_mut(&mut notifier.shared)
            .unwrap()
            .withdrawal_backoff = Duration::from_millis(500);
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("desktop"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            from_desktop.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        let shared = &notifier.shared;
        let connection = run(bus_of(Some(&bus.address))).unwrap();
        shared.adopt(
            Backend::Portal,
            run(find_owner(&connection, Backend::Portal, false)).unwrap(),
        );
        call_fake_service(&bus.address, "FailCloseBatch");
        notifier.remove(&["desktop".into()]);
        for _ in 0..CLOSE_ATTEMPTS {
            assert!(matches!(
                from_desktop.recv_timeout(CALL_WAIT).unwrap(),
                Heard::Close(42)
            ));
        }
        notifier.post_rich(&note("first-portal"));
        assert!(matches!(
            from_portal.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Portal(_)
        ));
        assert!(matches!(
            from_desktop.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(42)
        ));
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &note("second-portal"),
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        wait_for_withdrawals(&notifier, Backend::Desktop);
    }

    #[test]
    fn cancelling_a_queued_token_keeps_the_earlier_native_post_in_flight() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_service(bus.address.clone(), heard, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        let mut first = note("same-tag");
        first.title = "Wait for post".into();
        first.info.push(("postToken".into(), "1".into()));
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(&first, Box::new(move |report| posted.send(report).unwrap()));
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        let mut second = note("same-tag");
        second.info.push(("postToken".into(), "2".into()));
        notifier.post_rich(&second);
        assert!(notifier.cancel_queued_post("same-tag", 2));
        assert!(!notifier.cancel_queued_post("same-tag", 3));
        call_fake_service(&bus.address, "FinishPost");
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        notifier.remove(&["same-tag".into()]);
        assert!(matches!(
            hearing.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Close(42)
        ));
        assert!(hearing.try_recv().is_err());
    }

    #[test]
    fn a_definite_portal_rejection_retries_on_desktop() {
        let bus = PrivateBus::start();
        let (desktop, from_desktop) = mpsc::channel();
        let (portal, from_portal) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_backend(Backend::Portal, bus.address.clone(), portal, ready.clone());
        readied.recv_timeout(CALL_WAIT).unwrap();
        let notifier = DesktopNotifications::answering(None, Some(bus.address.clone()));
        notifier.post_rich(&note("portal-live"));
        let Heard::Portal(original) = from_portal.recv_timeout(CALL_WAIT).unwrap() else {
            panic!("expected the original portal post");
        };
        fake_service(bus.address.clone(), desktop, ready);
        readied.recv_timeout(CALL_WAIT).unwrap();
        let mut denied = note("desktop-retry");
        denied.title = "Denied portal post".into();
        let (posted, report) = mpsc::channel();
        notifier.post_rich_reporting(
            &denied,
            Box::new(move |report| posted.send(report).unwrap()),
        );
        assert!(matches!(
            from_portal.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Portal(_)
        ));
        assert!(matches!(
            from_desktop.recv_timeout(CALL_WAIT).unwrap(),
            Heard::Notify { .. }
        ));
        assert!(!report.recv_timeout(CALL_WAIT).unwrap().failed);
        notifier.remove(&["portal-live".into()]);
        assert!(
            matches!(from_portal.recv_timeout(CALL_WAIT).unwrap(), Heard::RemovePortal(id) if id == original)
        );
    }

    #[test]
    fn the_portal_delivers_removals_replacements_and_clicks_without_a_desktop_daemon() {
        let bus = PrivateBus::start();
        let (heard, hearing) = mpsc::channel();
        let (ready, readied) = mpsc::channel();
        fake_backend(Backend::Portal, bus.address.clone(), heard, ready);
        let wait = Duration::from_secs(10);
        readied.recv_timeout(wait).unwrap();
        let (clicked, clicks) = mpsc::channel();
        let notifier = DesktopNotifications::answering(
            Some(Arc::new(move |response| {
                let _ = clicked.send(response);
            })),
            Some(bus.address.clone()),
        );
        notifier.post_rich(&note("portal"));
        let Heard::Portal(first) = hearing.recv_timeout(wait).unwrap() else {
            panic!("portal post expected")
        };
        notifier.post_rich(&note("portal"));
        let Heard::Portal(replaced) = hearing.recv_timeout(wait).unwrap() else {
            panic!("portal post expected")
        };
        assert_ne!(first, replaced);
        assert!(matches!(
            hearing.recv_timeout(wait).unwrap(),
            Heard::RemovePortal(id) if id == first
        ));
        let click = clicks.recv_timeout(wait).unwrap();
        assert_eq!(click.id, "portal");
        assert_eq!(
            click.activation_token.as_deref(),
            Some("portal-wayland-token")
        );
        notifier.post_rich(&note("portal-close"));
        let Heard::Portal(closed) = hearing.recv_timeout(wait).unwrap() else {
            panic!("portal post expected")
        };
        notifier.remove(&["portal-close".into()]);
        assert!(
            matches!(hearing.recv_timeout(wait).unwrap(), Heard::RemovePortal(id) if id == closed)
        );
    }
}
