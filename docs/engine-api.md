# Engine API: the one C ABI between Chromium and the GPUI app on Linux and Windows

The GPUI app (`crates/ardia-app`) drives Chromium through one C table, `ArdiaEngineApi`, on Linux and Windows.
The canonical header is [`crates/ardia-engine/include/ardia_engine_api.h`](../crates/ardia-engine/include/ardia_engine_api.h);
its Rust mirror is `crates/ardia-engine/src/engine_api.rs`. The header lives in the crate, not under `engine/`, so
changing it never moves an engine key; an engine copies it when it builds against a new version
(`scripts/windows/engine/src/ardia/win/public/EngineApi.h` on Windows, its Linux twin under `engine/ardiacore-linux`).

macOS keeps its own bridge (`crates/ardia-engine/src/macos/bridge.h`), but this API is shaped after it: the same
process model, the same JSON `op` payloads, the same event names. A command or event that exists on the Mac means
the same thing here.

Issue: #5076. Engine-side C++ for the new parts lands later, built against CI engines.

## Process model

Chromium owns the process and its UI-thread loop. The app is a library the engine loads and starts on that thread;
GPUI runs attached to Chromium's message pump instead of running its own loop (on the Mac:
`crates/ardia-app/src/boot.rs`, `mod chromium`, `attached_macos_application().run_embedded`).

