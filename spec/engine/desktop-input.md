# Desktop page wheel input

These operations use v2 host calls and the synchronous question handler from #6382. They do not extend the binary capture table. Rust's typed payload is `PageWheel` in `crates/ardia-engine/src/page_input.rs`.

| Direction | Message | Answer |
| --- | --- | --- |
| App to engine | `engine.op {op:"setScrollObserver",enabled:true}` | `{enabled:true}` only after pre-input and renderer feedback hooks are active |
| App to engine | `engine.op {op:"pageViewQuery",view:"42",query:"takeSwipes"}` | `{value:true}` when native history tracking is disabled and Ardia can take the gesture |
| App to engine | `tab.op {op:"forwardWheel",key:"t1",wheel:{...}}` | `{forwarded:true}` only after normal native wheel dispatch |
| Engine to app, synchronous | `{question:"pageScrollInput",view:"42",takesSwipes:true,wheel:{...}}` | `{handled:true}` swallows the input; false, missing or malformed answers forward it normally |
| Engine to app, bridge event | `{event:"scrollAck",view:"42",ack:0,consumed:true}` | Begin feedback uses 0; update feedback uses 1 |
| Engine to app, bridge event | `{event:"overscroll",view:"42",allowed:true}` | Actual renderer horizontal overscroll policy |

`pageViewQuery` also accepts `takesSwipes`, `isPageView` and `isEditingText`. View tokens are nonzero decimal strings naming the same native view returned for the page. They are never URLs or user-entered paths.

A wheel has required `x`, `y`, `dx`, `dy`, `precise`, `phase`, `momentum` and `time`. Coordinates are page-local points. Positive deltas follow GPUI's content movement direction. Precise deltas are points; other deltas are wheel lines. Preserve native sign and phases when converting to Chromium input. Phases are `none`, `mayBegin`, `began`, `changed`, `stationary`, `ended`, `cancelled`. Time is monotonic seconds. Values are finite, coordinates nonnegative, coordinate and delta magnitude at most 100000, and time nonnegative. Do not invent touch phases for a mouse wheel.

The input question must finish before native forwarding. It cannot be a queued event. The generic question router forbids re-entering engine operations; native supplies `takesSwipes` on begin after reserving history gestures, and the app uses this cached reservation. Renderer feedback still follows normal dispatch while input is unhandled. Cached navigation availability avoids querying the engine from the input callback. Overlay wheels forwarded by the app bypass the input question so they cannot feed back into it.

Enabling an observer does not itself prove an implementation. Native tests must cover real input, consumed horizontal scrolling, renderer overscroll refusal, gesture cancellation, momentum, and same-origin reload. Overlay capture also needs a working isolated-world block lookup and viewport capture before it is advertised outside macOS.
