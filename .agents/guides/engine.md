# Engine Build, CI, and Publishing Guide

ArdiaCore (`engine/`) is built against a persistent Chromium + Helium checkout (`~/chromium-build`). Full rebuilds take ~5 hours; treat `~/chromium-build/chromium_git/chromium/src/out` as sacred and never run `gclient sync` or `gn clean`.

## Incremental Engine Builds Are Encouraged

When a bug or feature belongs in the engine, make the change in the same branch, build incrementally, and publish the updated prebuilt engine rather than working around it in UI code.

- **Always build Mac trees through `scripts/agent/engine-build`**, never raw `gn`/`autoninja`/`siso` by hand:
  - `gn` sizes lld's `--read-workers` from `cpu_count()`. `engine-build` caps Python workers to 2 (`--read-workers=1`). A manual `gn` regen changes every link command and turns a ~90-step incremental into a ~70k-step full rebuild, and `siso -n` does not show command-line changes.
  - Before building a tree, verify `grep -o 'read-workers=[0-9]*' out/Release_GN_arm64/obj/chrome/chrome_framework_shared_library.ninja` prints `=1`.
- **Never kill `siso` mid-build**: interrupting `siso ninja` corrupts `.siso_fs_state` and triggers a ~70–85k-step rebuild. Wait for it to finish.
- **Hold the chromium lock for the whole edit -> build cycle**:
  - `AC_LOCK_ROOT=$T/lock scripts/agent/locked chromium --take <you>`
  - Run `apply.sh` / `engine-build` with `--as <you>` and the same `AC_LOCK_ROOT` (pass per command, never `export AC_LOCK_ROOT`, which also moves cargo/xcodebuild locks).
  - Copy the built `Chromium Framework.framework` out under the lock (`ditto`), then release `--release <you>`.
  - `apply.sh` copies the entire working tree's `engine/` files; verify `engine/patches/series.py check` before building.
  - Never put new code straight into the Chromium checkout — it belongs in `engine/chromium/src` (`//chrome/browser/ardia`) or `engine/ardiacore/src` (`//ardia/core`), or as a patch listed in `engine/patches/series`.
- **Check version alignment**: compare `engine/patches/build/env.sh` against the local tree's `chrome/VERSION` before trusting a tree.
- **Fast read-only C++ syntax check**: read `defines`/`include_dirs`/`cflags`/`cflags_cc` from `out/.../obj/chrome/browser/ardia/ardia.ninja`, strip `-fmodules*`/`-fprofile*`/modulemap flags, prepend `-I<scratch>`, and run the tree's `clang -fsyntax-only` without touching `out/`.
- **Platform engine keys**: `engine/engine-key.sh --platform macos|linux` hashes only that platform's inputs. macOS-only changes keep Linux's key, and vice versa; Windows sources live under `scripts/windows/engine/` so they never move macOS's key.

## Engine CI and Seeds

### Linux and Windows address submission prompts

Linux and Windows compile `ac_linux_autofill_prompts.cc`. Blink gives each form submission attempt a token. The pre-submit Autofill notification carries that token even if JavaScript cancels the submit event to send an XHR. Only the default navigation for that attempt carries the same token. `ReadyToCommitNavigation` requires that token, the live source document, the exact initiating frame and a successful same-origin renderer form submission. At commit the prompt verifies the approved navigation ID, previous frame and resulting origin before rotating the prompt ID and binding the new document. A later submission from the same form gets a fresh token and closes the old offer when it commits.

Chromium's tab discard callback closes the old contents' prompt before the tab swaps its `WebContents` and the host loses the old event route. The replacement contents keep their own prompt.

Check both a full-document POST/redirect and a same-document successful XHR with form removal. The latter can show a stable offer while an overbroad document-close observer silently removes the former. Compare native offer timing with the synthetic server's submission/commit timing, visible UI and saved-store readback. The focused `test_autofill_lifetime.py` extracts the production prompt class and exercises continuation plus stale ownership rejection; it does not replace packaged form acceptance.

### Linux and Windows capture blocks

