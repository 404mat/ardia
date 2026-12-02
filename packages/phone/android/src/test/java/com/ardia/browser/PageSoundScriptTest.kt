package com.ardia.browser

import java.io.File
import java.util.concurrent.TimeUnit
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.BeforeClass
import org.junit.Test

class PageSoundScriptTest {
    companion object {
        private lateinit var seen: JSONObject

        private val driver = """
const vm = require("vm");
const fs = require("fs");
const posted = [];
const bridgeListeners = [];
const documentListeners = {};
const windowListeners = {};
const intervals = new Map();
let intervalIds = 0;
let clock = 1000;
let wallClockAhead = 0;
class EventTarget {
  addEventListener(type, listener) { this.listeners = this.listeners || {}; (this.listeners[type] = this.listeners[type] || []).push(listener); }
}
class HTMLMediaElement extends EventTarget {
  constructor(attached) { super(); this.attached = attached; this.paused = true; this.ended = false; this.muted = false; this.volume = 1; this.error = null; this.readyState = 4; this.pauses = 0; this.plays = 0; this.listeners = {}; }
  fire(type) {
    const event = { type, target: this };
    if (this.attached) for (const listener of documentListeners[type] || []) listener(event);
    for (const listener of this.listeners[type] || []) listener(event);
  }
  play() { this.plays++; this.paused = false; this.fire("play"); this.fire("playing"); return Promise.resolve(); }
  pause() { this.pauses++; this.paused = true; this.fire("pause"); }
}
const context = {
  ardiaPage: { postMessage: (text) => posted.push(text), addEventListener: (type, listener) => bridgeListeners.push(listener) },
  HTMLMediaElement,
  EventTarget,
  document: Object.assign(new EventTarget(), { set listeners(value) {}, get listeners() { return documentListeners; } }),
  addEventListener: (type, listener) => { windowListeners[type] = listener; },
  setInterval: (run) => { intervals.set(++intervalIds, run); return intervalIds; },
  clearInterval: (id) => { intervals.delete(id); },
  Date: { now: () => clock + wallClockAhead },
  performance: { now: () => clock },
};
context.window = context;
vm.createContext(context);
const source = fs.readFileSync(process.argv[2], "utf8");
vm.runInContext(source, context);
vm.runInContext(source, context);
const tell = (text) => bridgeListeners.forEach((listener) => listener({ data: text }));
const tick = () => { for (const run of [...intervals.values()]) run(); };
const seen = {};
const page = new HTMLMediaElement(true);
const autoplayed = new HTMLMediaElement(true);
const detached = new HTMLMediaElement(false);
const quiet = new HTMLMediaElement(true);
quiet.muted = true;
context.HTMLMediaElement.prototype.play.call(quiet);
seen.mutedSaid = posted.length;
context.HTMLMediaElement.prototype.play.call(page);
seen.afterPlay = posted.slice();
context.HTMLMediaElement.prototype.play.call(detached);
seen.secondPlayerSaid = posted.length;
page.pause();
seen.oneStillPlays = posted.length;
detached.pause();
seen.afterBothPaused = posted.slice();
autoplayed.paused = false;
autoplayed.fire("playing");
seen.autoplayHeard = posted[posted.length - 1];
tell("sound:pause");
seen.pausedByNative = autoplayed.paused;
seen.afterNativePause = posted[posted.length - 1];
const playsBeforeAnythingElse = autoplayed.plays;
tell("sound:play");
tell("sound:1");
seen.nativeStartedPlayback = autoplayed.plays > playsBeforeAnythingElse || !autoplayed.paused;
seen.afterUnknownMessages = posted.length;
context.HTMLMediaElement.prototype.play.call(page);
seen.recheckRunning = intervals.size;
tick();
seen.recheckRepeated = posted[posted.length - 1];
seen.afterRepeat = posted.length;
page.paused = true;
tick();
seen.staleCleared = posted[posted.length - 1];
seen.recheckStopped = intervals.size;
context.HTMLMediaElement.prototype.play.call(page);
windowListeners.pagehide();
seen.hideSaid = posted[posted.length - 1];
seen.total = posted.length;
const broken = new HTMLMediaElement(true);
context.HTMLMediaElement.prototype.play.call(broken);
broken.error = { code: 3 };
broken.fire("error");
seen.brokenSaid = posted[posted.length - 1];
const finished = new HTMLMediaElement(true);
context.HTMLMediaElement.prototype.play.call(finished);
finished.ended = true;
tell("sound:pause");
seen.finishedPauses = finished.pauses;
seen.finishedSaid = posted[posted.length - 1];
const stream = new HTMLMediaElement(true);
stream.readyState = 0;
context.HTMLMediaElement.prototype.play.call(stream);
seen.loadingSaid = posted[posted.length - 1];
clock += 29000;
tick();
seen.stillLoadingSaid = posted[posted.length - 1];
clock += 2000;
tick();
seen.neverStartedSaid = posted[posted.length - 1];
stream.readyState = 4;
stream.fire("playing");
seen.startedLateSaid = posted[posted.length - 1];
stream.readyState = 2;
tick();
clock += 20000;
tick();
seen.bufferingSaid = posted[posted.length - 1];
stream.readyState = 4;
tick();
stream.readyState = 2;
tick();
clock += 20000;
tick();
seen.secondBufferingSaid = posted[posted.length - 1];
clock += 11000;
tick();
seen.stalledSaid = posted[posted.length - 1];
stream.pause();
context.HTMLMediaElement.prototype.play.call(stream);
seen.playedAgainSaid = posted[posted.length - 1];
stream.pause();
const setBack = new HTMLMediaElement(true);
setBack.readyState = 0;
context.HTMLMediaElement.prototype.play.call(setBack);
wallClockAhead -= 3600000;
clock += 31000;
tick();
seen.clockSetBackSaid = posted[posted.length - 1];
setBack.pause();
const setForward = new HTMLMediaElement(true);
setForward.readyState = 0;
context.HTMLMediaElement.prototype.play.call(setForward);
wallClockAhead += 7200000;
clock += 5000;
tick();
seen.clockSetForwardSaid = posted[posted.length - 1];
setForward.pause();
const muffled = new HTMLMediaElement(true);
muffled.readyState = 2;
context.HTMLMediaElement.prototype.play.call(muffled);
clock += 29000;
tick();
muffled.muted = true;
muffled.fire("volumechange");
seen.mutedWhileBufferingSaid = posted[posted.length - 1];
muffled.readyState = 4;
muffled.fire("playing");
muffled.readyState = 2;
muffled.fire("waiting");
clock += 2000;
muffled.muted = false;
muffled.fire("volumechange");
seen.unmutedInANewStallSaid = posted[posted.length - 1];
muffled.pause();
const resting = new HTMLMediaElement(true);
resting.readyState = 2;
resting.fire("volumechange");
clock += 60000;
context.HTMLMediaElement.prototype.play.call(resting);
seen.playedAfterALongRestSaid = posted[posted.length - 1];
resting.pause();
console.log(JSON.stringify(seen));
""".trimIndent()

        @BeforeClass
        @JvmStatic
        fun runScript() {
            val folder = kotlin.io.path.createTempDirectory("page-sound-script").toFile()
            try {
                val script = File(folder, "script.js").apply { writeText(PageSound.script) }
                val drive = File(folder, "drive.js").apply { writeText(driver) }
                val process = ProcessBuilder("node", drive.absolutePath, script.absolutePath).redirectErrorStream(true).start()
                val output = process.inputStream.bufferedReader().readText()
                assertTrue("node finished", process.waitFor(30, TimeUnit.SECONDS))
                assertEquals(output, 0, process.exitValue())
                seen = JSONObject(output.trim().lines().last())
            } finally {
                folder.deleteRecursively()
            }
        }
    }

