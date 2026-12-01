use std::collections::{HashMap, HashSet};
use std::time::Duration;

use ardia_state::ProfileId;
use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, ExtractContext, Extraction, ScopeState,
};
use ardia_state::sync_engine::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroize;

use super::{CycleContext, data_engine};

pub const PASSWORD: &str = "pws:";
pub const LEGACY_PASSWORD: &str = "pw:";
pub const READ_INTERVAL_MS: i64 = 30_000;
pub const QUIET_MS: i64 = 30_000;
const PARTIAL_REPLACES: &str = "passwordPartialReplaces";
const SETTLE_TRIES: usize = 20;
const SETTLE_PAUSE: Duration = Duration::from_millis(250);

pub fn key_of(origin: &str, username: &str) -> String {
    format!("{PASSWORD}{origin}\n{username}")
}

#[derive(Clone, Debug, PartialEq)]
pub struct SealedLogin {
    pub origin: String,
    pub username: String,
    pub sealed: Option<String>,
    pub created: i64,
    pending_conflict: Option<PendingCopy>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct PartialReplace {
    original: String,
    written: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingCopy {
    written: String,
    confirmed: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum SaveResult {
    Saved,
    Partial,
    Failed,
}

struct LoginCandidate<'a> {
    modified: f64,
    password: &'a str,
    created: f64,
}

pub fn login_origin(realm: &str) -> Option<String> {
    let origin = realm.strip_suffix('/').unwrap_or(realm);
    let rest = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))?;
    (!rest.is_empty() && !rest.chars().any(|c| c == '/' || c.is_whitespace()))
        .then(|| origin.to_owned())
}

fn wipe(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe),
        Value::Object(map) => map.values_mut().for_each(wipe),
        _ => {}
    }
}

pub fn sealed_logins(
    reply: &str,
    seal: &dyn Fn(&str, &str, &str) -> Option<String>,
) -> Option<Vec<SealedLogin>> {
    sealed_logins_with_pending(reply, seal, |_, _| None)
}

fn sealed_logins_with_pending(
    reply: &str,
    seal: &dyn Fn(&str, &str, &str) -> Option<String>,
    pending: impl Fn(&str, &str) -> Option<(String, PendingCopy)>,
) -> Option<Vec<SealedLogin>> {
    let mut parsed: Value = serde_json::from_str(reply).ok()?;
    let result = (|| {
        let logins = parsed.get("logins")?.as_array()?;
        let mut by_login: IndexMap<_, Vec<LoginCandidate<'_>>> = IndexMap::new();
        for login in logins {
            let realm = login.get("realm")?.as_str()?;
            let username = login.get("username")?.as_str()?;
            let password = login.get("password")?.as_str()?;
            let created = login.get("created")?.as_f64()?;
            let Some(origin) = login_origin(realm) else {
                continue;
            };
            let modified = login.get("modified").and_then(Value::as_f64).unwrap_or(0.0);
            by_login
                .entry((origin, username))
                .or_default()
                .push(LoginCandidate {
                    modified,
                    password,
                    created,
                });
        }
        let out = by_login
            .into_iter()
            .filter_map(|((origin, username), candidates)| {
                let mut chosen = candidates.iter().reduce(|first, next| {
                    if next.modified > first.modified {
                        next
                    } else {
                        first
                    }
                })?;
                let mut sealed = seal(chosen.password, &origin, username);
                let mut pending_conflict = None;
                if candidates.len() > 1
                    && let Some(winner) = sealed.as_deref()
                    && let Some((base, pending)) = pending(&key_of(&origin, username), winner)
                {
                    let local = candidates
                        .iter()
                        .filter_map(|candidate| {
                            if candidate.password == chosen.password {
                                return None;
                            }
                            let secret = seal(candidate.password, &origin, username)?;
                            (secret != base && secret != pending.written)
                                .then_some((candidate, secret))
                        })
                        .reduce(|first, next| {
                            if next.0.modified > first.0.modified {
                                next
                            } else {
                                first
                            }
                        });
                    if let Some((local, secret)) = local {
                        chosen = local;
                        sealed = Some(secret);
                        pending_conflict = Some(pending);
                    }
                }
                Some(SealedLogin {
                    origin,
                    username: username.to_owned(),
                    sealed,
                    created: chosen.created as i64,
                    pending_conflict,
                })
            })
            .collect();
        Some(out)
    })();
    wipe(&mut parsed);
    result
}

