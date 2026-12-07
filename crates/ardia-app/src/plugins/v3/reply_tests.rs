use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use ardia_state::{Action, TabId};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::cleanup_tests::owned;
use super::crx;
use super::env::{DevtoolsOp, Done, Guard, V3Env, Watcher};
use super::extensions::{self, ExtensionHost, Wanted};
use super::extensions_round::path_text;
use super::lane::{EnvHost, LateInstall};
use super::pillars_tests::FakeEngine;
use super::staging::{self, Journal, Owned};

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    AtOnce,
    Held,
    After(Duration),
}

struct ReplyEngine {
    engine: Arc<FakeEngine>,
    answer: Mutex<Answer>,
    wait: Duration,
    held: Mutex<Vec<(String, String, Value, Done)>>,
    racers: Mutex<Vec<JoinHandle<()>>>,
}

impl ReplyEngine {
    fn new(engine: Arc<FakeEngine>, answer: Answer, wait: Duration) -> Arc<ReplyEngine> {
        Arc::new(ReplyEngine {
            engine,
            answer: Mutex::new(answer),
            wait,
            held: Mutex::default(),
            racers: Mutex::default(),
        })
    }

    fn release(&self) {
        let held = std::mem::take(&mut *self.held.lock());
        for (profile, service, args, done) in held {
            done(self.engine.answer(&profile, &service, &args));
        }
    }

    fn join(&self) {
        for racer in std::mem::take(&mut *self.racers.lock()) {
            racer.join().unwrap();
        }
    }
}

impl V3Env for ReplyEngine {
    fn state(&self) -> Option<Arc<ardia_state::BrowserState>> {
        None
    }

    fn watch(&self, _changed: Watcher) -> Option<Guard> {
        None
    }

    fn dispatch(&self, _action: Action) -> Result<Option<TabId>, String> {
        Err("no browser in tests".into())
    }

    fn control(&self, method: &str, _params: Value, done: Done) {
        done(Err(format!("{method} isn't served in tests")));
    }

    fn devtools(&self, _op: DevtoolsOp, done: Done) {
        done(Err("no DevTools in tests".into()));
    }

    fn changed(&self) {}

    fn toast(&self, _title: &str, _message: &str) {}

    fn engine_call(&self, profile: &str, service: &str, args: Value, done: Done) {
        let installing = service == extensions::INSTALL || service == extensions::INSTALL_CRX;
        match *self.answer.lock() {
            Answer::Held if installing => {
                self.held
                    .lock()
                    .push((profile.into(), service.into(), args, done))
            }
            Answer::After(delay) if installing => {
                let engine = Arc::clone(&self.engine);
                let (profile, service) = (profile.to_owned(), service.to_owned());
                self.racers.lock().push(std::thread::spawn(move || {
                    std::thread::sleep(delay);
                    done(engine.answer(&profile, &service, &args));
                }));
            }
            _ => done(self.engine.answer(profile, service, &args)),
        }
    }

    fn extension_profiles(&self) -> Vec<String> {
        self.engine.profiles()
    }

    fn engine_wait(&self) -> Duration {
        self.wait
    }
}

fn counting_late() -> (Arc<AtomicUsize>, LateInstall) {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    let late: LateInstall = Arc::new(move |_: &str, _: &str, reply: Result<Value, String>| {
        assert!(reply.is_ok(), "{reply:?}");
        seen.fetch_add(1, Ordering::AcqRel);
    });
    (count, late)
}

