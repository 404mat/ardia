use std::path::Path;

use serde_json::{Map, Value, json};

pub const SHIM_DIR: &str = "__ardia";
pub const BACKGROUND_FILE: &str = "__ardia/background.js";
pub const WORKER_FILE: &str = "__ardia/worker.js";
pub const CONTENT_FILE: &str = "__ardia/content.js";
pub const RELAY_FILE: &str = "__ardia/relay.js";
pub const MAIN_FILE: &str = "__ardia/main.js";
pub const PORT_NAME: &str = "ardia-plugin-bridge";
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BridgeConfig {
    pub port: u16,
    pub token: String,
    pub plugin_id: String,
}

fn literal(value: &Value) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "null".into())
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

pub fn mark(plugin_id: &str, scope: &str) -> String {
    literal(&Value::String(format!(
        "__ardiaPluginBridge:{plugin_id}:{scope}"
    )))
}

const API: &str = r#"const handlers = new Map();
  const deliver = (topic, payload, source) => {
    for (const key of [topic, "*"]) {
      for (const handler of handlers.get(key) || []) {
        try { handler(payload, { topic, source }); } catch (error) { console.error(error); }
      }
    }
  };
  const on = (topic, handler) => {
    const key = String(topic);
    if (typeof handler !== "function") throw new TypeError("handler must be a function");
    const list = handlers.get(key) || [];
    list.push(handler);
    handlers.set(key, list);
    return () => handlers.set(key, (handlers.get(key) || []).filter((known) => known !== handler));
  };"#;

pub fn background_js(config: &BridgeConfig) -> String {
    let settings = literal(&json!({
        "port": config.port,
        "token": config.token,
        "pluginId": config.plugin_id,
        "portName": PORT_NAME,
    }));
    format!(
        r#"(() => {{
  if (globalThis.ardiaPluginBridge) return;
  const config = {settings};
  {API}
  const pending = new Map();
  const ports = new Set();
  let socket = null;
  let ready = false;
  let queue = [];
  let nextId = 1;
  let backoff = 250;
  const push = (frame) => {{
    const text = JSON.stringify(frame);
    if (ready && socket) socket.send(text);
    else if (queue.length < 256) queue.push(text);
  }};
  const connect = () => {{
    socket = new WebSocket("ws://127.0.0.1:" + config.port + "/");
    socket.onopen = () => socket.send(JSON.stringify({{ type: "auth", token: config.token, pluginId: config.pluginId }}));
    socket.onmessage = (event) => {{
      let frame;
      try {{ frame = JSON.parse(event.data); }} catch (error) {{ return; }}
      if (!frame || typeof frame !== "object") return;
      if (frame.type === "ready") {{
        ready = true;
        backoff = 250;
        for (const text of queue.splice(0)) socket.send(text);
        return;
      }}
      if (frame.type === "response") {{
        const waiting = pending.get(frame.id);
        if (!waiting) return;
        pending.delete(frame.id);
        if (frame.ok) waiting.resolve(frame.payload);
        else waiting.reject(new Error(frame.error || "the plugin refused the request"));
        return;
      }}
      if (frame.type === "message") {{
        deliver(frame.topic, frame.payload, "plugin");
        for (const port of ports) {{
          try {{ port.postMessage({{ type: "message", topic: frame.topic, payload: frame.payload }}); }} catch (error) {{ ports.delete(port); }}
        }}
      }}
    }};
    socket.onclose = () => {{
      ready = false;
      socket = null;
      setTimeout(connect, backoff);
      backoff = Math.min(backoff * 2, 10000);
    }};
  }};
  const request = (topic, payload, source) => {{
    const id = nextId++;
    return new Promise((resolve, reject) => {{
      pending.set(id, {{ resolve, reject }});
      push({{ type: "request", id, topic: String(topic), payload: payload === undefined ? null : payload, source }});
    }});
  }};
  const api = Object.freeze({{
    pluginId: config.pluginId,
    send: (topic, payload) => push({{ type: "send", topic: String(topic), payload: payload === undefined ? null : payload, source: "background" }}),
    request: (topic, payload) => request(topic, payload, "background"),
    on,
  }});
  chrome.runtime.onConnect.addListener((port) => {{
    if (port.name !== config.portName || (port.sender && port.sender.id !== chrome.runtime.id)) return;
    ports.add(port);
    port.onDisconnect.addListener(() => ports.delete(port));
    port.onMessage.addListener((message) => {{
      if (!message || typeof message !== "object") return;
      const source = message.source === "main" ? "main" : "content";
      if (message.type === "send") {{
        push({{ type: "send", topic: String(message.topic), payload: message.payload === undefined ? null : message.payload, source }});
      }} else if (message.type === "request") {{
        request(message.topic, message.payload, source).then(
          (payload) => port.postMessage({{ type: "response", id: message.id, ok: true, payload }}),
          (error) => port.postMessage({{ type: "response", id: message.id, ok: false, error: String((error && error.message) || error) }}),
        );
      }}
    }});
  }});
  globalThis.ardiaPluginBridge = api;
  globalThis.__ardiaPlugin = api;
  connect();
}})();
"#
    )
}

