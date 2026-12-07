# Plugins v3: manifest 3 runtime

Manifest 3 plugins run on `ardia-shell` (one QuickJS VM per plugin on its own thread) beside the
legacy manifest 2 plugin host. Code: `crates/ardia-app/src/plugins/v3/`.

## Where plugins live

- `<data>/Plugins/<id>/plugin.json` (installed copies, `Manager::install_from`)
- `~/.config/ardia/plugins/<id>/plugin.json` (development folders, shared with manifest 2)

Discovery only takes folders whose `plugin.json` says `"manifest": 3`, and manifest 2 discovery
(`PluginFolders::list`) skips those folders, so one folder never loads twice. An installed copy wins
over a config folder with the same id. The id must equal the folder name.

## plugin.json

```json
{
  "manifest": 3,
  "id": "opencode-sidechat",
  "name": "OpenCode Side Chat",
  "version": "1.0.0",
  "description": "…",
  "main": "src/main.ts",
  "capabilities": {
    "process": ["opencode"],
    "fs": true,
    "net": ["api.example.com"],
    "tabs": true,
    "browser": true,
    "cdp": true,
    "secrets": true,
    "clipboard": true,
    "worker": true,
    "shortcuts": true,
    "chrome": true,
    "uiOverrides": true,
    "windowRoot": true,
    "tabViewport": true,
    "webview": ["https://*.example.com"],
    "privateWindows": true
  },
  "contributes": {
    "docks": [{ "id": "x.chat", "title": "Chat", "edge": "right", "view": "src/panel.tsx" }],
    "slots": [{ "slot": "sidebar.footer", "mode": "append", "view": "src/footer.tsx" }],
    "commands": [{ "id": "x.new", "title": "New Chat" }],
    "shortcuts": [{ "command": "x.new", "keys": "mod-alt-n" }]
  }
}
```

`process`, `fs` and `net` take `true` or a list of what they use (shown on the card); the rest are
`true`/`false`. `storage` and `theme` are always available. A plugin needs `main`, a dock or a slot.

## Access Disclosure Card and grants

Settings › Plugins › Plugin Access shows one card per manifest 3 plugin, grouped by blast radius
(Subprocesses, Filesystem, Network, CDP DevTools, Browser & Tabs, Chrome & Window Overrides,
WebView Origins, Secrets & Clipboard), with toggles: Enabled, Private Windows, Subprocesses,
UI Overrides, Replace the Whole Window, Show Tabs in Its Panels, Show Its Web Pages.

- Nothing runs until the user turns **Enabled** on. Approval records a hash of the plugin's id,
  name, description and declared capabilities; when a new version asks for more or renames itself,
  the plugin stays off until reviewed again, and a runtime already going stops as soon as Ardia
  rediscovers the changed, broken or deleted `plugin.json`. **Enabled** can always be turned off
  while a plugin runs, whatever its `plugin.json` now says.
- A toggle saves first, then brings the runtime in line with the latest saved grants one plugin
  change at a time, so a quick off and on never leaves an enabled plugin stopped. A grant that
  can't be saved is shown on the card and never kept; turning off still stops the plugin and says
  the change won't last past a restart.
- Subprocesses and UI Overrides start on with approval when declared. Window Root, Tab Viewport,
  WebView Origins and Private Windows need their own explicit grant, and only exist when declared.
- Grants live in `<data>/PluginsV3/grants.json`.

## Host modules

| Module | What it does |
| --- | --- |
| `ardia/process` | `spawn(command, args, { cwd, env, pty, cols, rows })`, `write`, `closeStdin`, `kill`, `resize`, `list`; events `output`, `exit`. Login `PATH`. Process groups + watchdog (macOS, Linux; plus `PR_SET_PDEATHSIG` on Linux), `KILL_ON_JOB_CLOSE` job objects (Windows). PTY on macOS and Linux. |
| `ardia/fs` | `readText`, `readBase64`, `writeText`, `writeBase64`, `stat`, `exists`, `readDir`, `mkdir`, `remove`, `rename`, `watch`/`unwatch` (event `changed`). Relative paths resolve inside the plugin's storage folder. |
| `ardia/net` | Streaming `fetch` (events `chunk`, `end`), `websocket` (events `message`, `close`), `connect` to TCP or Unix sockets (events `data`, `closed`), `send`, `close`. |
| `ardia/storage` | `get`, `set`, `remove`, `keys`, `clear` in `<data>/PluginStorage/<id>/kv.json` (4 MB). |
| `ardia/secrets` | `get`, `set`, `remove`, `keys` in the system keychain under `v3.<id>`, a name no manifest 2 plugin can take; in memory for hidden and scratch instances. |
| `ardia/clipboard` | `readText`, `writeText`; a private clipboard for hidden and scratch instances. |
| `ardia/worker` | `start(module)`, `post`, `terminate`; event `message`. Inside a worker: `ardia/worker/self` `post` and event `message`. |
| `ardia/tabs` | `active`, `list`, `open`, `activate`, `close`, `navigate`; events `activeChanged`, `opened`, `updated`, `closed`, diffed from each store commit. Private windows only with the Private Windows grant, which also lets the plugin's docks and shortcuts work there; without it a private window shows none of its panels and its shortcuts pass through. |
| `ardia/browser` | `call(method, params)` over an allow-list of control methods, `windows()`. `tabs.snapshot` and `tabs.waitSettled` read page contents, so they also need `cdp`, which the card discloses as page contents. |
| `ardia/cdp` | `attach(tabId)`, `send`, `detach`; events `event`, `detached`. Never private tabs, and never local files: sessions open with `localFiles: false`, and file-reaching methods (`DOM.setFileInputFiles`, download behavior, `FileSystem.*`, loading `file:` URLs) are refused. |
| `ardia/theme` | `current`, `isDark`; event `changed`. |
| `ardia/shortcuts` | `register(command, keys, { when })`, `unregister`; event `fired`. Chords must start with Cmd, Ctrl, Alt or a function key. |
| `ardia/chrome` | `registerSlot`, `registerDock`, `unregister`, `commands`, `notify`; event `command`. |