`ardia::desktop_capture::Service::CaptureBlocks(key, frame, x, y, backing, timeout, done)` accepts only an existing binary viewport frame lease. Native `tab.op captureBlocks` bindings parse the decimal lease and pass page-local points, the original lease's `bitmap.width / points.width` backing ratio, and a timeout of at most one second. The callback runs on the UI sequence with `Status` and `{candidates, best}`; failed or cancelled replies contain only an `error`, including `timed out` on the deadline. Releasing the frame, navigating, closing the tab, or stopping the service settles pending lookups as cancelled.

The fixed query reuses `crates/ardia-app/assets/capture/target.js` in the Chrome internal isolated world. `engine/ardiacore-desktop/assets/capture_geometry.js` records viewport, zoom, scroll, and element geometry before and after the original screenshot, before and after the query, and again when its answer completes. The native service also checks the original tab, weak document, view size, and scale. Geometry inspection stops after 4096 elements or four nested same-origin frame/open shadow roots. Unavailable or oversized geometry disables block lookup for that lease while frame capture, area copy, and full-page copy remain available. Cross-origin frames are only considered as their outer elements.

After changing either script, run `python3 engine/ardiacore-desktop/tools/generate_capture_scripts.py` and commit `src/ardia/desktop/generated/ac_desktop_capture_scripts.h` with the change. The generated header is a GN source in the shared capture target and is copied unchanged by both platform layers. The Linux layer checks freshness before copying; the desktop fixture checks freshness and stale geometry behavior with `node --test engine/ardiacore-desktop/tests/capture_blocks.test.mjs`. This fixture does not replace production Chromium compilation or a synthetic native capture test that exercises scroll, reload, resize, frame release, and engine stop.

Linux x64, Windows x64, and branch engine builds run on CI via `.github/workflows/engine-ci.yml` (`gh workflow run engine-ci.yml --ref <branch>`).