pub fn content_js(plugin_id: &str, scope: &str, relay_main: bool) -> String {
    let mark = mark(plugin_id, scope);
    let plugin = literal(&Value::String(plugin_id.to_owned()));
    let port_name = literal(&Value::String(PORT_NAME.to_owned()));
    format!(
        r#"(() => {{
  const mark = {mark};
  const relayMain = {relay_main};
  const coreKey = Symbol.for(mark + ":core");
  let core = globalThis[coreKey];
  if (!core) {{
    {API}
    const pending = new Map();
    const downstream = new Set();
    let nextId = 1;
    let port = null;
    let listening = false;
    const alive = () => {{
      try {{ return Boolean(chrome.runtime && chrome.runtime.id); }} catch (error) {{ return false; }}
    }};
    const open = () => {{
      port = chrome.runtime.connect({{ name: {port_name} }});
      port.onMessage.addListener((message) => {{
        if (!message || typeof message !== "object") return;
        if (message.type === "response") {{
          const waiting = pending.get(message.id);
          if (!waiting) return;
          pending.delete(message.id);
          if (message.ok) waiting.resolve(message.payload);
          else waiting.reject(new Error(message.error || "the plugin refused the request"));
        }} else if (message.type === "message") {{
          deliver(message.topic, message.payload, "plugin");
          for (const forward of downstream) forward(message);
        }}
      }});
      port.onDisconnect.addListener(() => {{
        port = null;
        if (listening && alive()) setTimeout(() => {{ if (!port && alive()) open(); }}, 1000);
      }});
    }};
    const listen = () => {{
      listening = true;
      if (!port) open();
    }};
    const subscribe = (topic, handler) => {{
      const off = on(topic, handler);
      listen();
      return off;
    }};
    const post = (message) => {{
      if (!port) open();
      try {{ port.postMessage(message); }} catch (error) {{ port = null; open(); port.postMessage(message); }}
    }};
    const request = (topic, payload, source) => {{
      const id = nextId++;
      return new Promise((resolve, reject) => {{
        pending.set(id, {{ resolve, reject }});
        post({{ type: "request", id, topic: String(topic), payload: payload === undefined ? null : payload, source }});
      }});
    }};
    const api = Object.freeze({{
      pluginId: {plugin},
      send: (topic, payload) => post({{ type: "send", topic: String(topic), payload: payload === undefined ? null : payload, source: "content" }}),
      request: (topic, payload) => request(topic, payload, "content"),
      on: subscribe,
    }});
    core = {{ post, request, downstream, listen, relaying: false }};
    Object.defineProperty(globalThis, coreKey, {{ value: core }});
    globalThis.ardiaPluginBridge = api;
    globalThis.__ardiaPlugin = api;
  }}
  if (!relayMain || core.relaying) return;
  core.relaying = true;
  core.listen();
  core.downstream.add((message) => window.postMessage({{ [mark]: "down", topic: message.topic, payload: message.payload }}, "*"));
  window.addEventListener("message", (event) => {{
    const data = event.data;
    if (event.source !== window || !data || typeof data !== "object" || data[mark] !== "up") return;
    if (data.type === "send") {{
      core.post({{ type: "send", topic: String(data.topic), payload: data.payload === undefined ? null : data.payload, source: "main" }});
    }} else if (data.type === "request") {{
      core.request(data.topic, data.payload, "main").then(
        (payload) => window.postMessage({{ [mark]: "reply", id: data.id, ok: true, payload }}, "*"),
        (error) => window.postMessage({{ [mark]: "reply", id: data.id, ok: false, error: String((error && error.message) || error) }}, "*"),
      );
    }}
  }});
}})();
"#
    )
}

