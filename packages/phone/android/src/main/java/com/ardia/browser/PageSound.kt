package com.ardia.browser

internal class PageSound<F : Any>(private val tell: (F, String) -> Unit, private val changed: () -> Unit) {
    private val soundingFrames = LinkedHashSet<F>()
    private val pausedFrames = LinkedHashSet<F>()

    val isSounding: Boolean get() = soundingFrames.isNotEmpty()

    val canResume: Boolean get() = pausedFrames.isNotEmpty()

    fun heard(data: String?, frame: F): Boolean {
        if (data == null || !data.startsWith(PREFIX)) return false
        val before = isSounding
        val couldResume = canResume
        when (data.removePrefix(PREFIX)) {
            SOUNDING -> if (frame in soundingFrames || soundingFrames.size < MOST_FRAMES) soundingFrames.add(frame)
            RESUMABLE -> soundingFrames.remove(frame)
            QUIET -> {
                soundingFrames.remove(frame)
                pausedFrames.remove(frame)
            }
        }
        if (isSounding != before || canResume != couldResume) changed()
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
        if (soundingFrames.isEmpty() && pausedFrames.isEmpty()) return
        soundingFrames.clear()
        pausedFrames.clear()
        changed()
    }

    companion object {
        const val PREFIX = "sound:"
        const val MOST_FRAMES = 64
        private const val SOUNDING = "1"
        private const val QUIET = "0"
        private const val RESUMABLE = "resumable"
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
  let said = "$QUIET";
  let recheck = 0;
  const audible = (media) => !media.paused && !media.ended && !media.muted && media.volume > 0 && !media.error;
  const state = () => sounding.size > 0 ? "$SOUNDING" : resumable.size > 0 ? "$RESUMABLE" : "$QUIET";
  const say = (always) => {
    for (const media of Array.from(sounding)) if (!audible(media)) sounding.delete(media);
    for (const media of Array.from(resumable)) if (media.ended || media.error) resumable.delete(media);
    const now = state();
    const playing = now === "$SOUNDING";
    if (playing && !recheck) recheck = setInterval(() => say(true), $RECHECK_MILLIS);
    if (!playing && recheck) { clearInterval(recheck); recheck = 0; }
    if (now === said && always !== true) return;
    said = now;
    try { bridge.postMessage(prefix + now); } catch (error) {}
  };
  const heard = (event) => {
    const media = event.target;
    if (!(media instanceof HTMLMediaElement)) return;
    if (audible(media)) {
      sounding.add(media);
      resumable.delete(media);
    }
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
    if (event.data === prefix + "$PAUSE") {
      resumable.clear();
      for (const media of Array.from(sounding)) {
        if (!audible(media)) continue;
        resumable.add(media);
        try { pause.call(media); } catch (error) { resumable.delete(media); }
      }
      say(true);
    } else if (event.data === prefix + "$PLAY") {
      for (const media of Array.from(resumable)) { try { play.call(media).catch(() => {}); } catch (error) {} }
      resumable.clear();
      say();
    }
  });
  addEventListener("pagehide", () => { sounding.clear(); resumable.clear(); say(); });
  addEventListener("pageshow", (event) => { if (event.persisted) say(true); });
})();
""".trim()
    }
}