#[derive(Default)]
struct Memory {
    last_read: i64,
    quiet_until: i64,
    created: HashMap<String, i64>,
    passwordless: HashSet<String>,
}

#[derive(Clone)]
struct Local {
    origin: String,
    username: String,
    sealed: String,
    created: i64,
    pending_conflict: Option<PendingCopy>,
}

pub struct PasswordsAdapter {
    cx: CycleContext,
    profile: ProfileId,
    forced: bool,
    slot: String,
}

pub fn adapter(cx: &CycleContext, profile: &ProfileId, forced: bool) -> Box<dyn Adapter> {
    Box::new(PasswordsAdapter {
        cx: cx.clone(),
        profile: profile.clone(),
        forced,
        slot: format!("passwords:{profile}"),
    })
}

fn password_value(value: Option<&Value>) -> Option<(String, String, String)> {
    let v = value?.as_object()?;
    Some((
        v.get("o")?.as_str()?.to_owned(),
        v.get("u")?.as_str()?.to_owned(),
        v.get("s")?.as_str()?.to_owned(),
    ))
}

fn confirmed_partial_replaces(state: &ScopeState) -> IndexMap<String, PartialReplace> {
    state
        .other
        .get(PARTIAL_REPLACES)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

fn pending_password(
    state: &ScopeState,
    confirmed: &IndexMap<String, PartialReplace>,
    key: &str,
    base: Option<Value>,
    winner: &str,
) -> Option<(String, PendingCopy)> {
    let (_, _, base) = password_value(base.as_ref())?;
    if base == winner {
        return None;
    }
    let confirmed = confirmed
        .get(key)
        .is_some_and(|write| write.original == base && write.written == winner);
    let secret_matches = |value: Option<&str>, expected: &str| {
        value
            .and_then(|value| serde_json::from_str::<Value>(value).ok())
            .and_then(|value| password_value(Some(&value)))
            .is_some_and(|(_, _, secret)| secret == expected)
    };
    let uncertain = || {
        state.applying.iter().flatten().any(|batch| {
            batch.p == PASSWORD
                && batch.ok.is_none()
                && (batch.f.is_some() || batch.l != ardia_state::sync_engine::scope::this_launch())
                && !batch.settled.contains(key)
                && !batch.superseded.contains(key)
                && batch.k.get(key).is_some_and(|(from, to)| {
                    secret_matches(from.as_deref(), &base) && secret_matches(to.as_deref(), winner)
                })
        })
    };
    (confirmed || uncertain()).then(|| {
        (
            base,
            PendingCopy {
                written: winner.to_owned(),
                confirmed,
            },
        )
    })
}

impl PasswordsAdapter {
    fn with_memory<T>(&self, f: impl FnOnce(&mut Memory) -> T) -> T {
        let mut memory = self.cx.memory.lock();
        f(memory.slot::<Memory>(&self.slot))
    }

    fn read(
        &self,
        pending: impl Fn(&str, &str) -> Option<(String, PendingCopy)>,
    ) -> Option<IndexMap<String, Local>> {
        let keys = self.cx.keys.clone()?;
        let reply =
            data_engine::call_secret(&self.cx, &self.profile, "ac_passwords_logins", json!({}))?;
        let seal = |password: &str, origin: &str, username: &str| {
            keys.seal_password(password, origin, username).ok()
        };
        let list = sealed_logins_with_pending(&reply, &seal, pending)?;
        let passwordless: HashSet<String> = list
            .iter()
            .filter(|l| l.sealed.is_none())
            .map(|l| key_of(&l.origin, &l.username))
            .collect();
        self.with_memory(|m| m.passwordless = passwordless);
        Some(
            list.into_iter()
                .filter_map(|l| {
                    let sealed = l.sealed?;
                    Some((
                        key_of(&l.origin, &l.username),
                        Local {
                            origin: l.origin,
                            username: l.username,
                            sealed,
                            created: l.created,
                            pending_conflict: l.pending_conflict,
                        },
                    ))
                })
                .collect(),
        )
    }

    fn save(
        &self,
        origin: &str,
        username: &str,
        sealed: &str,
        replacing: Option<&str>,
    ) -> SaveResult {
        let Some(keys) = self.cx.keys.clone() else {
            return SaveResult::Failed;
        };
        let Ok(password) = keys.open_password(sealed, origin, username) else {
            log::warn!("[sync] a synced password didn't open for its login; not saving it");
            return SaveResult::Failed;
        };
        let consent = ardia_telemetry::counts::consent_in_scope();
        let replaced = |saved: bool| {
            ardia_telemetry::counts::add_for(consent.as_ref(), "sync_password_replaces", 1);
            if !saved {
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    "sync_password_replace_failures",
                    1,
                );
            }
        };
        let expected = match replacing {
            Some(saved) => match keys.open_password(saved, origin, username) {
                Ok(expected) => Some(expected),
                Err(_) => {
                    log::warn!("[sync] the saved password didn't open for its login; it stays");
                    replaced(false);
                    return SaveResult::Failed;
                }
            },
            None => None,
        };
        let mut args =
            json!({ "origin": origin, "username": username, "password": password.as_str() });
        if let Some(expected) = &expected {
            args["expected"] = Value::String(expected.as_str().to_owned());
            args["reportPartial"] = Value::Bool(true);
        }
        let reply = data_engine::call_secret(&self.cx, &self.profile, "ac_passwords_replace", args);
        let result = match reply
            .as_deref()
            .and_then(|json| serde_json::from_str::<Value>(json).ok())
        {
            Some(value) if value["partial"] == Value::Bool(true) => SaveResult::Partial,
            Some(value) => match ardia_engine::services::reply_error(&value) {
                None => SaveResult::Saved,
                Some(_) => SaveResult::Failed,
            },
            None => SaveResult::Failed,
        };
        let saved = result == SaveResult::Saved;
        if expected.is_some() {
            replaced(saved);
            if !saved {
                log::warn!("[sync] a saved login couldn't be fully updated");
            }
        } else {
            ardia_telemetry::counts::add_for(consent.as_ref(), "sync_password_adds", 1);
            if !saved {
                ardia_telemetry::counts::add_for(consent.as_ref(), "sync_password_add_failures", 1);
            }
        }
        result
    }
}

