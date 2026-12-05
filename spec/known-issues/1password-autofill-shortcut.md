# 1Password's ⌘\ stalls in Ardia and then in every app

Pressing 1Password's autofill shortcut (⌘\, `keybinds.autoFill`) with Ardia in front shows nothing and fills nothing. For the next 10–30 s the shortcut does nothing in any app, then it works again. In other apps, and in Chrome, the same press opens 1Password's Quick Access window.

This is a 1Password bug that any browser added under 1Password › Settings › Browser › Add Browser can hit, not something Ardia can fix. Helium, an unrelated Chromium browser, fails the same way. Reproduced 2026-12-05 with 1Password 8.12.46 (extension 8.12.48) on macOS 27, Ardia 0.2.51-nightly.1 and Helium 0.22.7.1.

## Cause
- On ⌘\, 1Password's main process runs `await core.invoke({type: "AutoFillFromShortcut"}) || showQuickAccess(...)` (`handleAutoFillShortcut` in its `app.asar` `main.js`). Quick Access opens only when the native core says it did nothing. The shortcut waits for that `await`.
- In a browser that isn't on 1Password's built-in list (Chrome, Brave, Edge, Arc, Dia and others are on it), the first ⌘\ opens Quick Access. Picking an item then fills it over the accessibility API (`Filling via native accessibility apis`). On a web page that fill finds nothing it will fill, even on a login form with both fields (`item is not a suggestion or user fill confirmation`, then `Nothing to be filled` every ~370 ms for about 10 s).
- From then on, ⌘\ in that browser skips Quick Access and goes straight back into the same failing fill. It logs `Fill validation failed on confirm. This is a bug` and returns "handled" only when the fill session ends.
- Fill sessions run one at a time, so every ⌘\ pressed meanwhile, in any app, waits behind it. Those presses all run at once when the session ends.
- The state is kept per bundle ID: a fresh Ardia profile with no extension stalls the same way, while a copy of Ardia under another bundle ID opens Quick Access.

## Evidence
1Password's log is at `~/Library/Group Containers/2BUA8C4S2C.com.1password/Library/Application Support/1Password/Data/logs/1Password_rCURRENT.log`.

| Front app (each one added under Add Browser) | 1Password's log | Result |
| --- | --- | --- |
| Ardia (already in the bad state when the log starts) | `Filling via native accessibility apis`, `Nothing to be filled` ×8–25, `Done filling` 10–30 s later | Nothing shows; the shortcut stalls |
| Helium, first ⌘\ | `Getting suggestions for quick access` | Quick Access opens |
| Helium, picking an item in Quick Access | `Filling via native accessibility apis`, `item is not a suggestion or user fill confirmation`, `Nothing to be filled` ×25 | Nothing fills |
| Helium, the next ⌘\ | `Filling via native accessibility apis`, `Nothing to be filled` ×17, `Fill validation failed on confirm. This is a bug` | Nothing shows; the shortcut stalls |

Not on the trusted list, for comparison: Chrome with a scratch profile and T3 Code both open Quick Access. A copy of Ardia under another bundle ID (`com.ardia.probe`, `com.example.ardiaprobe`) does too.

## Ruled out on Ardia's side
- **Ardia grabbing the key.** ⌘\ is a system-wide hot key that 1Password owns. Ardia binds nothing to it, and the 1Password extension's commands are only ⌘⇧X and ⌘⇧L.
- **Secure Input.** No process held it during the stalls.
- **Slow or missing accessibility answers.** Ardia answers `AXFocusedUIElement`, the focused field's attributes and the window's `AXChildrenInNavigationOrder` in under 40 ms, in front and behind. Running 1Password's own `collectPageDetails` against Ardia and Chrome on the same page finds the same two fields and the same URL.
- **The window's `AXDocument` and title.** Chrome reports the active tab's URL and title on its window (`BrowserView` calls `Widget::UpdateAccessibleURLForRootView`; ArdiaCore's `WindowHost` doesn't, so Ardia's `AXDocument` is empty and its title is "Ardia"). Making Ardia's `NativeWidgetMacNSWindow` report both didn't change 1Password's route, and Helium, which reports both, fails the same way.
- **The extension's connection.** Helium stalled with its 1Password extension connected, and a fresh Ardia profile with no extension stalls too.

## Workaround
- Open Quick Access with its own shortcut (⇧⌘Space by default), which doesn't depend on the front app.
- Fill pages from the 1Password extension (its toolbar button or the inline menu) rather than through Quick Access, since a Quick Access fill into the browser is what starts the bad state.
- Removing Ardia from 1Password's browser list brings ⌘\ back to Quick Access, but the extension then can't reach the desktop app and locks on its own timer (#3862).

## Fix needed upstream
- Fill web pages in user-added browsers the way the fill in built-in browsers does, or hand ⌘\ to the connected extension.
- Fall back to Quick Access when a direct fill finds nothing to fill, and stop routing later presses into a fill that failed, instead of holding the shortcut for the whole session.
- Alternatively, add `com.ardia.browser` (team `U5L5T3NGVV`) to the built-in browser list.

## Reproducing
1. Add a Chromium browser outside 1Password's built-in list that 1Password has never filled into (Helium works) under 1Password › Settings › Browser › Add Browser, and open an http login page in it. A scratch profile doesn't help: the state is kept per bundle ID.
2. Press ⌘\, pick any item in Quick Access, and watch it fail to fill. Press ⌘\ again: Quick Access no longer opens, and the shortcut is dead in every app until the log shows `Done filling`.
   In a browser that already has the bad state (Ardia here), skip the Quick Access step: the first ⌘\ already goes into the failing fill.
3. To script the press, post ⌘\ with CGEvent (key code `0x2A` with the Command flag, key-down then key-up with ~20 ms between events) from a process with Accessibility access. Keep only one copy of a bundle ID running: 1Password looks the app up by bundle ID and may check the wrong copy's signature.
