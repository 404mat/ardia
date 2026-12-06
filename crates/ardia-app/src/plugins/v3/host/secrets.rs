use std::collections::BTreeMap;
use std::sync::Arc;

use ardia_shell::{HostModule, Signature};
use parking_lot::Mutex;
use serde_json::Value;

use super::{PluginCtx, text_arg};
use crate::plugins::secrets::{MAX_KEYS, MAX_VALUE_BYTES, PluginSecrets, is_secret_key};

pub enum SecretStore {
    Keychain(PluginSecrets),
    Memory(Mutex<BTreeMap<String, String>>),
}

impl SecretStore {
    pub fn for_plugin(isolated: bool) -> SecretStore {
        if isolated {
            SecretStore::Memory(Mutex::new(BTreeMap::new()))
        } else {
            SecretStore::Keychain(PluginSecrets::keychain())
        }
    }

    pub fn namespace(id: &str) -> String {
        format!("v3-{id}")
    }

    pub fn get(&self, id: &str, key: &str) -> Result<Option<String>, String> {
        match self {
            SecretStore::Keychain(secrets) => secrets.get(&Self::namespace(id), key),
            SecretStore::Memory(map) => Ok(map.lock().get(key).cloned()),
        }
    }

    pub fn set(&self, id: &str, key: &str, value: &str) -> Result<(), String> {
        if value.len() > MAX_VALUE_BYTES {
            return Err(format!("a secret is at most {} KB", MAX_VALUE_BYTES / 1024));
        }
        match self {
            SecretStore::Keychain(secrets) => secrets.set(&Self::namespace(id), key, value),
            SecretStore::Memory(map) => {
                let mut map = map.lock();
                if !map.contains_key(key) && map.len() >= MAX_KEYS {
                    return Err(format!("a plugin keeps at most {MAX_KEYS} secrets"));
                }
                map.insert(key.to_owned(), value.to_owned());
                Ok(())
            }
        }
    }

    pub fn delete(&self, id: &str, key: &str) -> Result<(), String> {
        match self {
            SecretStore::Keychain(secrets) => secrets.delete(&Self::namespace(id), key),
            SecretStore::Memory(map) => {
                map.lock().remove(key);
                Ok(())
            }
        }
    }

    pub fn keys(&self, id: &str) -> Result<Vec<String>, String> {
        match self {
            SecretStore::Keychain(secrets) => secrets.keys(&Self::namespace(id)),
            SecretStore::Memory(map) => Ok(map.lock().keys().cloned().collect()),
        }
    }
}

fn key_arg(args: &[Value]) -> Result<String, String> {
    let key = text_arg(args, 0, "key")?;
    if is_secret_key(&key) {
        Ok(key)
    } else {
        Err("a secret key is 1 to 64 letters, digits, dashes or underscores".into())
    }
}

pub fn module(ctx: &Arc<PluginCtx>) -> HostModule {
    let store = Arc::new(SecretStore::for_plugin(ctx.isolated));
    let calls: [Arc<SecretStore>; 4] = std::array::from_fn(|_| Arc::clone(&store));
    let [get_store, set_store, delete_store, keys_store] = calls;
    let (get_ctx, set_ctx, delete_ctx, keys_ctx) = (
        Arc::clone(ctx),
        Arc::clone(ctx),
        Arc::clone(ctx),
        Arc::clone(ctx),
    );
    HostModule::new("ardia/secrets")
        .doc("Secrets kept for this plugin in the system keychain.")
        .async_fn(
            "get",
            Signature::new()
                .param("key", "string")
                .returns("Promise<string | null>"),
            move |args, responder| {
                let store = Arc::clone(&get_store);
                get_ctx.io(responder, move |ctx| {
                    Ok(store
                        .get(&ctx.id, &key_arg(&args)?)?
                        .map_or(Value::Null, Value::String))
                });
            },
        )
        .async_fn(
            "set",
            Signature::new()
                .param("key", "string")
                .param("value", "string")
                .returns("Promise<void>"),
            move |args, responder| {
                let store = Arc::clone(&set_store);
                set_ctx.io(responder, move |ctx| {
                    let value = text_arg(&args, 1, "value")?;
                    store.set(&ctx.id, &key_arg(&args)?, &value)?;
                    Ok(Value::Null)
                });
            },
        )
        .async_fn(
            "remove",
            Signature::new()
                .param("key", "string")
                .returns("Promise<void>"),
            move |args, responder| {
                let store = Arc::clone(&delete_store);
                delete_ctx.io(responder, move |ctx| {
                    store.delete(&ctx.id, &key_arg(&args)?)?;
                    Ok(Value::Null)
                });
            },
        )
        .async_fn(
            "keys",
            Signature::new().returns("Promise<string[]>"),
            move |_, responder| {
                let store = Arc::clone(&keys_store);
                keys_ctx.io(responder, move |ctx| {
                    Ok(Value::Array(
                        store
                            .keys(&ctx.id)?
                            .into_iter()
                            .map(Value::String)
                            .collect(),
                    ))
                });
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_isolated_store_never_touches_the_keychain_and_keeps_limits() {
        let store = SecretStore::for_plugin(true);
        assert!(matches!(store, SecretStore::Memory(_)));
        store.set("p", "token", "abc").unwrap();
        assert_eq!(store.get("p", "token").unwrap().as_deref(), Some("abc"));
        assert!(
            store
                .set("p", "big", &"x".repeat(MAX_VALUE_BYTES + 1))
                .is_err()
        );
        store.delete("p", "token").unwrap();
        assert!(store.keys("p").unwrap().is_empty());
        assert_eq!(SecretStore::namespace("chat"), "v3-chat");
    }
}
