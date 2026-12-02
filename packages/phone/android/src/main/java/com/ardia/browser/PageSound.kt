package com.ardia.browser

internal class PageSound<F : Any>(private val tell: (F, String) -> Unit, private val now: () -> Long, private val changed: () -> Unit) {
    private val soundingFrames = LinkedHashMap<F, Long>()

    private var quietSince: Long? = null

    val isSounding: Boolean get() = soundingFrames.isNotEmpty()

    val keepsPageLive: Boolean get() = isSounding || quietSince?.let { now() - it < GRACE_MILLIS } == true

    fun heard(data: String?, frame: F): Boolean {
        if (data == null || !data.startsWith(PREFIX)) return false
        val before = isSounding
        when (data.removePrefix(PREFIX)) {
            SOUNDING -> if (frame in soundingFrames || soundingFrames.size < MOST_FRAMES) soundingFrames[frame] = now()
            QUIET -> soundingFrames.remove(frame)
        }
        if (isSounding != before) soundChanged()
        return true
    }

    fun pause() {
        if (soundingFrames.isEmpty()) return
        val frames = soundingFrames.keys.toList()
        soundingFrames.clear()
        for (frame in frames) runCatching { tell(frame, PREFIX + PAUSE) }
        soundChanged()
    }

    fun forgetSilentFrames() {
        if (soundingFrames.isEmpty()) return
        val oldestKept = now() - SILENT_AFTER_MILLIS
        soundingFrames.values.removeAll { it < oldestKept }
        if (soundingFrames.isEmpty()) soundChanged()
    }

    fun reset() {
        quietSince = null
        if (soundingFrames.isEmpty()) return
        soundingFrames.clear()
        changed()
    }

    private fun soundChanged() {
        quietSince = if (isSounding) null else now()
        changed()
    }

    companion object {
        const val PREFIX = "sound:"
        const val MOST_FRAMES = 64
        private const val SOUNDING = "1"
        private const val QUIET = "0"
        private const val PAUSE = "pause"
        private const val RECHECK_MILLIS = 5_000
        private const val STALLED_AFTER_MILLIS = 30_000
        private const val REPEAT = "repeat"
        private const val ALWAYS = "always"
        const val SILENT_AFTER_MILLIS = 90_000L
        const val GRACE_MILLIS = 10_000L

        val script: String = """
(() => {
  if (window.__ardiaSound || typeof ardiaPage === "undefined" || typeof HTMLMediaElement === "undefined") return;
  Object.defineProperty(window, "__ardiaSound", { value: true });
  const bridge = ardiaPage;
  const prefix = "$PREFIX";
  const play = HTMLMediaElement.prototype.play;
  const pause = HTMLMediaElement.prototype.pause;
  const listen = EventTarget.prototype.addEventListener;
  const watched = new WeakSet();
  const unpaused = new Set();
  const lastMoved = new WeakMap();
  let said = "$QUIET";
  let recheck = 0;
  const stillPlays = (media) => !media.paused && !media.ended && !media.error;
  const loud = (media) => !media.muted && media.volume > 0;
  const moving = (media) => {
    const now = performance.now();
    const last = lastMoved.get(media);
    if (!last || last.position !== media.currentTime) {
      lastMoved.set(media, { position: media.currentTime, at: now });
      return true;
    }
    return now - last.at < $STALLED_AFTER_MILLIS;
  };
  const say = (answer) => {
    let sounding = false;
    for (const media of Array.from(unpaused)) {
      if (!stillPlays(media)) { unpaused.delete(media); lastMoved.delete(media); continue; }
      if (moving(media) && loud(media)) sounding = true;
    }
    if (unpaused.size > 0 && !recheck) recheck = setInterval(() => say("$REPEAT"), $RECHECK_MILLIS);
    if (unpaused.size === 0 && recheck) { clearInterval(recheck); recheck = 0; }
    const now = sounding ? "$SOUNDING" : "$QUIET";
    if (now === said && answer !== "$ALWAYS" && !(answer === "$REPEAT" && sounding)) return;
    said = now;
    try { bridge.postMessage(prefix + now); } catch (error) {}
  };
  const heard = (event) => {
    const media = event.target;
    if (!(media instanceof HTMLMediaElement)) return;
    if (event.type === "play") lastMoved.delete(media);
    if (stillPlays(media)) unpaused.add(media);
    say();
  };
  const names = ["play", "playing", "pause", "ended", "emptied", "volumechange", "error"];
  const watch = (media) => {
    if (watched.has(media)) return;
    watched.add(media);
    for (const name of names) listen.call(media, name, heard);
  };
  for (const name of names) listen.call(document, name, heard, true);
  HTMLMediaElement.prototype.play = function () { try { watch(this); } catch (error) {} return play.apply(this, arguments); };
  bridge.addEventListener("message", (event) => {
    if (event.data !== prefix + "$PAUSE") return;
    for (const media of Array.from(unpaused)) {
      if (!stillPlays(media) || !loud(media)) continue;
      try { pause.call(media); } catch (error) {}
    }
    say("$ALWAYS");
  });
  addEventListener("pagehide", () => { unpaused.clear(); say(); });
  addEventListener("pageshow", (event) => { if (event.persisted) say("$ALWAYS"); });
})();
""".trim()
    }
}
