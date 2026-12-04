package com.ardia.browser

import java.util.UUID
import java.util.WeakHashMap

internal class PageMediaDocument<R : Any>(
    private val evaluate: (String) -> Unit,
    private val post: (R, String) -> Unit,
    private val later: (() -> Unit) -> Unit,
    private val changed: () -> Unit,
    private val receive: (R, String) -> Unit,
) {
    private val admitted = WeakHashMap<R, Unit>()
    private var main: R? = null
    private var challenge: String? = null
    private var committed = false
    private var closed = false

    fun started() {
        if (closed) return
        clear()
        changed()
    }

    fun committed() {
        if (closed) return
        committed = true
        if (main == null && challenge == null) probeMain()
    }

    fun close() {
        closed = true
        clear()
    }

    private fun clear() {
        committed = false
        challenge = null
        main = null
        admitted.clear()
    }

    fun admits(reply: R): Boolean = main === reply || reply in admitted

    fun heard(reply: R, isMain: Boolean, data: String?): Boolean {
        if (data == null) return false
        if (data.startsWith(PREFIX)) {
            acknowledge(reply, isMain, data)
            return true
        }
        if (!data.startsWith(PageMediaScript.PREFIX) && !data.startsWith(PageSound.PREFIX)) return false
        if (admits(reply)) receive(reply, data)
        else if (committed && main == null && challenge == null) probeMain()
        return true
    }

    private fun probeMain() {
        val nonce = UUID.randomUUID().toString()
        challenge = nonce
        fun probe(attempt: Int) {
            if (challenge != nonce || main != null) return
            if (attempt == ATTEMPTS) {
                challenge = null
                return
            }
            evaluate("window.$MAIN_PROBE?.('$nonce')")
            later { probe(attempt + 1) }
        }
        probe(0)
    }

    private fun acknowledge(reply: R, isMain: Boolean, data: String) {
        val nonce = challenge ?: return
        if (isMain) {
            if (main != null || data != MAIN_ANSWER + nonce) return
            main = reply
        } else {
            if (main == null || data != FRAME_ANSWER + nonce || admitted.put(reply, Unit) != null) return
        }
        post(reply, REFRESH)
    }

    companion object {
        private const val PREFIX = "ardiaMediaDocument:"
        private const val MAIN_PROBE = "__ardiaProbeMediaDocument"
        private const val MAIN_ANSWER = PREFIX + "main:"
        private const val FRAME_ANSWER = PREFIX + "frame:"
        private const val FRAME_REQUEST = PREFIX + "request"
        private const val FRAME_PROBE = PREFIX + "probe:"
        const val REFRESH = PREFIX + "refresh"
        const val RETRY_MILLIS = 120L
        private const val ATTEMPTS = 3
        private const val MAX_WAITING_FRAMES = PageMediaFrames.KNOWN_FRAMES + PageSound.MOST_FRAMES

        val script = """
(() => {
  const bridge = ardiaPage;
  const post = bridge.postMessage.bind(bridge);
  const listenToBridge = bridge.addEventListener.bind(bridge);
  const listen = EventTarget.prototype.addEventListener;
  const top = window.top;
  if (window === top) {
    let nonce = "";
    let ready = false;
    const waiting = new Set();
    const challenge = (frame) => {
      if (frame.top === window) frame.postMessage("$FRAME_PROBE" + nonce, "*");
    };
    Object.defineProperty(window, "$MAIN_PROBE", { value: (value) => {
      nonce = value;
      ready = false;
      post("$MAIN_ANSWER" + value);
    } });
    listen.call(window, "message", (event) => {
      const frame = event.source;
      if (!event.isTrusted || event.data !== "$FRAME_REQUEST" || !frame || frame === window || frame.top !== window) return;
      if (ready) challenge(frame);
      else if (waiting.size < $MAX_WAITING_FRAMES) waiting.add(frame);
    });
    listenToBridge("message", (event) => {
      if (event.data !== "$REFRESH") return;
      ready = true;
      for (const frame of waiting) challenge(frame);
      waiting.clear();
    });
    listen.call(window, "pagehide", () => {
      ready = false;
      waiting.clear();
    }, true);
  } else {
    let ready = false;
    let retry;
    const ask = (attempt) => {
      if (ready || attempt === $ATTEMPTS) return;
      top.postMessage("$FRAME_REQUEST", "*");
      retry = setTimeout(() => ask(attempt + 1), $RETRY_MILLIS);
    };
    listen.call(window, "message", (event) => {
      const data = event.data;
      if (event.isTrusted && event.source === top && typeof data === "string" && data.startsWith("$FRAME_PROBE")) {
        post("$FRAME_ANSWER" + data.slice(${FRAME_PROBE.length}));
      }
    });
    listenToBridge("message", (event) => {
      if (event.data !== "$REFRESH") return;
      ready = true;
      clearTimeout(retry);
    });
    listen.call(window, "pagehide", () => {
      ready = false;
      clearTimeout(retry);
    }, true);
    listen.call(window, "pageshow", (event) => { if (event.persisted) ask(0); }, true);
    ask(0);
  }
})();
""".trimIndent()
    }
}