pub fn shim_files(plugin_id: &str, scope: &str) -> Vec<(String, String)> {
    vec![
        (CONTENT_FILE.to_owned(), content_js(plugin_id, scope, false)),
        (RELAY_FILE.to_owned(), content_js(plugin_id, scope, true)),
        (MAIN_FILE.to_owned(), main_js(plugin_id, scope)),
    ]
}

pub const MAIN_REGISTRY: &str = "__ardiaPluginMainBridges";

const ORIGIN_JS: &str = r#"const extensionOrigin = (stack, skipShim) => {
    for (const line of String(stack || "").split("\n")) {
      if (skipShim && line.includes("/__ardia/")) continue;
      const found = /[a-z][a-z0-9+.-]*-extension:\/\/[^\/\s:)]+/.exec(line);
      if (found) return found[0];
    }
    return "";
  };
  const trace = () => {
    let limit;
    try {
      limit = Error.stackTraceLimit;
      Error.stackTraceLimit = 64;
      return String(new Error().stack || "");
    } catch (error) {
      return "";
    } finally {
      try { Error.stackTraceLimit = limit; } catch (error) {}
    }
  };"#;

pub fn main_js(plugin_id: &str, scope: &str) -> String {
    let mark = mark(plugin_id, scope);
    let plugin = literal(&Value::String(plugin_id.to_owned()));
    let registry = literal(&Value::String(MAIN_REGISTRY.to_owned()));
    format!(
        r#"(() => {{
  const mark = {mark};
  {ORIGIN_JS}
  const registryKey = Symbol.for({registry});
  let registry = window[registryKey];
  if (!registry) {{
    registry = {{ byOrigin: new Map(), byMark: new Map(), order: [] }};
    Object.defineProperty(window, registryKey, {{ value: registry }});
    const pick = () => {{
      const origin = extensionOrigin(trace(), true);
      return (origin && registry.byOrigin.get(origin)) || registry.order[0];
    }};
    for (const name of ["__ardiaPlugin", "ardiaPluginBridge"]) {{
      try {{ Object.defineProperty(window, name, {{ get: pick, configurable: false }}); }} catch (error) {{}}
    }}
  }}
  const self = extensionOrigin(trace(), false);
  const known = registry.byMark.get(mark);
  if (known) {{
    if (self && !registry.byOrigin.has(self)) registry.byOrigin.set(self, known);
    return;
  }}
  {API}
  const pending = new Map();
  let nextId = 1;
  window.addEventListener("message", (event) => {{
    const data = event.data;
    if (event.source !== window || !data || typeof data !== "object") return;
    if (data[mark] === "down") deliver(data.topic, data.payload, "plugin");
    if (data[mark] === "reply") {{
      const waiting = pending.get(data.id);
      if (!waiting) return;
      pending.delete(data.id);
      if (data.ok) waiting.resolve(data.payload);
      else waiting.reject(new Error(data.error || "the plugin refused the request"));
    }}
  }});
  const api = Object.freeze({{
    pluginId: {plugin},
    send: (topic, payload) => window.postMessage({{ [mark]: "up", type: "send", topic: String(topic), payload }}, "*"),
    request: (topic, payload) => {{
      const id = nextId++;
      return new Promise((resolve, reject) => {{
        pending.set(id, {{ resolve, reject }});
        window.postMessage({{ [mark]: "up", type: "request", id, topic: String(topic), payload }}, "*");
      }});
    }},
    on,
  }});
  registry.byMark.set(mark, api);
  registry.order.push(api);
  if (self && !registry.byOrigin.has(self)) registry.byOrigin.set(self, api);
}})();
"#
    )
}