| | Windows | Linux |
|---|---|---|
| App library | `ArdiaApp.dll` beside `Ardia.exe` | `libardia_app.so` beside `ardia` |
| Loaded by | `LoadLibraryExW` in `PostBrowserStart` (`scripts/windows/engine/src/ardia/win/main.cc`, `StartApp`) | `dlopen(RTLD_NOW \| RTLD_LOCAL)` at the same point (new) |
| Pump | `MessagePumpForUI`; Win32 messages reach the app through `ArdiaAppPreTranslateMessage` and GPUI's own windows | `MessagePumpGlib`/epoll; the app's fds join it through `watchFd` |
| App wakeups | `postTask` (or GPUI's own posted Win32 messages) | `postTask` and `watchFd` |
| Tab content | the engine's page window owned by and placed over the app's `HWND` | an X11 child window reparented into the app's toplevel, or a `wl_subsurface` of the app's `wl_surface` |

The engine never unloads the app library (`FreeLibrary`/`dlclose`): app threads may still be running when the
browser shuts down.

### App exports

| Symbol | Signature | When |
|---|---|---|
| `ArdiaAppAbiVersion` | `uint32_t (void)` | Before `ArdiaAppStart`. Returns the highest `ArdiaEngineApi` version the app reads (`ARDIA_APP_ABI_VERSION`, now 2). Missing means 1. An engine refuses an app below the lowest version it serves, with a clear message instead of a crash. |
| `ArdiaAppStart` | `int32_t (const ArdiaEngineApi *engine)` | Once, on the UI thread, after the browser's main parts started and before the loop runs its first task. Returns `ARDIA_APP_START_OK` (0) or an app-defined nonzero refusal. Returns promptly: it sets GPUI up attached and leaves; it never runs a nested loop. |
| `ArdiaAppStartFailureText` | `const char *(void)` | After a nonzero start. UTF-8 reason, owned by the app, valid until process exit. |
| `ArdiaAppStartFailure` | `const wchar_t *(void)` | Windows only, kept for v1 engines (`AppRefusal` in `main.cc`). |
| `ArdiaAppPreTranslateMessage` | `int32_t (const void *message)` | Windows only. Called with an `MSG *` before Chromium dispatches it; nonzero means the app consumed it. |
| `ArdiaAppStop` | `void (void)` | Once, on the UI thread, only after a start that returned 0. See [Shutdown](#shutdown). |

`crates/ardia-engine/src/engine_api.rs` has the matching `extern "C"` types (`ArdiaAppStartFn` and friends). When
`boot.rs` exports these (after #5074), it pins each one with `const _: ArdiaAppStartFn = ArdiaAppStart;` so the
signatures can't drift from the header.

## The table

```c
typedef struct ArdiaEngineApi {
  uint32_t version;                 /* v1 */
  uint32_t size;
  void (*setEventSink)(...);
  void (*hostCall)(...);
  void (*engineCall)(...);
  const char *(*testGateRefusal)(void);   /* v1 ends here: 40 bytes */
  int32_t (*postTask)(...);         /* v2 */
  uint64_t (*watchFd)(...);
  void (*unwatchFd)(...);
  const ArdiaEngineDisplay *(*display)(void);
  int32_t (*attachWindow)(...);
  void (*detachWindow)(...);
  void (*setQuestionHandler)(...);  /* v2 ends here: 96 bytes */
} ArdiaEngineApi;
```

(The header itself has no comments; the markers above are for this page only.)

| Field | Since | Thread | Contract |
|---|---|---|---|
| `setEventSink(sink, ctx)` | 1 | UI | Installs the one event sink; `NULL` removes it. After it returns the old sink is never called again. |
| `hostCall(verb, argsJson, windowHandle, reply, ctx)` | 1 | UI | Runs a [host verb](#host-verbs). `windowHandle` is the window the verb acts in (0 for none). `reply` may be `NULL` (fire and forget). |
| `engineCall(name, profileDir, argsJson, reply, ctx)` | 1 | UI | Runs an `ac_*` engine service for a profile (`""` is the default). Same reply rules. |
| `testGateRefusal()` | 1 | UI | Test builds: why this instance refuses to run, or `NULL`/`""`. |
| `postTask(delayMicroseconds, task, ctx)` | 2 | **any** | Runs `task(ctx)` once on the UI thread after at least the delay. Returns `ARDIA_ENGINE_OK` or `ARDIA_ENGINE_ERROR_STOPPING` (then the task never runs and `ctx` stays the caller's). The only function callable off the UI thread, and safe to call until process exit. |
| `watchFd(fd, interest, ready, ctx)` | 2 | UI | Linux. Watches `fd` for `ARDIA_ENGINE_FD_READABLE`/`WRITABLE`, level-triggered, until unwatched; `ready(ctx, fd, ready)` runs on the UI thread with the conditions that hold. Returns a nonzero watch id, or 0 if refused. `NULL` on Windows. |
| `unwatchFd(watch)` | 2 | UI | After it returns, that watch's `ready` never runs again, even when called from inside it. Unknown ids are ignored. |
| `display()` | 2 | UI | The engine's display connection, valid until `ArdiaAppStop` returns. `NULL` on Windows. |
| `attachWindow(surface)` | 2 | UI | Registers an app toplevel the engine may host tab content in. Idempotent for the same `windowHandle`. Returns `ARDIA_ENGINE_OK` or an error code. |
| `detachWindow(windowHandle)` | 2 | UI | The engine hides that window's tab content and stops using the native window before it returns; tabs stay open. The app detaches before it destroys the window. |
| `setQuestionHandler(ask, ctx)` | 2 | UI | Installs the one [question](#questions) handler; `NULL` removes it. |

### Display and window surfaces

```c
typedef struct ArdiaEngineDisplay { uint32_t size; uint32_t kind; const char *name; void *nativeDisplay; } ArdiaEngineDisplay;
typedef struct ArdiaEngineWindowSurface { uint32_t size; uint32_t kind; uint64_t windowHandle; void *nativeDisplay; void *nativeSurface; } ArdiaEngineWindowSurface;
```

| `kind` | `display()` | `windowHandle` | `nativeDisplay` | `nativeSurface` |
|---|---|---|---|---|
| `ARDIA_ENGINE_SURFACE_WIN32` (1) | `NULL` | the `HWND` | `NULL` | `NULL` |
| `ARDIA_ENGINE_SURFACE_X11` (2) | `name` is the X display the engine uses; `nativeDisplay` is `NULL` | the toplevel's XID | `NULL` | `NULL` |
| `ARDIA_ENGINE_SURFACE_WAYLAND` (3) | `name` is the socket name; `nativeDisplay` is the engine's `wl_display *` | the `wl_surface *` as an integer | the engine's `wl_display *` | the `wl_surface *` |

- **X11:** separate connections are fine; the engine reparents its page window into the app's XID. The app opens
  its own connection to `name`.
- **Wayland:** a subsurface must live on the same connection as its parent, so the app builds its surfaces on the
  engine's `wl_display` (`wayland-client`'s `Backend::from_foreign_display`) with its own event queue, and reads that
  queue through `watchFd` on the display fd with `wl_display_prepare_read_queue`/`read_events`. An attach whose
  `nativeDisplay` is not the engine's returns `ARDIA_ENGINE_ERROR_BAD_ARGUMENT`.
- **Windows:** v1 engines take the `HWND` straight from `hostCall`'s `windowHandle`; `attachWindow` is optional there,
  but a v2 engine uses it to unhook its parent subclass before the window dies.

`windowHandle` is also the value every `hostCall` passes for that window, so one number names a window across the
whole API.

Every struct starts with `uint32_t size`; a reader reads only the fields its `size` covers.

## Versioning

- `version` is the newest revision the engine fills; `size` is `sizeof(ArdiaEngineApi)` as the engine compiled it.
- The app accepts any `version >= ARDIA_ENGINE_API_MIN_VERSION` (1) with `size >= ARDIA_ENGINE_API_V1_SIZE` (40), and
  reads each later field only when `size` covers it whole; an uncovered field is treated as `NULL`
  (`ArdiaEngineApi::read`). A v1 Windows engine keeps working with a v2 app; a v3 engine works with this app.
- New fields are only ever appended. A field is never removed, reordered or retyped, and the v1 prefix is
  byte-identical to `apps/browser/windows/Ardia/EngineApi.h`.
- A change that can't be made by appending (a new meaning for an existing field) doesn't bump `version`: it gets a
  new entry symbol (`ArdiaAppStart3`), so an old app and a new engine never misread each other.
- New behaviour should be a new [host verb](#host-verbs) or `op`, not a new field. Adding a verb needs no ABI change.
  Fields are for things JSON can't carry: pointers, file descriptors, calls from other threads, synchronous answers.
- `engine_api.rs` has tests that parse the header and fail when a struct's field names, order, offsets or sizes, or a
  `#define`, differ from the Rust mirror (`cargo test -p ardia-engine engine_api`), plus pinned 64-bit offsets.

## Threading and reentrancy

- **UI thread only.** Every function except `postTask` is called on the thread that ran `ArdiaAppStart`. The engine
  calls every app callback (replies, events, questions, tasks, fd readiness, `ArdiaAppPreTranslateMessage`) on that
  thread. A call from another thread is a contract break; an engine that notices replies
  `{"error":"wrong thread"}` on the calling thread without touching browser state, and the Rust side refuses with
  `EngineError::WrongThread` before calling.
- **Exactly one reply.** Every `hostCall` and `engineCall` with a non-`NULL` `reply` gets exactly one reply, on the UI
  thread, unless `ArdiaAppStop` returns first; then it gets none. The reply may come synchronously, inside the call
  (most Windows verbs do), or later. The JSON pointer is valid only during the reply call.
- **Replies, tasks and fd callbacks may re-enter.** From them the app may call anything in the table, including a
  new `hostCall` (opening a tab replies, then the app shows it). The engine invokes a reply only where re-entering is
  safe: at the end of its own work, holding no lock and in the middle of no iteration.
- **Events and questions may not.** The event sink and the question handler run in the middle of engine work (an
  observer, a key handler). From them the app makes no call into the table except `postTask`; it queues the work.
  An engine may emit events from inside a `hostCall`, before that call's reply.
- **Every string is UTF-8 JSON, NUL-terminated, owned by the caller** and valid only for the call; the receiver copies
  what it keeps. Nothing allocated on one side is freed on the other.

## Shutdown

1. Quit starts (the `app.quit` verb, the last window closing, the OS ending the session). The engine emits the
   `bridge` event `willShutDown` and, if the app asked (`askBeforeTerminating`), the `holdsTerminate` question.
2. The engine marks itself stopping: from here `postTask` returns `ARDIA_ENGINE_ERROR_STOPPING` and new watches are
   refused.
3. The engine calls `ArdiaAppStop` on the UI thread while profiles, browsers and web contents are still alive.
   Inside it the app may still call the table; replies that come synchronously still arrive.
4. When `ArdiaAppStop` returns, the engine never calls into the app again: no replies, events, questions, tasks or
   fd callbacks. Sink and question handler count as removed, pending tasks and watches are dropped without a call.
   Contexts the app gave for them stay the app's (the app keeps its own registry, as `abi::HOST_REPLIES` already
   does, and may leak them at exit).
5. If `ArdiaAppStart` returned nonzero, the engine treats the app as already stopped: no `ArdiaAppStop`, no further
   calls, and it shows `ArdiaAppStartFailureText` (or the Windows `ArdiaAppStartFailure`).

## Failures

- A reply is a JSON object. Success is any object without `error`; failure is `{"error": "<message>"}`.
- An unknown verb, `tab.call` method or `op` replies `{"error":"unsupported"}`. v1 Windows engines say
  `"unknown verb"` and `"unknown method"`; Rust maps all three to `EngineError::Unsupported`
  (`engine_api::host_reply_error`), so the app falls back the same way it does when a Mac feature is missing.
- An unknown `engineCall` name replies `{"error":"unknown call"}`, which Rust maps to `EngineError::MissingService`.
- Arguments that don't parse reply `{"error":"bad arguments"}`; a tab key the engine doesn't know replies
  `{"error":"no such tab"}`.
- Table functions that return a status use `ARDIA_ENGINE_OK` (0), `..._UNSUPPORTED` (1), `..._BAD_ARGUMENT` (2),
  `..._WRONG_THREAD` (3), `..._STOPPING` (4).
- Nothing crosses the boundary as an exception or a panic: the engine catches its own, and the Rust side wraps every
  callback in `catch_unwind`.

## Names on the wire

| Thing | Desktop wire form | Mac bridge form |
|---|---|---|
| Tab | `key`: a string the app mints (`t1`, `t2`, … never reused in a run) | `tab`: `EngineTabId` number |
| Window | `hostCall`'s `windowHandle`; inside JSON, `windowHandle` as a decimal string | `window`: `EngineWindowId` number |
| Profile | `profile`: the directory name (`""` is the default; private sessions as `profiles.cc` names them) | `profile`: `EngineProfileId` number |
| Tab offered by the engine | `adopt`: the engine's offer id | `tab` of an engine-created tab |
| Chromium tab id | `tab`: int32 in replies (`tab.create`, `tabs.list`) | `tabId` in `TabInfo` |

64-bit values never travel as JSON numbers: Chromium's `base::JSONReader` holds integers only up to 32 bits, so
handles and other 64-bit ids are decimal strings. The Rust side rewrites `EngineTabId`, `EngineWindowId` and
`EngineProfileId` fields in an `op` payload to these forms before sending, and back when decoding events.

## Host verbs

Status: **Win** exists in the shipping Windows engine (`host.cc` `Host::Call`, `tab_calls.cc` `kMethods`);
**new** is defined here for the engine milestone. A Linux engine serves the same set.

### Existing verbs (v1)

| Verb | Args | Reply | Serves | Mac equivalent | Status |
|---|---|---|---|---|---|
| `tab.create` | `{key, url?, profile?, background?}` or `{key, adopt}`; window = parent | `{tab}` | `open_tab`, `adopt_tab`, `adopt_offer` | `window_call {op:"openTab"}` / `{op:"adoptTab"}` | Win |
| `tab.show` | `{key, visible, x?, y?, width?, height?, unit?}`; frame in the window's DIPs unless `unit:"px"` | `{ok}` | `show_tab`, `NoteShown`, `ActivateTab`, `PlaceTab` | the tab's view is placed by the app on the Mac | Win |
| `tab.close` | `{key}` | `{ok}` | `Close`, `CloseNow`, `WindowCommand::Close` | `tab_call {op:"close"}` | Win |
| `tab.discard` | `{adopt}` | `{ok}` | `refuse_offer`, a failed adopt | refusing a `windowCreatedByEngine` tab | Win |
| `tab.offerHeard` | `{adopt}` | `{ok}` | marks an offer as seen so the engine doesn't fall back | none | Win |
| `tab.hitTest` | `{key, x, y}` | `{hit, appHit}` | app drag regions over page content | `ardia_bridge_tab_at` | Win |
| `tab.links` | `{key}` | `{scriptFrames, reports?}` | link-peek tests | none | Win |
| `tab.call` | `{key, method, ...}` | per method | see below | `tab_call {op}` | Win |
| `tabs.list` | `{}` | `{tabs:[{key, tab, url, title, loading, discarded, visible, session, shown}]}` | tests, recovery | `tabsForProfile` | Win |
| `keyboard.page` | `{}` | `{ok, key}` | which page has the keyboard | first responder on the Mac | Win |
| `keyboard.forget` | `{}`; window = the window | `{ok}` | drops a window's keyboard wish | none | Win |
| `host.info` | `{}` | `{chromium, userDataDir, privateSessions, pageWindows, popupBrowsers, offers, testInstance, keyboardPage, keyboardMayMove, keyboardWanted}`; v2 adds `chromiumVersion` and `keepAlive` | `query(ChromiumVersion \| KeepAliveState)` | `engine_call` `EngineQuery` | Win (v2 fields new) |
| `renderer.efficiency` | `{key}` | `{ok, renderer}` | renderer telemetry | `tab_call` | Win |
| `renderer.efficiencyCounts` | `{}` | `{ok, counts}` | renderer telemetry | `engine_call` | Win |
| `autoplay.everywhere` | `{enabled}` | `{ok}` | autoplay setting | `profile_call` | Win |
| `peek.config` | `{peek?, split?, otherSitePages?}` | the config | link peek | `engine_call` | Win |
| `profile.release` | `{profile}` | `{ok}` | `ProfileCommand::Release` | `profile_call {op:"release"}` | Win |
| `app.quit` | `{}` | `{ok}` then quits | `quit` | `engine_call {op:"quit"}` | Win |

`tab.call` methods (`{key, method, ...}`):

| Method | Args | Reply | Serves | Status |
|---|---|---|---|---|
| `loadUrl` | `url, userInitiated` | `{ok}` | `TabCommand::LoadUrl` | Win |
| `goBack` / `goForward` / `goToOffset` | `offset` | `{ok}` | `GoBack`, `GoForward`, `GoToOffset` | Win |
| `reload` / `forceReload` / `stopLoading` | | `{ok}` | `Reload`, `ReloadIgnoringCache`, `Stop` | Win |
| `setMuted` | `muted` | `{ok}` | `SetMuted` | Win |
| `focus` | `follow?` | `{ok}` | `Focus` | Win |
| `find` / `stopFinding` | `text, forward` | `{ok}` | `Find`, `StopFinding` | Win |
| `zoomStep` | `direction` | `{ok}` | `ZoomStep` | Win |
| `executeJavaScript` | `code` | `{ok}` | `ExecuteJavaScript` (main frame) | Win |
| `evaluate` | `code` | `{json}` | `evaluate_js` | Win |
| `navigationEntries` | | `{entries}` | `navigation_entries` | Win |
| `getSecurityInfo` | | `SecurityInfo` | `security_info` | Win |
| `showDevTools` | `panel?` | `{ok}` | `ShowDevTools`, `ShowDevToolsPanel` | Win |
| `openBlockedPopup` | `id, always` | `{ok}` | `OpenBlockedPopup` | Win |
| `discard` | `unload` | `{outcome}` | `TabAction::Discard`, `UnloadKeepingHistory` | Win |
| `sleepIfHidden` | `seconds` | `{keptBy}` | `sleep_if_hidden` | Win |
| `setFrozen` | `frozen` | `{ok}` | `SetFrozen` | Win |
| `resolveUnresponsive` | `terminate` | `{ok}` | `ResolveUnresponsive` | Win |
| `print`, `runPageCommand`, `mediaCommand`, `clearSiteData`, `pageCookies`, `externalAppAlive`, `externalAppForget` | per method | per method | page menu, media keys, site settings, external apps | Win |
| `insertText`, `clickForTest`, `touchForTest`, `reattachLinksForTest`, `mediaSessionActionForTest`, `testClient`, `discardEligibilityForTest`, `moveWindowForTest` | | | tests only | Win |

### New verbs (v2): the Mac's scoped `op` calls

The Mac bridge has four JSON entry points, `ardia_bridge_engine_call`, `_profile_call`, `_window_call` and
`_tab_call`, each taking `{"op": ..., ...}`, and `commands.rs` already serializes `GlobalCommand`, `EngineQuery`,
`ProfileCommand`, `WindowCommand`, `TabCommand` and `TabAction` to exactly that shape
(`#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]`). v2 adds four verbs that carry the
same payloads, so one set of op names serves all three platforms and a new command needs no new verb:

| Verb | Args | Mac entry point |
|---|---|---|
| `engine.op` | `{op, ...}` | `ardia_bridge_engine_call` / `_engine_async` |
| `profile.op` | `{profile, op, ...}` | `ardia_bridge_profile_call` / `_profile_async` |
| `window.op` | `{op, ...}`; window = `windowHandle` | `ardia_bridge_window_call` |
| `tab.op` | `{key, op, ...}` | `ardia_bridge_tab_call` / `_tab_async` |

The reply is the Mac reply's payload object (`{"tab": ...}`, `{"started": true}`, …), or `{"error": ...}`. Ids inside
follow [Names on the wire](#names-on-the-wire). A v2 engine serves `tab.call` as well; the app keeps `tab.call` for
the methods v1 engines have and uses `tab.op` for everything else once `version >= 2`.

| Op | Verb | Payload (beyond `op`) | Reply | Serves |
|---|---|---|---|---|
| every `EngineQuery` (`chromiumVersion`, `keepAliveState`, `pictureInPictureCloses`, `videoUpscalingState`, `desktopCaptureAudio`, `pagesPickDisplayMedia`, `isTracing`, `testExternalLaunches`, `testChooserEvents`) | `engine.op` | none | the value | `query` |
| every `GlobalCommand` (`resolvePermission`, `resolveExtensionInstall`, `resolveExternalApp`, `selectDevice`, `deviceChooserAction`, `startCasting`, `stopCasting`, `closeCastDialog`, `terminateCastRoute`, `allowDesktopCapture`, `setPagesPickDisplayMedia`, `setAutoPictureInPicture`, `setVideoUpscaling`, `setVideoUpscalingTestConditions`, `reservedShortcutsChanged`, `resolveCloseWithDownloads`, `askBeforeTerminating`, `answerTerminate`) | `engine.op` | the command's fields (`tab` as a key) | `{ok}` | `global` and its 13 `resolve_*`/cast/capture/terminate wrappers |
| `setPageScript` | `engine.op` | `script` (string or null) | `{ok}` | `set_page_script` |
| `beginTracing` / `endTracing` | `engine.op` | `keep` | `{started}` / `{path}` | `begin_tracing`, `end_tracing` |
| `holdTabsForCli` | `engine.op` | `holds` | `CliHoldsKept` | `hold_tabs_for_cli` |
| every `ProfileCommand` (`release`, `setFlag`, `unloadComponentExtension`, `warmSpareRenderer`, `holdNavigationsUntilRulesetsOf`, `releaseNavigationHold`, `releaseNavigationHoldReady`, `watchCastRoutes`) | `profile.op` | the command's fields | `{ok}` | `profile_command` |
| `offTheRecord` | `profile.op` | none | `{profile}` (the private profile's name) | `off_the_record_profile` |
| `delete` | `profile.op` | none | `{deleted}` | `delete_profile` |
| `info` | `profile.op` | none | `ProfileInfo` | `profile_info` |
| `loadComponentExtension` | `profile.op` | `path` | `{id}` or null | `load_component_extension` |
| `sleepIdleProfile` | `profile.op` | `tabs` (keys) | reason or null | `sleep_idle_profile` |
| `unloadIdleProfile` | `profile.op` | none | outcome string | `unload_idle_profile` |
| `fetchIcon` | `profile.op` | `url, maxBytes` | `{bytes}` with base64 `data` | `fetch_icon` |
| `clearBrowsingData` | `profile.op` | `types, sinceMs` | `{ok}` | `clear_browsing_data` |
| every `WindowCommand` (`activateTab`, `placeTab`, `setActiveProfile`, `prepareProfile`, `showInactive`, `setActedFullScreen`, `setInternal`, `setAutomation`, `close`) | `window.op` | the command's fields (`tab` as a key, `profile` as a name) | `{ok}` | `window_command` (the parts `tab.show`/`tab.close` don't cover) |
| `openExtensionView` | `window.op` | `url, profile, kind, key` | `{tab}` | `open_extension_view` |
| `restoreTab` | `window.op` | `state, profile, foreground, key` | `{tab}` | `restore_tab` |
| `duplicateTab` | `window.op` | `source` (key), `profile, foreground, key` | `{tab}` | `duplicate_tab` |
| `chromeWindowId` | `window.op` | `profile` | `{id}` | `chrome_window_id` |
| `executeChromeCommand` | `window.op` | `command, profile` | `{ok}` | `execute_chrome_command` |
| every `TabCommand` not in `tab.call` (`setZoom`, `loadIfNeeded`, `closeDevTools`, `callPage`, `callFrame`, `grantUserActivation`, `deliverHeldPageMessages`, `exitPictureInPicture`, `exitFullscreen`, `exitExclusiveAccess`, `resolvePasswordPrompt`, `resolveAutofillPrompt`, `setPageBackgroundColor`, `setPageColor`, `setContentsBackgroundColor`, `noteInShownSlot`, `setTemporary`, `setTemporarySource`, `executeJavaScript` with `frame`) | `tab.op` | the command's fields | `{ok}` | `tab_command` |
| every `TabAction` (`discard`, `unloadKeepingHistory`, `showCastDialog`, `showAutofillSuggestions`, `stopCapture`, `hasLiveFrame`, `executeChromeCommand`, `shareThisTabInsteadFor`, `openPopupWindow`) | `tab.op` | the action's fields (`capturer`/`opener` as keys, `home` as a `windowHandle` string) | `true`/`false` | `tab_action` |
| `info` | `tab.op` | none | `TabInfo` | `tab_info` (the app keeps its own copy from events; this re-syncs) |
| `passwordPrompt` / `autofillPrompt` | `tab.op` | none | the prompt or null | `password_prompt`, `autofill_prompt` |
| `sleepIfUnused` / `wakeIfSleeping` | `tab.op` | `seconds` / none | `{keptBy}` / bool | `sleep_if_unused`, `wake_if_sleeping` |
| `executeExtensionAction` | `tab.op` | `extensionId` | outcome string | `execute_extension_action` |
| `actionStates` | `tab.op` | `ids` | `ExtensionActionState[]` | `extension_action_states` |
| `sidePanelUrl` | `tab.op` | `extensionId` | URL or null | `side_panel_url` |
| `askBeforeLeaving` | `tab.op` | none | `{leave}` | `ask_before_leaving` |
| `enterPip` | `tab.op` | `clickTime` | `PipEntry` | `enter_pip` |
| `coverPage` / `uncoverPage` | `tab.op` | `keepShape` / `cover, fade` | `{covered, cover}` / `{ok}` | `cover_page`, `uncover_page` |
| `devToolsCall` | `tab.op` | `method, params, timeoutSeconds` | `{result}` | `devtools_call` |
| `devToolsLayout` | `tab.op` | `width, height` | `DevToolsLayout` | `devtools_layout` |
| `nativeView` | `tab.op` | `which` (0 page, 1 devtools) | `{handle}` as a decimal string, or null | `native_view_handle`, `devtools_view_handle` |

The password a user types for `resolvePasswordPrompt` goes through `engineCall`'s secret path, never through a host
verb, as `ardia_bridge_tab_password` keeps it off the JSON bridge on the Mac.

### Coverage

`BrowserEngine` (`crates/ardia-engine/src/lib.rs`) has 122 methods. 62 of them are engine-facing primitives (the 51
without a default body, plus 11 defaulted ones an engine overrides: tracing, CLI holds, sleep/wake, cover/uncover,
the DevTools layout, secret services, the file chooser and the terminate hook). The rest are provided wrappers over
`global`, `tab_command`, `window_command` and `profile_command`, which follow whatever their primitive does.

| Of the 62 primitives | Count | Methods |
|---|---|---|
| Served by v1 verbs or app state today | 25 (5 only in part) | `run_with_args`, `is_started`, `quit`, `query` (part), `default_profile`, `load_profile`, `profile_info`, `profile_command` (part), `window_info`, `native_window_handle`, `window_host_view`, `window_command` (part), `open_tab`, `adopt_tab`, `can_adopt_tab`, `tabs_for_profile`, `tab_info`, `navigation_entries`, `security_info`, `tab_command` (part), `tab_action` (part), `sleep_if_hidden`, `evaluate_js`, `call_service`, `call_service_secret` |
| Served by the new `op` verbs | 32, and they complete the 5 partial ones | `set_page_script`, `global`, `begin_tracing`, `end_tracing`, `hold_tabs_for_cli`, `off_the_record_profile`, `delete_profile`, `load_component_extension`, `sleep_idle_profile`, `unload_idle_profile`, `fetch_icon`, `clear_browsing_data`, `open_extension_view`, `restore_tab`, `duplicate_tab`, `chrome_window_id`, `execute_chrome_command`, `native_view_handle`, `devtools_view_handle`, `password_prompt`, `autofill_prompt`, `sleep_if_unused`, `wake_if_sleeping`, `execute_extension_action`, `extension_action_states`, `side_panel_url`, `ask_before_leaving`, `enter_pip`, `cover_page`, `uncover_page`, `devtools_call`, `devtools_layout` |
| App-side, no verb | 2 | `create_window` (the app makes a GPUI window and calls `attachWindow`), `choose_files_to_open` (GPUI's platform dialog) |
| Mac only for now | 3 | `page_view` and `set_scroll_observer` (both name an `NSView`; see [Open questions](#open-questions)), `ask_before_terminating`'s AppKit hook (desktop uses the `askBeforeTerminating` op and the `holdsTerminate` question) |

## Events

`setEventSink`'s sink gets `(topic, json)`. Topics:

| Topic | Payload | Decoded by | Status |
|---|---|---|---|
| `tab` | `{key, name, data}` | `DesktopShared::deliver_tab` (tab state the app tracks itself) | Win |
| `tab.opened` | `{adopt, url, foreground, window, profile, opener, popup?, parent, fromClick, point?}` | `deliver_offer` → `EngineEvent::TabOffered` | Win |
| `engine` | `{topic, payload}`: an `ac_*` service event, `profile` as a directory name | `abi::decode_service_event` (downloads, `ServiceEvent`) | Win |
| `relaunch` | `{urls}` | `ServiceEvent` (`relaunch`) → the app opens them | Win |
| `bridge` | a Mac bridge event: `{event, ...}` with `key`, `windowHandle` and `profile` in desktop form | `deliver_bridge` → `bridge_event::decode_bridge_value`, the Mac's own decoder | new (Rust side done) |

### Why a `bridge` topic

The Mac decoder (`decode_bridge_event`, now `crates/ardia-engine/src/bridge_event.rs`, shared by every platform)
already knows ~60 event names and their payloads, with tests. Mapping each to a new desktop name would make a second
vocabulary that drifts from the first. So a desktop engine sends those events with their Mac names and fields, and
only the ids change form: `DesktopShared::deliver_bridge` rewrites `key` → `tab`, `windowHandle` → `window` and
`profile` (name) → `profile` (id) from its own maps, then calls the shared decoder. An event naming a tab or window
the app doesn't know is dropped. Each event goes on exactly one topic: the tab-state names the app derives from the
`tab` topic (`TAB_TOPIC_EVENTS`: `title`, `url`, `loading`, `progress`, `navigationState`, `committed`, `themeColor`,
`zoom`, `audio`, `favicon`, `statusText`, `findMatches`, `failLoad`, `rendererGone`, `security`, `focus`,
`discarded`, `becameDownload`, `popupBlocked`, `unresponsive`, `responsive`, `fullscreen`, and the app-driven
`tabInserted`, `tabRemoved`, `tabActivated`, `willClose`) are dropped on `bridge`, so tab state has one source.

### `tab` topic names

| `name` | `data` | `EngineEvent` |
|---|---|---|
| `navigation` | `url, title, isLoading, canGoBack, canGoForward, committedUrl, committedOrigin?, documentCount?, themeColor?, httpStatus?` | `UrlChanged`, `TitleChanged`, `LoadingChanged`, `NavigationStateChanged`, `DocumentCommitted`, `ThemeColorChanged` (as each changes) |
| `progress` | `progress` | `ProgressChanged` |
| `favicon` | `url` | `FaviconChanged` |
| `status` | `text` | `StatusText` |
| `zoom` | `zoom, pinchScale?` | `ZoomChanged` |
| `find` | `count, active, final` | `FindMatches` |
| `crashed` | `status, code` | `RendererGone` |
| `loadError` | `url, code, text` | `LoadFailed` |
| `fullscreen` | `fullscreen` | `FullscreenChanged` |
| `discarded` / `ready` | `reason?` | `DiscardedChanged` |
| `downloadNavigation` | `url` | `NavigationBecameDownload` |
| `popupBlocked` | `id, url, origin` | `PopupBlocked` |
| `security` | | `SecurityChanged` |
| `media` | `audible, muted?` | `AudioChanged` |
| `unresponsive` / `responsive` | | `Unresponsive` / `Responsive` |
| `focus` | | `FocusGained` |
| `windowClose` | | `TabWillClose`, `TabRemoved` |
| anything else (`autoplayBlocked`, `command`, `externalApp`, `openWindow`, `pagePress`, …) | | `ServiceEvent { topic: "tab.<name>" }` |

### `bridge` topic names

Everything `decode_bridge_value` decodes except `TAB_TOPIC_EVENTS` and the Mac-only scroll pair, each needing a v2
engine:

| Group | Names | `EngineEvent` |
|---|---|---|
| Lifecycle | `started`, `willShutDown`, `quitCancelled` | `Started`, `WillShutDown`, `QuitCancelled` |
| Permissions | `permissionRequest`, `permissionDismissed`, `mediaAccess` | `PermissionRequested`, `PermissionDismissed`, `MediaAccessChanged` |
| Extensions | `extensionSidePanel`, `extensionActionPopup`, `extensionActionShortcut`, `extensionInstallPrompt`, `extensionInstallFailed` | the same names in `EngineEvent` |
| Devices and cast | `deviceChooser`, `castDialog`, `castRoutes` | `DeviceChooser`, `CastDialog`, `CastRoutes` |
| Prompts | `passwordPrompt`, `autofillPrompt`, `autofillSuggestions`, `externalApp`, `confirmCloseWithDownloads` | `PasswordPrompt…`, `AutofillPrompt…`, `AutofillSuggestionsShown`, `ExternalAppRequest`, `ConfirmCloseWithDownloads` |
| Windows | `windowCreatedByEngine`, `showRequested`, `closeCancelled`, `canTakeTabs`, `windowClosed`, `devToolsChanged` | `WindowCreatedByEngine`, `ShowRequested`, `WindowCloseCancelled`, `WindowCanTakeTabs`, `WindowClosed`, `DevToolsChanged` |
| Picture in picture | `pip`, `pipActivity` | `PipChanged`, `PipActivity` |
| Page | `pageMessage`, `appUrl`, `preferredSize`, `activation`, `blockedRequests` | `PageMessage`, `AppUrlRequested`, `PreferredSizeChanged`, `ActivationRequested`, `RequestsBlocked` |
| Context menu | `contextMenuCommand`, `contextMenuShown`, `shareFromContextMenu` | the same names |
| App | `openUrls`, `continueActivity`, `reopen`, `menuCommand` | `OpenUrls`, `ContinuedActivity`, `DockReopen`, `MenuCommand` |

## Questions

Some engine decisions need the app's answer before the engine can go on (a key the page is about to get, whether a
window may close). The Mac asks through `ArdiaBridgeHost.decide`/`answer`/`new_window`; v2 has one handler:

```c
typedef void (*ArdiaEngineAsk)(void *context, const char *questionJson, ArdiaEngineReply answer, void *answerContext);
```

The engine calls `ask` on the UI thread with `{"question": <name>, ...}` (ids in desktop form). The app calls
`answer(answerContext, json)` at most once **before `ask` returns**; the `answer` pointer is dead after that. No
answer, or no handler, means the engine's default (the Mac's `-1`/`null`). The answer is the JSON value the Mac's
`HostPolicy` returns: `true`/`false` for the yes/no questions, an object for the rest.

| Question | Answer | `HostPolicy` method |
|---|---|---|
| `listening` | bool | whether anyone subscribes |
| `reservedKey`, `reservedKeyEvent` | bool | `is_reserved_key` |
| `preHandleKey`, `handleKey` | bool | `pre_handle_key`, `handle_key` (the Linux and Windows path for app shortcuts while a page has focus) |
| `windowShouldClose` | bool | `window_should_close` |
| `extensionActionPopup`, `extensionActionShortcut` | bool | `takes_extension_popup`, `takes_extension_shortcut` |
| `holdsTerminate` | bool | `holds_terminate` |
| `validateMenuItem` | bool | `menu_item_enabled` |
| `newWindow` | `{"window": "<windowHandle>"}`, `{"create": true}` or `{"refuse": true}` | `new_browser_window` |
| `armedFilePanel` | the panel answer | `armed_file_panel` |
| `contextMenuItems`, `runContextMenu` | the items / the choice | `context_menu_items`, `run_context_menu` |

## What changed in Rust with this doc

- `engine_api.rs`: the v2 `ArdiaEngineApi`, `ArdiaEngineDisplay`, `ArdiaEngineWindowSurface`, the callback and app
  entry types, `ArdiaEngineApi::read` (size-gated copy: never reads past `size`, never half a field), the
  header-parsing layout tests, and `host_reply_error`.
- `desktop.rs`: `ApiTransport` reads the table through `ArdiaEngineApi::read`, so v1 and v2 engines both load and a
  newer engine is accepted; host replies of `unsupported` map to `EngineError::Unsupported`; the `bridge` topic is
  decoded; `host.info`'s `chromium` field answers `query(ChromiumVersion)` (it read only `chromiumVersion`, which no
  engine sends).
- `bridge_event.rs`: the Mac decoder moved out of `macos/` unchanged, with `decode_bridge_value` and
  `TAB_TOPIC_EVENTS` added.

Not yet: the `op` verbs in `DesktopEngine` (they follow the engine work), the app exports in `boot.rs` (after #5074),
and removing `loader.rs`'s `ardia_engine_api` lookup, which looks for an engine table no engine exports. With the app
loaded by the engine, the app never looks for the engine; `boot.rs` drops `standalone_engine` for the app-entry path.

## Open questions

- **Scroll events.** The Mac's `scrollAck`/`overscroll` events and `page_view` name an `NSView` token
  (`ViewToken`), which desktop tabs don't have. Giving `EngineEvent::PageScroll` and `PageOverscroll` an optional
  tab, and adding a `setScrollObserver` op, would bring them to Linux and Windows; it changes the shared event type,
  so it waits for a consumer on those platforms.
- **Wayland sharing.** Building GPUI's Wayland client on Chromium's `wl_display` needs `from_foreign_display` in
  GPUI's Wayland backend and a second event queue. If that proves fragile, the fallback is the engine rendering tab
  content into a `wl_surface` the app creates on its own connection through `zwp_linux_dmabuf` buffers, which costs a
  copy per frame.
- **Windows tab content as a child.** Windows keeps the owned page window placed over the app's `HWND` (`Place` in
  `host.cc`). A true `WS_CHILD` would fix z-order and move-lag but changes Chromium's focus and occlusion handling;
  not needed for v2.
- **Frame units on Linux.** `tab.show` takes DIPs and scales by the window's DPI on Windows; on Linux the engine
  needs the app's scale per window (X11 has none per window). Proposal: `attachWindow` callers send a
  `window.op {op:"setScale", scale}` when GPUI's scale changes.
- **One `postTask` per GPUI runnable** may cost more than GPUI's own batched dispatch under heavy load; if it shows in
  traces, add a coalescing wake (`postTask` once, drain a Rust queue) on the app side without an ABI change.
