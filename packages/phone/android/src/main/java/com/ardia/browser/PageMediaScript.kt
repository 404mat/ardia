package com.ardia.browser

import android.content.res.AssetManager

object PageMediaScript {
    const val PREFIX = "ardiaMedia:"
    const val HELD_MS = 2_000
    const val HELD_MOST = 8
    const val ASSET = "ardia-page-media.js"
    private const val TRANSPORT_PLACEHOLDER = "__ARDIA_MEDIA_TRANSPORT__"
    private const val KEEPS_PLAYING_PLACEHOLDER = "__ARDIA_MEDIA_KEEPS_PLAYING__"
    private const val PAUSED_HOLD_PLACEHOLDER = "__ARDIA_MEDIA_PAUSED_HOLD_MS__"
    private const val PAUSED_HOLD_MS = SoundHold.GRACE_MILLIS

    val transport: String = """
(() => {
  if (Object.prototype.hasOwnProperty.call(window, "__ardiaMediaBridge") || typeof ardiaPage === "undefined") return null;
  const bridge = ardiaPage;
  if (!bridge || typeof bridge.postMessage !== "function" || typeof bridge.addEventListener !== "function") return null;
  const post = bridge.postMessage.bind(bridge);
  const listenTo = bridge.addEventListener.bind(bridge);
  const stringify = JSON.stringify;
  const parse = JSON.parse;
  const prefix = "$PREFIX";
  Object.defineProperty(window, "__ardiaMediaBridge", { value: true, configurable: false, enumerable: false, writable: false });
  let soundPaused = null;
  listenTo("message", (event) => {
    if (soundPaused && event && event.data === "${PageSound.PAUSE_MESSAGE}") soundPaused();
  });
  let epoch = 0;
  let held = [];
  let heldUntil = 0;
  const clock = () => (typeof performance === "object" && performance && typeof performance.now === "function" ? performance.now() : Date.now());
  const send = (body) => {
    if (body && body.type === "hello") { epoch = 0; held = []; post(prefix + stringify(body)); return; }
    if (epoch > 0) { post(prefix + stringify(Object.assign({}, body, { epoch }))); return; }
    if (!held.length || clock() > heldUntil) { held = []; heldUntil = clock() + $HELD_MS; }
    if (held.length < $HELD_MOST) held.push(body);
  };
  const issued = (stamp) => {
    if (!Number.isSafeInteger(stamp) || stamp < 1) return;
    epoch = stamp;
    const waiting = clock() <= heldUntil ? held : [];
    held = [];
    waiting.forEach(send);
  };
  return {
    post: send,
    claimsHiddenPauses: true,
    soundPaused: (handler) => { soundPaused = handler; },
    listen: (command) => listenTo("message", (event) => {
      const data = event && typeof event.data === "string" ? event.data : "";
      if (!data.startsWith(prefix)) return;
      let order = null;
      try { order = parse(data.slice(prefix.length)); } catch (_) { return; }
      if (!order || typeof order !== "object") return;
      if (order.name === "${PageMediaFrames.SYNC_COMMAND}") issued(order.stamp);
      const value = command(order.token, order.name, order.seconds, order.stamp, order.clock);
      if (typeof order.answer !== "number") return;
      const reply = (settled) => send({ type: "answer", token: order.token, answer: order.answer, value: typeof settled === "number" ? settled : settled === true ? 1 : 0 });
      if (value && typeof value.then === "function") value.then(reply, () => reply(0));
      else reply(value);
    }),
  };
})()
""".trim()

    fun source(core: String, keepsPlaying: Boolean): String? {
        if (!core.contains(TRANSPORT_PLACEHOLDER)) return null
        return core
            .replace(TRANSPORT_PLACEHOLDER, transport)
            .replace(KEEPS_PLAYING_PLACEHOLDER, keepsPlaying.toString())
            .replace(PAUSED_HOLD_PLACEHOLDER, PAUSED_HOLD_MS.toString())
    }

    @Volatile
    private var loaded: String? = null

    fun load(assets: AssetManager, keepsPlaying: Boolean): String? {
        val core = loaded ?: runCatching { assets.open(ASSET).bufferedReader().use { it.readText() } }.getOrNull()?.also { loaded = it } ?: return null
        return source(core, keepsPlaying)
    }
}