pub use super::bridge_resources::{exposes_shim, glob_matches};

fn prepend(entry: &mut Map<String, Value>, file: &str) {
    let mut js = vec![Value::String(file.to_owned())];
    js.extend(
        entry
            .get("js")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
    );
    entry.insert("js".into(), Value::Array(js));
}

pub fn patch_manifest(
    manifest: &mut Map<String, Value>,
    plugin_id: &str,
    scope: &str,
) -> Result<Vec<(String, String)>, String> {
    if manifest.get("manifest_version").and_then(Value::as_i64) != Some(3) {
        return Err("only Manifest V3 extensions can use the plugin bridge".into());
    }
    if exposes_shim(manifest) {
        return Err(format!(
            "web_accessible_resources must not expose {SHIM_DIR}/, which holds the bridge secret"
        ));
    }
    let background = manifest
        .get("background")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let module = background.get("type").and_then(Value::as_str) == Some("module");
    let original = background
        .get("service_worker")
        .and_then(Value::as_str)
        .map(|path| format!("/{}", path.trim_start_matches('/')));
    let imports: Vec<String> = std::iter::once(format!("/{BACKGROUND_FILE}"))
        .chain(original)
        .collect();
    let worker = if module {
        imports
            .iter()
            .map(|path| format!("import {};\n", literal(&Value::String(path.clone()))))
            .collect::<String>()
    } else {
        let listed: Vec<String> = imports
            .iter()
            .map(|path| literal(&Value::String(path.clone())))
            .collect();
        format!("importScripts({});\n", listed.join(", "))
    };
    let mut next_background = background;
    next_background.insert("service_worker".into(), Value::String(WORKER_FILE.into()));
    manifest.insert("background".into(), Value::Object(next_background));
    let mut added = Vec::new();
    if let Some(Value::Array(entries)) = manifest.get_mut("content_scripts") {
        for entry in entries.iter_mut().filter_map(Value::as_object_mut) {
            if entry.get("world").and_then(Value::as_str) == Some("MAIN") {
                prepend(entry, MAIN_FILE);
                let mut relay = Map::new();
                for key in [
                    "matches",
                    "exclude_matches",
                    "include_globs",
                    "exclude_globs",
                    "all_frames",
                    "match_about_blank",
                    "match_origin_as_fallback",
                ] {
                    if let Some(value) = entry.get(key) {
                        relay.insert(key.into(), value.clone());
                    }
                }
                relay.insert("js".into(), json!([RELAY_FILE]));
                relay.insert("run_at".into(), json!("document_start"));
                added.push(Value::Object(relay));
            } else {
                prepend(entry, CONTENT_FILE);
            }
        }
        entries.extend(added);
    }
    let mut files = vec![(WORKER_FILE.to_owned(), worker)];
    files.extend(shim_files(plugin_id, scope));
    Ok(files)
}

pub fn inject(dir: &Path, config: &BridgeConfig, scope: &str) -> Result<(), String> {
    let path = dir.join("manifest.json");
    let text = crate::plugins::folders::read_regular_capped(&path, MAX_MANIFEST_BYTES)
        .map_err(|_| "the extension has no readable manifest.json".to_owned())?;
    let mut manifest: Map<String, Value> = serde_json::from_str(&text)
        .map_err(|error| format!("manifest.json isn't valid JSON ({error})"))?;
    let mut files = patch_manifest(&mut manifest, &config.plugin_id, scope)?;
    files.push((BACKGROUND_FILE.to_owned(), background_js(config)));
    let shim = dir.join(SHIM_DIR);
    let _ = std::fs::remove_dir_all(&shim);
    std::fs::create_dir_all(&shim).map_err(|error| error.to_string())?;
    for (relative, body) in files {
        write_private(&dir.join(relative), body.as_bytes())?;
    }
    let patched =
        serde_json::to_vec_pretty(&Value::Object(manifest)).map_err(|error| error.to_string())?;
    super::staging::write_atomic(&path, &patched).map_err(|error| error.to_string())
}

pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    use std::io::Write as _;
    options
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|error| error.to_string())
}