    @Test
    fun aMutedPlayerIsNotSound() {
        assertEquals(0, seen.getInt("mutedSaid"))
    }

    @Test
    fun thePageSaysOnceWhenSoundStartsAndOnceWhenTheLastPlayerStops() {
        assertEquals("[\"sound:1\"]", seen.getJSONArray("afterPlay").toString())
        assertEquals(1, seen.getInt("secondPlayerSaid"))
        assertEquals(1, seen.getInt("oneStillPlays"))
        assertEquals("[\"sound:1\",\"sound:0\"]", seen.getJSONArray("afterBothPaused").toString())
    }

    @Test
    fun anAutoplayedPlayerInThePageIsHeardWithoutCallingPlay() {
        assertEquals("sound:1", seen.getString("autoplayHeard"))
    }

    @Test
    fun nativePausesWhatPlaysAndThePageSaysItIsQuiet() {
        assertTrue(seen.getBoolean("pausedByNative"))
        assertEquals("sound:0", seen.getString("afterNativePause"))
    }

    @Test
    fun nothingNativeSendsCanStartPlayback() {
        assertFalse(seen.getBoolean("nativeStartedPlayback"))
        assertEquals(5, seen.getInt("afterUnknownMessages"))
    }

    @Test
    fun aPlayerThatFailedIsNotSound() {
        assertEquals("sound:0", seen.getString("brokenSaid"))
    }

    @Test
    fun aPlayerThatJustEndedIsNotPaused() {
        assertEquals(0, seen.getInt("finishedPauses"))
        assertEquals("sound:0", seen.getString("finishedSaid"))
    }

    @Test
    fun aPlayingPageRepeatsItsReport() {
        assertEquals("sound:1", seen.getString("recheckRepeated"))
        assertEquals(7, seen.getInt("afterRepeat"))
    }

    @Test
    fun aPlayerStillLoadingCountsAsSoundForHalfAMinuteOnly() {
        assertEquals("sound:1", seen.getString("loadingSaid"))
        assertEquals("sound:1", seen.getString("stillLoadingSaid"))
        assertEquals("sound:0", seen.getString("neverStartedSaid"))
        assertEquals("sound:1", seen.getString("startedLateSaid"))
    }

    @Test
    fun bufferingKeepsThePageSoundingUntilItHasLastedHalfAMinute() {
        assertEquals("sound:1", seen.getString("bufferingSaid"))
        assertEquals("sound:1", seen.getString("secondBufferingSaid"))
        assertEquals("sound:0", seen.getString("stalledSaid"))
        assertEquals("sound:1", seen.getString("playedAgainSaid"))
    }

    @Test
    fun theBufferingAllowanceIgnoresTheWallClock() {
        assertEquals("sound:0", seen.getString("clockSetBackSaid"))
        assertEquals("sound:1", seen.getString("clockSetForwardSaid"))
    }

    @Test
    fun aStallAfterARecoveryWhileMutedGetsItsOwnAllowance() {
        assertEquals("sound:0", seen.getString("mutedWhileBufferingSaid"))
        assertEquals("sound:1", seen.getString("unmutedInANewStallSaid"))
        assertEquals("sound:1", seen.getString("playedAfterALongRestSaid"))
    }

    @Test
    fun aPlayerThatStoppedSilentlyIsDroppedOnTheNextRecheck() {
        assertEquals(1, seen.getInt("recheckRunning"))
        assertEquals("sound:0", seen.getString("staleCleared"))
        assertEquals(0, seen.getInt("recheckStopped"))
    }

    @Test
    fun leavingThePageSaysItIsQuiet() {
        assertEquals("sound:0", seen.getString("hideSaid"))
        assertEquals(10, seen.getInt("total"))
    }
}