impl PasswordsAdapter {
    fn remove(&self, have: &Local) -> bool {
        let Some(keys) = self.cx.keys.clone() else {
            return false;
        };
        let Ok(expected) = keys.open_password(&have.sealed, &have.origin, &have.username) else {
            log::warn!("[sync] the saved password didn't open for its login; it stays");
            return false;
        };
        let args = json!({
            "origin": have.origin,
            "username": have.username,
            "expected": expected.as_str(),
        });
        data_engine::call_secret(&self.cx, &self.profile, "ac_passwords_remove_synced", args)
            .is_some()
    }
}

impl Adapter for PasswordsAdapter {
    fn prefix(&self) -> &str {
        PASSWORD
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        let now = ardia_state::store::now_ms();
        let (quiet_until, last_read) = self.with_memory(|m| (m.quiet_until, m.last_read));
        if now < quiet_until || (now - last_read < READ_INTERVAL_MS && !self.forced) {
            return None;
        }
        let confirmed = confirmed_partial_replaces(cx.state());
        let local = self.read(|key, winner| {
            pending_password(cx.state(), &confirmed, key, cx.base(key), winner)
        })?;
        let mut blocked = self.with_memory(|m| {
            m.last_read = now;
            m.created = local.iter().map(|(k, l)| (k.clone(), l.created)).collect();
            m.passwordless.clone()
        });
        blocked.extend(
            local
                .iter()
                .filter(|(_, login)| login.pending_conflict.is_some())
                .map(|(key, _)| key.clone()),
        );
        let values: IndexMap<String, Value> = local
            .into_iter()
            .filter(|(_, login)| login.pending_conflict.is_none())
            .map(|(k, l)| (k, json!({ "o": l.origin, "u": l.username, "s": l.sealed })))
            .collect();
        Some(Extraction::of(values).ignoring(move |key| blocked.contains(key)))
    }