#[test]
fn every_install_reply_is_returned_or_handed_on_exactly_once() {
    let engine = FakeEngine::with_profiles(&["Default"]);
    let args = || json!({ "path": "/nowhere/ext" });
    let (late_count, late) = counting_late();
    let at_once = ReplyEngine::new(Arc::clone(&engine), Answer::AtOnce, Duration::ZERO);
    let host = EnvHost {
        env: at_once,
        late: Some(Arc::clone(&late)),
        reloaded: None,
    };
    assert!(host.install("Default", extensions::INSTALL, args()).is_ok());
    assert_eq!(late_count.load(Ordering::Acquire), 0);

    let held = ReplyEngine::new(Arc::clone(&engine), Answer::Held, Duration::ZERO);
    let host = EnvHost {
        env: Arc::clone(&held) as Arc<dyn V3Env>,
        late: Some(Arc::clone(&late)),
        reloaded: None,
    };
    let waited = host.install("Default", extensions::INSTALL, args());
    assert!(matches!(&waited, Err(problem) if extensions::timed_out(problem)));
    held.release();
    assert_eq!(
        late_count.load(Ordering::Acquire),
        1,
        "the late reply lands"
    );

    for round in 0..300u64 {
        let (late_count, late) = counting_late();
        let delay = Duration::from_micros(200 + (round % 7) * 150);
        let racing = ReplyEngine::new(
            Arc::clone(&engine),
            Answer::After(delay),
            Duration::from_micros(900),
        );
        let host = EnvHost {
            env: Arc::clone(&racing) as Arc<dyn V3Env>,
            late: Some(late),
            reloaded: None,
        };
        let returned = host.install("Default", extensions::INSTALL, args()).is_ok();
        racing.join();
        assert_eq!(
            usize::from(returned) + late_count.load(Ordering::Acquire),
            1,
            "round {round}: the reply is never lost or doubled"
        );
    }
}

#[test]
fn a_crx_refresh_that_answers_late_is_tracked_and_adopted() {
    let data = tempfile::tempdir().unwrap();
    let raw = [7u8; crx::ID_BYTES];
    let id = crx::encode_id(&raw);
    let target = staging::staged_dir(data.path(), "p", "tool")
        .unwrap()
        .with_extension("crx");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, crx::package(&raw, b"zip v2")).unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let store = format!("/profile/Extensions/{id}/1.0_0");
    engine
        .installed
        .lock()
        .insert("Default".into(), vec![(id.clone(), store)]);
    let journal = Arc::new(Mutex::new(Journal::in_memory()));
    journal
        .lock()
        .record(Owned {
            crx: true,
            ..owned("p", "tool", "Default", &id)
        })
        .unwrap();
    let held = ReplyEngine::new(Arc::clone(&engine), Answer::Held, Duration::ZERO);
    let landing = Arc::clone(&journal);
    let late: LateInstall = Arc::new(move |profile: &str, path: &str, reply| {
        let landed = reply
            .ok()
            .and_then(|reply| reply.get("id").and_then(Value::as_str).map(str::to_owned));
        landing
            .lock()
            .landed_late(profile, path, landed.as_deref(), &Default::default())
            .unwrap();
    });
    let host = EnvHost {
        env: Arc::clone(&held) as Arc<dyn V3Env>,
        late: Some(late),
        reloaded: None,
    };
    let wanted = vec![Wanted {
        name: "tool".into(),
        digest: "v2".into(),
        path: target.clone(),
        crx: true,
    }];
    let keep = BTreeSet::new();
    let waited = extensions::sync(&host, &journal, data.path(), "p", &wanted, &keep);
    assert_eq!(waited.failed, vec!["tool".to_owned()]);
    let path = path_text(&target);
    {
        let journal = journal.lock();
        assert!(
            journal.flying("Default", &path),
            "the refresh stays in flight"
        );
        assert_eq!(journal.pending().len(), 1);
        assert_eq!(
            journal.pending()[0].expected_id.as_deref(),
            Some(id.as_str())
        );
    }
    held.release();
    assert!(
        !journal.lock().flying("Default", &path),
        "the late reply lands it"
    );

    let adopted = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &wanted, &keep);
    assert_eq!(adopted.reloaded.len(), 1, "{:?}", adopted.problems);
    let journal = journal.lock();
    assert!(journal.pending().is_empty());
    assert_eq!(journal.of("p")[0].digest, "v2");
    assert_eq!(engine.ids("Default"), vec![id]);
}
