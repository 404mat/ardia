package com.ardia.browser

internal class PageSound<F : Any>(private val tell: (F, String) -> Unit, private val changed: () -> Unit) {
    private val soundingFrames = HashSet<F>()

    val isSounding: Boolean get() = soundingFrames.isNotEmpty()

    fun heard(data: String?, frame: F): Boolean {
        if (data == null || !data.startsWith(PREFIX)) return false
        val before = isSounding
        when (data.removePrefix(PREFIX)) {
            SOUNDING -> soundingFrames.add(frame)
            QUIET -> soundingFrames.remove(frame)
        }
        if (isSounding != before) changed()
        return true
    }

    fun pause() {
        for (frame in soundingFrames.toList()) runCatching { tell(frame, PREFIX + PAUSE) }
    }

    fun reset() {
        if (soundingFrames.isEmpty()) return
        soundingFrames.clear()
        changed()
    }

    companion object {
        const val PREFIX = "sound:"
        private const val SOUNDING = "1"
        private const val QUIET = "0"
        private const val PAUSE = "pause"
        private const val RECHECK_MILLIS = 5_000

        val script: String = """
(() => {
  if (window.__ardiaSound || typeof ardiaPage === "undefined" || typeof HTMLMediaElement === "undefined") return;
  Object.defineProperty(window, "__ardiaSound", { value: true });
  const bridge = ardiaPage;
  const prefix = "$PREFIX";
  const watched = new WeakSet();
  const sounding = new Set();
  let said = false;
  let recheck = 0;
  const audible = (media) => !media.paused && !media.ended && !media.muted && media.volume > 0;
  const say = () => {
    for (const media of Array.from(sounding)) if (!audible(media)) sounding.delete(media);
    const now = sounding.size > 0;
    if (now && !recheck) recheck = setInterval(say, $RECHECK_MILLIS);
    if (!now && recheck) { clearInterval(recheck); recheck = 0; }
    if (now === said) return;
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
    for (const name of names) media.addEventListener(name, heard);
  };
  for (const name of names) document.addEventListener(name, heard, true);
  const play = HTMLMediaElement.prototype.play;
  HTMLMediaElement.prototype.play = function () { try { watch(this); } catch (error) {} return play.apply(this, arguments); };
  bridge.addEventListener("message", (event) => {
    if (event.data !== prefix + "$PAUSE") return;
    for (const media of Array.from(sounding)) { try { media.pause(); } catch (error) {} }
    say();
  });
  addEventListener("pagehide", () => { sounding.clear(); say(); });
})();
""".trim()
    }
}
