package com.ardia.browser

internal class PageSound<F : Any>(private val tell: (F, String) -> Unit, private val changed: () -> Unit) {
    private val soundingFrames = LinkedHashSet<F>()
    private val pausedFrames = LinkedHashSet<F>()

    val isSounding: Boolean get() = soundingFrames.isNotEmpty()

    val canResume: Boolean get() = pausedFrames.isNotEmpty()

    fun heard(data: String?, frame: F): Boolean {
        if (data == null || !data.startsWith(PREFIX)) return false
        val before = isSounding
        when (data.removePrefix(PREFIX)) {
            SOUNDING -> if (frame in soundingFrames || soundingFrames.size < MOST_FRAMES) soundingFrames.add(frame)
            QUIET -> soundingFrames.remove(frame)
        }
        if (isSounding != before) changed()
        return true
    }

    fun pause() {
        if (soundingFrames.isEmpty()) return
        val frames = soundingFrames.toList()
        pausedFrames.clear()
        pausedFrames.addAll(frames)
        soundingFrames.clear()
        for (frame in frames) runCatching { tell(frame, PREFIX + PAUSE) }
        changed()
    }

    fun play() {
        val frames = pausedFrames.toList()
        pausedFrames.clear()
        for (frame in frames) runCatching { tell(frame, PREFIX + PLAY) }
    }

    fun forgetPaused() {
        pausedFrames.clear()
    }

    fun reset() {
        pausedFrames.clear()
        if (soundingFrames.isEmpty()) return
        soundingFrames.clear()
        changed()
    }

    companion object {
        const val PREFIX = "sound:"
        const val MOST_FRAMES = 64
        private const val SOUNDING = "1"
        private const val QUIET = "0"
        private const val PAUSE = "pause"
        private const val PLAY = "play"
        private const val RECHECK_MILLIS = 5_000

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
  const sounding = new Set();
  const resumable = new Set();
  let said = false;
  let recheck = 0;
  const audible = (media) => !media.paused && !media.ended && !media.muted && media.volume > 0;
  const say = (always) => {
    for (const media of Array.from(sounding)) if (!audible(media)) sounding.delete(media);
    const now = sounding.size > 0;
    if (now && !recheck) recheck = setInterval(() => say(true), $RECHECK_MILLIS);
    if (!now && recheck) { clearInterval(recheck); recheck = 0; }
    if (now === said && always !== true) return;
    said = now;
    try { bridge.postMessage(prefix + (now ? "$SOUNDING" : "$QUIET")); } catch (error) {}
  };
  const heard = (event) => {
    const media = event.target;
    if (!(media instanceof HTMLMediaElement)) return;
    if (audible(media)) sounding.add(media);
    say();
  };
  const names = ["play", "playing", "pause", "ended", "emptied", "volumechange"];
  const watch = (media) => {
    if (watched.has(media)) return;
    watched.add(media);
    for (const name of names) listen.call(media, name, heard);
  };
  for (const name of names) listen.call(document, name, heard, true);
  HTMLMediaElement.prototype.play = function () { try { watch(this); } catch (error) {} return play.apply(this, arguments); };
  bridge.addEventListener("message", (event) => {
    if (event.data === prefix + "$PAUSE") {
      resumable.clear();
      for (const media of Array.from(sounding)) { try { pause.call(media); resumable.add(media); } catch (error) {} }
      say(true);
    } else if (event.data === prefix + "$PLAY") {
      for (const media of Array.from(resumable)) { try { play.call(media).catch(() => {}); } catch (error) {} }
      resumable.clear();
    }
  });
  addEventListener("pagehide", () => { sounding.clear(); resumable.clear(); say(); });
  addEventListener("pageshow", (event) => { if (event.persisted) say(true); });
})();
""".trim()
    }
}