- **Cache trust boundary**: only trusted runs on `main` write caches/artifacts that `main` and releases restore (`scripts/ci/engine-trust.test.mjs` enforces this). PR and fork runs restore read-only and write only PR-scoped keys.
- **Sticky-disk commit trap**: Blacksmith sticky-disk skips committing changes if any step in the job fails. Seal artifacts before late validation steps that may fail.
- **macOS Actions cache limit**: GitHub's 10 GB Actions cache evicts Mac engine trees immediately; Mac CI parts use Actions artifacts via `scripts/engine/ci/artifact_store.py`. `actions/cache` also silently ignores paths containing `..`.
- **Windows arm64**: must build on an arm64 macOS host/runner (x86_64 hosts hit V8's `mksnapshot` arm64 simulator crash). Always verify Windows arm64 builds on `windows-11-arm` before pinning.
- **Adding a new patch file**: extend the series base with `scripts/engine/series-base-pack.py extend` rather than re-packing the entire tree from scratch. A macOS-only patch line in `engine/patches/series` needs a corresponding Windows skip if it does not apply on Windows.
- **Publishing**: `main` publishes automatically when `ENGINE_MAIN_PUBLISH=true` (reusing `<asset>.published.json` markers rather than clobbering assets). For manual publishing on a build machine without `gh` auth, pack on the builder and upload from a signed-in host.
- **Cross-OS tarballs**: set `COPYFILE_DISABLE=1` when tarring on macOS for Linux/Windows so AppleDouble `._*` files aren't copied into the Chromium tree.

## Keeping `siso` Incremental Across Resets and Copies

- **Copying `~/chromium-build` between Macs with different home paths**: `out/Release_GN_arm64/.siso_fs_state` (zstd-compressed protobuf) keys entries by absolute path. Before the first build on the destination Mac, decompress `.siso_fs_state`, rewrite the old home prefix in field-1 entries' name (field 2) and symlink target (field 5), recompress, and set mode `0600`. Preserve nanosecond mtimes (`tar --format=posix` or `zstd` piped tar).
- **Re-running `03-helium.py` while keeping `out/`**:
  1. Copy `out/.../.siso_fs_state` aside first (`siso` rotates it to `.siso_fs_state.0` on startup) and run `siso fs export`.
  2. Rename `src/out` beside `src` (same volume preserves mtimes) so `03-helium.py` doesn't reject symlinks in `out/`. Reverse any patch under `third_party/llvm-build/` that `git reset` won't touch.
  3. After step 4, put the kept directory back at `src/out/<config>` (never `mv keep src/out`, which nests it).
  4. Restore nanosecond mtimes for every source file whose SHA-256 matches the exported `siso` state (using `git status` alone misses files Helium changed and our series reverted back to HEAD).
- **Snapshot/fork `siso` rescue**: if a VM snapshot truncates mtimes to whole seconds or changes toolchain symlink mtimes, restore file/symlink mtimes from `siso fs export` by SHA-256, patch FUSE/ciopfs `win_toolchain` entries in the state to disk mtimes (`siso fs import`), and patch `.siso_deps` if a build already ran. Don't trust `siso -n` after a manifest regen.

## Tab-owned observer lifetimes

On desktop Chromium, `PopupBlockerTabHelper` is owned by `TabInterface`, not by `WebContentsUserData`. Tab destruction can delete its `UrlListManager` before `WebContentsObserver::WebContentsDestroyed`. Do not retain and dereference that helper during WebContents teardown. Re-query `PopupBlockerTabHelper::FromWebContents` before removing an observer; it returns null after the tab's unowned data is gone. Find and zoom observers have explicit source-destruction callbacks, while `ContentFaviconDriver` remains WebContents user data.

The Linux app host is stopped both before browser closure and by `PostMainMessageLoopRun`. Stop must claim the stopping phase before invoking app callbacks and return immediately when already stopping or stopped. Clear browser and tab registries after the first native detach; the post-loop call cannot revisit browser-window pointers after Chromium has destroyed them.

Linux hosted quit must post the app keep-alive release together with browser shutdown. When no Chromium browser remains, releasing the last keep-alive can synchronously stop the Rust app. Doing that inside an inline engine call reenters GPUI while `AsyncApp::update` owns its mutable app borrow, even if a Settings window remains open. Posting only `CloseAllBrowsersAndQuit` is insufficient. The queued quit must also check that the committed quit was not cancelled before it runs.

## GPUI Linux hosted frame geometry

`LinuxHostedFrameView` must implement `RestoredMirroredFrameBorderInsets`, `GetInputInsets`, and `GetRestoredClipRegion`. Chromium's `BrowserFrameView` defaults call `NOTREACHED()` even though these methods are not pure virtual, so a successful compile does not establish a working custom frame. The Linux desktop window host queries them during geometry and DevTools updates. An embedded borderless frame returns empty frame/input insets and a rectangular clip covering its bounds. `test_gpui_hosted_frame.py` exercises these virtual calls through the actual hosted frame class; native F12 and resize verification remains necessary.

The X11 GPUI host must show the Chromium Views widget as well as map its XID. GPUI's native-view attachment maps the child directly, which does not update Views or Aura visibility. A mapped child can therefore stay white even when `CopyFromSurface` returns painted page pixels. `PrepareX11PageWindow` initializes Views visibility with `ShowInactive` beneath a process-owned unmapped holding window, then parks the child before exposing its handle. The holding parent prevents a top-level flash while Chromium chooses initial geometry. Do not replace this with `Show`, or show the widget as an ordinary root child. Verify actual child pixels and map state; a root screenshot's theme-colored toolbar is not page-rendering proof.

The hosted-window feature mask must preserve `CanSupportWindowFeature(kFeatureTabStrip)` even while `SupportsWindowFeature(kFeatureTabStrip)` is false. Chromium's `BrowserTabStripModelDelegate::CreateHistoricalTab` checks the capability before recording a closed tab. Returning false for both queries silently drops the historical entry: the app can reopen the URL, but forward/back entries are gone despite a valid saved sidecar. `test_gpui_history_capability.py` checks this capability/visibility boundary and patch applicability. Verify plain and duplicated close/reopen separately; duplicated app tabs also need their own history tag.

## Restored document media routing

The shared GPUI page script must repeat its hello handshake and force a now-playing report on a trusted persisted `pageshow`. History-cache restoration reuses the document and script closure, so the initial hello does not run again. Without the repeated handshake, `FrameReports` can retain another main document's playing frame; when the current restored video pauses, that stale frame outranks it and the next `CallFrame` targets an inactive document. The visible card can stay playing while Chromium refuses the play command because the frame is unavailable. Muted video exposes this because a native audio session may not supply replacement state. A fresh muted or unmuted track is an insufficient regression check.

The lifecycle regression in `crates/ardia-engine/src/lib.rs` checks that trusted persisted restoration clears the prior frame selection before a forced media refresh, including child frames, and ignores initial or fabricated page-show events. Production verification must also play, pause and resume an ordinary local muted and unmuted track after back/forward restoration, compare DOM state with `media.list`, and keep Chromium's normal autoplay and activation checks. Native media-key delivery is a separate observation; a synthetic discrete wheel does not establish precision-trackpad behavior.

## Profile retirement keep-alives

Removing the last Chromium browser from the global collection can precede release of its browser-window or off-the-record profile keep-alive. Linux profile deletion must drain those retirement origins after the captured browsers and private profiles are gone, rather than report a foreign-owner failure at that boundary. Keep the exclusive-owner check and reject other origins; never request the durable deletion mark while any retirement count remains. Bound this late wait separately from beforeunload, stop its timer before the irreversible handoff, and make an already-posted deadline harmless after marking begins. The actual-class deletion fixture exercises deferred release, a stuck retirement owner, a foreign owner arriving during the drain, and stale deadlines.


A native no-session report can arrive after the restored page's JavaScript media report. The native clear removes the app row while the renderer keeps playing, and the unchanged JavaScript report is suppressed until another media event. A restored muted video can therefore lose its row until its natural loop emits `seeked`. When a known page frame exists, a native clear must request that exact frame's existing `media` report after applying the clear. `CallFrame` validates that the document is current before the request runs. Do not preserve a cached row unconditionally or grant activation to refresh a report. A null page report or a cleared document must leave no frame to refresh. Refresh attempts are limited to one per native no-session episode in the current document. A JavaScript report does not rearm that attempt; a positive native session or a main-document handshake does. The first native no-session transition clears the row until a live positive frame report arrives. Duplicate native no-session events are idempotent, including after that fresh frame reply; they do not remove it again or request another report. A native positive state starts a new episode. JavaScript null, navigation and teardown still clear the page report and ownership. A rejected stale-frame call is not retried, and teardown clears ownership.

To distinguish this from ordinary asynchronous convergence, retain the first renderer/app mismatch and poll only read methods on that same document before any further input. Record document instance, playback position, app row, wall time and natural media events. A row missing for eight seconds and returning only at the natural video loop is not resolved by sampling a later user pause/resume.

A committed document event resets media frame ownership and the native-empty episode even if the replacement cannot send a JavaScript handshake, such as `about:blank`. Same-document URL changes preserve playback state. The lifecycle regression navigates to a real mock committed blank document after the fresh frame reply and checks that duplicate native empty events neither preserve the former row nor requery its old frame.

Hard event-queue overflow can discard the document commit while an older media report is already in a drained batch. The subscription tracks media ownership when it drains each batch and invalidates that ownership under the queue lock if a later commit is dropped. Resync clears the invalidated row, cached frames, and native no-session decision. Reports still in flight for that ownership are ignored. Playback in other tabs survives the resync.

## Windows precision touchpad release

Chromium's `DirectManipulationEventHandler::TransitionToState` emits momentum begin when scrolling enters inertia. The Windows page-input bridge uses that event to end the direct gesture and forwards the original momentum and deltas. Explicit direct phases take precedence, including cancellation. The bridge ignores timer-synthesized phases. Verify the release on a page with back and forward history, and verify ordinary horizontal and vertical scrolling on content that consumes the gesture. Windows can translate a cancelled synthetic contact into ordinary inertia before the event reaches this bridge.