    fn edited_at(&self, value: &Value) -> Option<i64> {
        let (o, u, _) = password_value(Some(value))?;
        self.with_memory(|m| m.created.get(&key_of(&o, &u)).copied())
            .filter(|c| *c != 0)
    }

    fn apply_waits(&self) -> bool {
        !data_engine::profile_open(&self.cx, &self.profile)
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        records: &ApplyRecords,
    ) -> bool {
        let confirmed = confirmed_partial_replaces(records.state());
        let Some(local) = self.read(|key, winner| {
            pending_password(records.state(), &confirmed, key, records.base(key), winner)
        }) else {
            return false;
        };
        let mut partial = confirmed.clone();
        let result = (|| {
            let passwordless = self.with_memory(|m| m.passwordless.clone());
            let mut ok = true;
            for key in changed {
                if records.held() {
                    return false;
                }
                if passwordless.contains(key) {
                    records.defer(key);
                    continue;
                }
                if let Some(have) = local.get(key)
                    && let Some(pending) = &have.pending_conflict
                {
                    if pending.confirmed
                        && self.save(
                            &have.origin,
                            &have.username,
                            &have.sealed,
                            Some(&pending.written),
                        ) == SaveResult::Saved
                    {
                        partial.shift_remove(key);
                    }
                    records.defer(key);
                    continue;
                }
                let known = password_value(records.base(key).as_ref()).map(|(_, _, s)| s);
                if partial
                    .get(key)
                    .is_some_and(|entry| Some(&entry.original) != known.as_ref())
                {
                    partial.shift_remove(key);
                }
                let value = password_value(visible.get(key));
                if visible.contains_key(key) && value.is_none() {
                    return false;
                }
                let have = local.get(key);
                if let Some(have) = have
                    && known.as_deref() != Some(have.sealed.as_str())
                {
                    continue;
                }
                match (value, have) {
                    (Some((o, u, s)), have) => {
                        if have.is_some_and(|h| h.sealed == s) {
                            continue;
                        }
                        match self.save(&o, &u, &s, have.map(|h| h.sealed.as_str())) {
                            SaveResult::Saved => {
                                partial.shift_remove(key);
                                records.landed(key);
                            }
                            SaveResult::Partial => {
                                if let Some(original) = known {
                                    partial.insert(
                                        key.clone(),
                                        PartialReplace {
                                            original,
                                            written: s,
                                        },
                                    );
                                }
                                ok = false;
                            }
                            SaveResult::Failed => ok = false,
                        }
                    }
                    (None, Some(have)) => {
                        let deleted = self.remove(have);
                        if deleted {
                            records.landed(key);
                        }
                        ok = deleted && ok;
                    }
                    (None, None) => {}
                }
            }
            let landed = |now: &IndexMap<String, Local>, key: &str| match visible.get(key) {
                None => !now.contains_key(key),
                Some(value) => password_value(Some(value))
                    .is_none_or(|(_, _, s)| now.get(key).is_some_and(|l| l.sealed == s)),
            };
            let mut settled = false;
            for attempt in 0..SETTLE_TRIES {
                if records.held() {
                    return false;
                }
                let passwordless = self.with_memory(|m| m.passwordless.clone());
                settled = self.read(|_, _| None).is_some_and(|now| {
                    changed.iter().all(|k| {
                        passwordless.contains(k)
                            || local
                                .get(k)
                                .is_some_and(|login| login.pending_conflict.is_some())
                            || landed(&now, k)
                    })
                });
                if settled {
                    break;
                }
                if attempt + 1 < SETTLE_TRIES {
                    std::thread::sleep(SETTLE_PAUSE);
                }
            }
            if !settled {
                self.with_memory(|m| m.quiet_until = ardia_state::store::now_ms() + QUIET_MS);
            }
            ok
        })();
        if partial != confirmed {
            records.set_local_metadata(
                PARTIAL_REPLACES,
                if partial.is_empty() {
                    Value::Null
                } else {
                    json!(partial)
                },
            );
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_engine::adapters::data_engine::fake;
    use crate::sync_engine::adapters::tests_support::{MemoryTransport, run_cycle};
    use ardia_state::BrowserState;
    use parking_lot::Mutex;
    use std::sync::Arc;

    type Logins = Arc<Mutex<Vec<(String, String, String)>>>;

    fn serve(engine: &fake::FakeEngine, logins: Logins) {
        engine.answer(move |name, args| match name {
            "ac_passwords_logins" => {
                let list: Vec<Value> = logins.lock().iter().map(|(o, u, p)| json!({ "realm": format!("{o}/"), "username": u, "password": p, "created": 1000.0 })).collect();
                Some(json!({ "logins": list }))
            }
            "ac_passwords_replace" => {
                let entry = (args["origin"].as_str()?.to_owned(), args["username"].as_str()?.to_owned(), args["password"].as_str()?.to_owned());
                let mut logins = logins.lock();
                let Some(expected) = args["expected"].as_str() else {
                    let here = logins.iter().find(|(o, u, _)| (o, u) == (&entry.0, &entry.1));
                    if let Some((_, _, p)) = here {
                        return (p == &entry.2).then(|| json!({ "ok": true }));
                    }
                    logins.push(entry);
                    return Some(json!({ "ok": true }));
                };
                let login = logins.iter_mut().find(|(o, u, p)| (o, u) == (&entry.0, &entry.1) && p == expected)?;
                *login = entry;
                Some(json!({ "ok": true }))
            }
            "ac_passwords_remove_synced" => {
                let (o, u) = (args["origin"].as_str()?.to_owned(), args["username"].as_str()?.to_owned());
                let expected = args["expected"].as_str()?;
                let mut logins = logins.lock();
                if logins.iter().any(|(lo, lu, p)| (lo, lu) == (&o, &u) && p != expected) {
                    return None;
                }
                logins.retain(|(lo, lu, _)| (lo, lu) != (&o, &u));
                Some(json!({ "ok": true }))
            }
            _ => None,
        });
    }

    #[test]
    fn origins_and_malformed_replies_match_sealed_logins() {
        assert_eq!(login_origin("https://a.com/"), Some("https://a.com".into()));
        assert_eq!(login_origin("https://a.com/path"), None);
        assert_eq!(login_origin("android://x"), None);
        let seal = |p: &str, _: &str, _: &str| Some(format!("sealed-{p}"));
        assert!(
            sealed_logins(
                r#"{"logins":[{"realm":"https://a.com/","username":"u"}]}"#,
                &seal
            )
            .is_none()
        );
        assert!(sealed_logins(r#"{"error":"busy"}"#, &seal).is_none());
        let list = sealed_logins(r#"{"logins":[{"realm":"https://a.com/","username":"u","password":"p","created":5},{"realm":"https://a.com/","username":"u","password":"q","created":6}]}"#, &seal).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].sealed.as_deref(), Some("sealed-p"));
    }

    #[test]
    fn a_newer_account_copy_is_visible_even_when_the_profile_copy_lists_first() {
        let seal = |p: &str, _: &str, _: &str| Some(format!("sealed-{p}"));
        let logins = sealed_logins(
            r#"{"logins":[{"realm":"https://a.com/","username":"u","password":"old","created":5,"modified":10},{"realm":"https://a.com/","username":"u","password":"new","created":4,"modified":11}]}"#,
            &seal,
        )
        .unwrap();
        assert_eq!(logins.len(), 1);
        assert_eq!(logins[0].sealed.as_deref(), Some("sealed-new"));
        assert_eq!(logins[0].created, 4);
    }

    #[test]
    fn a_confirmed_partial_password_write_recovers_before_publishing_even_after_a_new_remote_update()
     {
        use ardia_state::sync_engine::scope::SyncRecord;

        let (cx, engine) = fake::context(BrowserState::default(), "AAAA");
        let origin = "https://a.com";
        let username = "ann";
        let key = key_of(origin, username);
        let seal = |password| {
            cx.keys
                .as_ref()
                .unwrap()
                .seal_password(password, origin, username)
                .unwrap()
        };
        let value = |secret| json!({"o": origin, "u": username, "s": secret});
        let old = seal("old");
        let remote = seal("remote");
        let update = seal("remote again");
        let edit = seal("local edit");
        let mut state = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        state.put_base(&key, value(old.clone()).to_string());
        state.records.insert(
            key.clone(),
            SyncRecord {
                h: "000000000001054:0000:BBBB".into(),
                v: value(remote.clone()),
                o: ("BBBB".into(), 1),
            },
        );
        state.unapplied.push(key.clone());
        let copies = Arc::new(Mutex::new(("old".to_owned(), "old".to_owned())));
        let stored = copies.clone();
        engine.answer(move |name, args| {
            let mut stored = stored.lock();
            match name {
                "ac_passwords_logins" => Some(json!({"logins": [
                    {"realm": "https://a.com/", "username": "ann", "password": stored.0, "created": 1000, "modified": 1042},
                    {"realm": "https://a.com/", "username": "ann", "password": stored.1, "created": 1000, "modified": 1054}
                ]})),
                "ac_passwords_replace" => match (args["expected"].as_str()?, args["password"].as_str()?) {
                    ("old", "remote") => {
                        assert_eq!(args["reportPartial"], true);
                        *stored = ("local edit".into(), "remote".into());
                        Some(json!({"partial": true}))
                    }
                    ("remote", "local edit") => {
                        stored.1 = "local edit".into();
                        Some(json!({"ok": true}))
                    }
                    _ => panic!("unexpected password write"),
                },
                _ => None,
            }
        });
        let profile = ProfileId::from("default");
        let transport = MemoryTransport::default();
        run_cycle(
            &transport,
            "p:x",
            &mut state,
            "AAAA",
            vec![adapter(&cx, &profile, true)],
        );
        let mut state: ScopeState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(
            confirmed_partial_replaces(&state)[&key],
            PartialReplace {
                original: old,
                written: remote.clone()
            }
        );
        state.records.insert(
            key.clone(),
            SyncRecord {
                h: "000000000001056:0000:BBBB".into(),
                v: value(update),
                o: ("BBBB".into(), 2),
            },
        );
        for _ in 0..3 {
            run_cycle(
                &transport,
                "p:x",
                &mut state,
                "AAAA",
                vec![adapter(&cx, &profile, true)],
            );
        }
        assert_eq!(*copies.lock(), ("local edit".into(), "local edit".into()));
        assert_eq!(state.records[&key].v["s"], edit);
        assert!(confirmed_partial_replaces(&state).is_empty());
        assert!(
            transport
                .all_ops()
                .iter()
                .all(|(_, value)| value["s"] != remote)
        );
        assert_eq!(
            engine
                .names()
                .iter()
                .filter(|name| *name == "ac_passwords_replace")
                .count(),
            2
        );
    }

    #[test]
    fn a_failed_apply_step_without_an_engine_receipt_cannot_authorize_a_repair() {
        use ardia_state::sync_engine::apply_batches::ApplyBatch;
        let key = "pws:https://a.com\nann";
        let value = |s| json!({"o": "https://a.com", "u": "ann", "s": s});
        let state = ScopeState {
            applying: Some(vec![ApplyBatch {
                id: 1,
                p: PASSWORD.into(),
                l: "prior-launch".into(),
                at: 10,
                done: Some(1.0),
                r: None,
                f: Some(1),
                ok: None,
                cut: None,
                k: IndexMap::from([(
                    key.into(),
                    (
                        Some(value("base").to_string()),
                        Some(value("remote").to_string()),
                    ),
                )]),
                settled: HashSet::new(),
                superseded: HashSet::new(),
            }]),
            ..ScopeState::default()
        };
        let (_, copy) =
            pending_password(&state, &IndexMap::new(), key, Some(value("base")), "remote").unwrap();
        assert!(!copy.confirmed);
    }

    #[test]
    fn passwords_go_both_ways_sealed_and_old_records_stay_untouched() {
        let transport = MemoryTransport::default();
        let (a, ea) = fake::context(BrowserState::default(), "AAAA");
        let (b, eb) = fake::context(BrowserState::default(), "BBBB");
        let la: Logins = Arc::new(Mutex::new(vec![(
            "https://a.com".into(),
            "ann".into(),
            "secret-a".into(),
        )]));
        let lb: Logins = Arc::new(Mutex::new(vec![(
            "https://b.com".into(),
            "bob".into(),
            "secret-b".into(),
        )]));
        serve(&ea, la.clone());
        serve(&eb, lb.clone());
        transport.inject(
            "p:x",
            "OLD1",
            vec![(
                "pw:https://c.com\ncat",
                json!({ "o": "https://c.com", "u": "cat", "p": "plain" }),
            )],
        );
        let profile = ProfileId::default_profile();
        let mut sa = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let mut sb = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        run_cycle(
            &transport,
            "p:x",
            &mut sa,
            "AAAA",
            vec![adapter(&a, &profile, true)],
        );
        run_cycle(
            &transport,
            "p:x",
            &mut sb,
            "BBBB",
            vec![adapter(&b, &profile, true)],
        );
        run_cycle(
            &transport,
            "p:x",
            &mut sa,
            "AAAA",
            vec![adapter(&a, &profile, true)],
        );
        assert!(
            la.lock()
                .iter()
                .any(|(o, u, p)| o == "https://b.com" && u == "bob" && p == "secret-b")
        );
        assert!(
            lb.lock()
                .iter()
                .any(|(o, u, p)| o == "https://a.com" && u == "ann" && p == "secret-a")
        );
        let record = &sa.records["pws:https://a.com\nann"].v;
        assert!(record["s"].as_str().is_some() && record.get("p").is_none());
        assert!(
            !transport
                .all_ops()
                .iter()
                .any(|(_, v)| v.to_string().contains("secret-"))
        );
        lb.lock().retain(|(o, _, _)| o != "https://a.com");
        run_cycle(
            &transport,
            "p:x",
            &mut sb,
            "BBBB",
            vec![adapter(&b, &profile, true)],
        );
        run_cycle(
            &transport,
            "p:x",
            &mut sa,
            "AAAA",
            vec![adapter(&a, &profile, true)],
        );
        assert!(!la.lock().iter().any(|(o, _, _)| o == "https://a.com"));
        assert!(
            ea.names().iter().any(|n| n == "ac_passwords_remove_synced")
                && !ea.names().iter().any(|n| n == "ac_passwords_remove"),
            "a synced deletion removes only copies that still hold the synced password"
        );
        assert_eq!(sa.records["pw:https://c.com\ncat"].v["p"], json!("plain"));
        assert!(
            transport
                .all_ops()
                .iter()
                .all(|(k, v)| !k.starts_with("pw:") || !v.is_null())
        );
    }

    #[test]
    fn a_failed_replacement_keeps_the_saved_login_and_stays_pending() {
        let started = crate::telemetry::test_client::start_isolated(true);
        let counted = |field: &str| {
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
                .get(field)
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        counted("sync_password_replaces");
        let transport = MemoryTransport::default();
        let (a, ea) = fake::context(BrowserState::default(), "AAAA");
        let (b, eb) = fake::context(BrowserState::default(), "BBBB");
        let la: Logins = Arc::new(Mutex::new(vec![(
            "https://a.com".into(),
            "ann".into(),
            "old".into(),
        )]));
        let lb: Logins = Arc::new(Mutex::new(Vec::new()));
        serve(&ea, la.clone());
        serve(&eb, lb.clone());
        let profile = ProfileId::default_profile();
        let mut sa = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let mut sb = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let cycle = |cx: &CycleContext, scope: &mut ScopeState, device: &str| {
            run_cycle(
                &transport,
                "p:x",
                scope,
                device,
                vec![adapter(cx, &profile, true)],
            )
        };
        cycle(&a, &mut sa, "AAAA");
        cycle(&b, &mut sb, "BBBB");
        assert_eq!(lb.lock().len(), 1);
        lb.lock()[0].2 = "new".into();
        cycle(&b, &mut sb, "BBBB");

        *ea.failing.lock() = vec!["ac_passwords_replace".into()];
        cycle(&a, &mut sa, "AAAA");
        assert_eq!(
            *la.lock(),
            vec![(
                "https://a.com".to_owned(),
                "ann".to_owned(),
                "old".to_owned()
            )],
            "a failed replacement keeps the working login"
        );
        assert!(!ea.names().iter().any(|n| n == "ac_passwords_remove"));
        let tried = counted("sync_password_replace_failures");
        assert!(tried >= 1, "a replace that didn't save counts as a failure");

        ea.failing.lock().clear();
        cycle(&a, &mut sa, "AAAA");
        assert_eq!(
            *la.lock(),
            vec![(
                "https://a.com".to_owned(),
                "ann".to_owned(),
                "new".to_owned()
            )],
            "the replacement stays pending and lands on the next cycle"
        );
        let taken = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(taken.get("sync_password_replaces"), Some(&json!(1)));
        assert!(taken.get("sync_password_replace_failures").is_none());
        assert!(taken.get("sync_password_replaces_refused").is_none());
        drop(started);
    }

    #[test]
    fn each_synced_password_added_here_is_counted_and_so_is_each_add_that_fails() {
        let started = crate::telemetry::test_client::start_isolated(true);
        let take = || ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let field = |counts: &serde_json::Map<String, Value>, name: &str| {
            counts.get(name).and_then(Value::as_u64).unwrap_or(0)
        };
        take();
        let transport = MemoryTransport::default();
        let (a, ea) = fake::context(BrowserState::default(), "AAAA");
        let (b, eb) = fake::context(BrowserState::default(), "BBBB");
        let la: Logins = Arc::new(Mutex::new(vec![(
            "https://a.com".into(),
            "ann".into(),
            "secret-a".into(),
        )]));
        let lb: Logins = Arc::new(Mutex::new(Vec::new()));
        serve(&ea, la);
        serve(&eb, lb.clone());
        let profile = ProfileId::default_profile();
        let mut sa = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let mut sb = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let cycle = |cx: &CycleContext, scope: &mut ScopeState, device: &str| {
            run_cycle(
                &transport,
                "p:x",
                scope,
                device,
                vec![adapter(cx, &profile, true)],
            )
        };
        cycle(&a, &mut sa, "AAAA");
        take();
        *eb.failing.lock() = vec!["ac_passwords_replace".into()];
        cycle(&b, &mut sb, "BBBB");
        assert!(lb.lock().is_empty());
        let counts = take();
        let tried = field(&counts, "sync_password_adds");
        assert!(tried >= 1, "an add that didn't save is still an add");
        assert_eq!(field(&counts, "sync_password_add_failures"), tried);
        eb.failing.lock().clear();
        cycle(&b, &mut sb, "BBBB");
        assert_eq!(lb.lock().len(), 1);
        let counts = take();
        assert_eq!(field(&counts, "sync_password_adds"), 1);
        assert_eq!(field(&counts, "sync_password_add_failures"), 0);
        assert_eq!(field(&counts, "sync_password_replaces"), 0);
        assert!(
            !eb.names().iter().any(|n| n == "ac_passwords_add"),
            "a synced login is added only while it is absent, through ac_passwords_replace"
        );
        drop(started);
    }

    #[test]
    fn a_failed_read_publishes_and_deletes_nothing() {
        let (a, ea) = fake::context(BrowserState::default(), "AAAA");
        ea.answer(|name, _| {
            (name == "ac_passwords_logins").then(|| json!({ "error": "undecryptable" }))
        });
        let mut state = ScopeState::default();
        state.put_base("pws:https://a.com\nann", "{}".into());
        let mut adapter = adapter(&a, &ProfileId::default_profile(), true);
        assert!(adapter.extract(&ExtractContext::new(&state, 0)).is_none());
    }
}