## Bundled extensions and page scripts

`contributes.extensions` and `capabilities.scripts` reach the plugin through a private loopback
bridge. Only the extension's background service worker, its extension pages and ISOLATED-world
content scripts get `ardiaPluginBridge` (`send`, `request`, `on`). MAIN-world scripts run in the
page's own JavaScript, so they get no bridge and no `window.postMessage` relay, on Chromium and
WebKit alike, the same way Chrome keeps `chrome.runtime` away from pages; a MAIN script that needs
the plugin hands work to an ISOLATED script of its own through the DOM.

## Lifecycle

`enable` spawns the runtime, loads `main`, then mounts docks, slots and shortcuts on the main thread.
`disable`, `reload`, `uninstall` and app exit close the plugin's teardown (processes, workers,
sockets, fetches, watches, CDP sessions, store subscriptions), release every slot, dock, keymap and
view it owns, and stop its VM. App exit gives every plugin 4 seconds in all, including one that is
still starting. Host events waiting for a plugin's VM hold at most 8 MiB; process and socket readers
wait for room instead of piling up. Work queued on a plugin's VM counts telemetry under the consent
in force when it was queued. Counts, timings and error kinds go to `ardia_telemetry::plugins_v3`
with no URLs, titles or free text.

## Plugin live folders

A manifest 3 plugin can contribute native live-folder types with `contributes.liveFolders`:

```json
{
  "liveFolders": [{
    "id": "deploys",
    "title": "Deploys",
    "icon": "deploys.svg",
    "intervalMs": 180000,
    "options": [{ "id": "production", "title": "Production Only", "default": false }]
  }]
}
```

A `main` entry handles refresh requests. Enabled types appear next to the built-in types in
New Live Folder. Each folder has independent boolean options in its menu; changing one refreshes
that folder. The plugin's existing network and secrets grants apply. No browser or tabs grant is
needed to supply its own folder. Private windows cannot create these folders.

```ts
import { refresh, respond } from "ardia/live-folders";

refresh.on(async ({ requestId, type, folder, options }) => {
  try {
    const items = await loadDeploys(options.production);
    respond(requestId, {
      sections: [{ id: "ready", title: "Ready", items }],
      completed: {}
    });
  } catch {
    respond(requestId, { error: "Couldn't load deployments. Try refreshing again." });
  }
});
```

`loadDeploys` is plugin code using `ardia/net` and, when needed, `ardia/secrets`.
Requests contain only this plugin's type id, folder id and option values. Reply once with
`respond(requestId, result)` within 30 seconds; it returns false for an expired request.
A failed or timed-out refresh keeps the previous items and shows a warning. Disabling or
removing the plugin keeps its folders and tabs, shows an enable-plugin warning, and stops
automatic refreshes. Re-enabling resumes them. Replies from stopped runtimes or older option
values cannot replace current content.

Results preserve section and item order. Each item needs `id`, `url` and `title`, and may include
`subtitle`, an HTTPS `icon`, millisecond `updatedAt`, and native `pr` metadata (checks, review,
mergeability and stack). The plugin owns fetching, filtering, sorting and grouping. Native folder
tab ownership, unread state, hide-until-refresh, stacked rows, pagination and completed items
remain Ardia's responsibility. To complete a previously listed item, omit it from sections and
include its id in `completed` with `"closed"`, `"merged"` or `"reviewed"`; an item merely omitted
is removed without entering the completed list. Item ids must remain stable across refreshes.

Limits: 16 types per plugin, 16 unique boolean options per type, refresh intervals from 30 seconds
to 24 hours (default 3 minutes), 32 unique sections, 600 unique current items and 600 completion
ids per response, 1 MB per response. Type, option and section ids follow plugin-id rules.
Titles are bounded to 128 bytes for types/options/sections and 1024 bytes for items; item ids are
at most 256 bytes, subtitles 2048 bytes. Item and check links follow the same safe web URL rules
as `ardia/tabs.open`; avatars and item icons require HTTPS. Manifest icons are SVG, PNG, JPEG or
WebP files inside the plugin folder, at most 64 KB, copied into the folder as data URLs.

The control socket's `live.list` includes `pluginTypes`; `live.create` accepts
`provider: "plugin-id:type-id"` and `live.update` accepts `pluginOptions`.
