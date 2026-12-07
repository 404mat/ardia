use std::collections::BTreeMap;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::{AUTH_WINDOW, Client, Entry, Gate, MAX_CLIENTS, Outlet, Shared, register, turn_away};

fn shared() -> Arc<Shared> {
    Arc::new(Shared {
        plugin_id: "p".into(),
        token: "t".into(),
        port: 0,
        closed: AtomicBool::new(false),
        next: AtomicU64::new(1),
        clients: Mutex::new(BTreeMap::new()),
        waiting: Mutex::new(BTreeMap::new()),
        gate: Gate::default(),
        events: Arc::new(|_| {}),
        live: Arc::default(),
        accepter: Mutex::new(None),
    })
}

fn loopback() -> TcpStream {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let dialed = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let _accepted = listener.accept().unwrap();
    dialed
}

fn local_client() -> Client {
    Client {
        extension: "chrome-extension://x".into(),
        outlet: Outlet::Local(Arc::new(|_| {})),
        authed: true,
    }
}

fn admit(shared: &Shared) -> super::GateSlot {
    shared
        .gate
        .admit(1, AUTH_WINDOW, || {}, || false)
        .expect("a free permit")
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::yield_now();
    }
}

#[test]
fn a_refused_socket_holds_its_permit_until_the_close_finishes() {
    let shared = shared();
    let slot = admit(&shared);
    let control = loopback();
    let (closing, release) = mpsc::channel::<()>();
    let (entered, closing_now) = mpsc::channel::<()>();
    let gate_view = Arc::clone(&shared);
    let worker = std::thread::spawn(move || {
        let close = move || {
            entered.send(()).unwrap();
            release.recv().unwrap();
        };
        turn_away(close, &control, "refused", slot);
    });
    closing_now.recv().unwrap();
    assert_eq!(gate_view.gate.busy(), 1, "the close still holds the permit");
    closing.send(()).unwrap();
    worker.join().unwrap();
    assert_eq!(
        shared.gate.busy(),
        0,
        "the permit frees once the close is done"
    );
}

#[test]
fn a_socket_keeps_its_permit_until_it_is_registered() {
    let shared = shared();
    shared
        .waiting
        .lock()
        .insert(7, (Instant::now() + AUTH_WINDOW, loopback()));
    let slot = admit(&shared);
    let clients = shared.clients.lock();
    let worker = {
        let shared = Arc::clone(&shared);
        std::thread::spawn(move || {
            matches!(
                register(&shared, 7, local_client(), slot),
                Entry::Registered
            )
        })
    };
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(shared.gate.busy(), 1, "registration still holds the permit");
    assert!(shared.waiting.lock().contains_key(&7));
    drop(clients);
    assert!(worker.join().unwrap());
    wait_for("the permit frees", || shared.gate.busy() == 0);
    assert!(shared.clients.lock().contains_key(&7));
    assert!(shared.waiting.lock().is_empty());
}

#[test]
fn a_crowded_or_gone_socket_hands_its_permit_back_for_teardown() {
    let shared = shared();
    for id in 0..MAX_CLIENTS as u64 {
        shared.clients.lock().insert(100 + id, local_client());
    }
    shared
        .waiting
        .lock()
        .insert(7, (Instant::now() + AUTH_WINDOW, loopback()));
    let slot = admit(&shared);
    let Entry::Crowded(slot) = register(&shared, 7, local_client(), slot) else {
        panic!("a full bridge refuses the socket");
    };
    assert_eq!(shared.gate.busy(), 1, "teardown still holds the permit");
    drop(slot);
    let slot = admit(&shared);
    let Entry::Gone(slot) = register(&shared, 8, local_client(), slot) else {
        panic!("a socket that already left waiting is gone");
    };
    assert_eq!(shared.gate.busy(), 1);
    drop(slot);
    assert_eq!(shared.gate.busy(), 0);
}
