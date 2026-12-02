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
  constructor(attached) { super(); this.attached = attached; this.paused = true; this.ended = false; this.muted = false; this.volume = 1; this.error = null; this.readyState = 4; this.currentTime = 0; this.pauses = 0; this.plays = 0; this.listeners = {}; }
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
const start = (media) => context.HTMLMediaElement.prototype.play.call(media);
const last = () => posted[posted.length - 1];
const pass = (seconds, ...moving) => {
  for (let passed = 0; passed < seconds; passed += 5) {
    clock += 5000;
    for (const media of moving) media.currentTime += 5;
    tick();
  }
};
const player = (attached) => new HTMLMediaElement(attached !== false);
const seen = {};
const page = player();
const autoplayed = player();
const detached = player(false);
const quiet = player();
quiet.muted = true;
start(quiet);
seen.mutedSaid = posted.length;
quiet.pause();
start(page);
seen.afterPlay = posted.slice();
start(detached);
seen.secondPlayerSaid = posted.length;
page.pause();
seen.oneStillPlays = posted.length;
detached.pause();
seen.afterBothPaused = posted.slice();
autoplayed.paused = false;
autoplayed.fire("playing");
seen.autoplayHeard = last();
tell("sound:pause");
seen.pausedByNative = autoplayed.paused;
seen.afterNativePause = last();
const playsBeforeAnythingElse = autoplayed.plays;
tell("sound:play");
tell("sound:1");
seen.nativeStartedPlayback = autoplayed.plays > playsBeforeAnythingElse || !autoplayed.paused;
seen.afterUnknownMessages = posted.length;
start(page);
seen.recheckRunning = intervals.size;
tick();
seen.recheckRepeated = last();
seen.afterRepeat = posted.length;
page.paused = true;
tick();
seen.staleCleared = last();
seen.recheckStopped = intervals.size;
page.paused = false;
start(page);
windowListeners.pagehide();
seen.hideSaid = last();
seen.total = posted.length;
seen.recheckAfterHide = intervals.size;
page.pause();
const broken = player();
start(broken);
broken.error = { code: 3 };
broken.fire("error");
seen.brokenSaid = last();
const finished = player();
start(finished);
finished.ended = true;
tell("sound:pause");
seen.finishedPauses = finished.pauses;
seen.finishedSaid = last();
const stream = player();
start(stream);
seen.loadingSaid = last();
pass(25);
seen.stillLoadingSaid = last();
pass(10);
seen.neverStartedSaid = last();
const saidWhileStalled = posted.length;
pass(30);
seen.repeatedWhileStalled = posted.length - saidWhileStalled;
stream.currentTime = 1;
tick();
seen.startedLateSaid = last();
pass(20);
seen.bufferingSaid = last();
pass(5, stream);
pass(20);
seen.secondBufferingSaid = last();
pass(15);
seen.stalledSaid = last();
stream.pause();
start(stream);
seen.playedAgainSaid = last();
stream.pause();
const frozen = player();
start(frozen);
for (let beat = 0; beat < 7; beat++) {
  clock += 5000;
  frozen.readyState = 2;
  frozen.fire("waiting");
  frozen.readyState = 4;
  frozen.fire("canplay");
  frozen.fire("playing");
  tick();
}
seen.frozenSaid = last();
frozen.pause();
const setBack = player();
start(setBack);
wallClockAhead -= 3600000;
pass(35);
seen.clockSetBackSaid = last();
setBack.pause();
const setForward = player();
start(setForward);
wallClockAhead += 7200000;
pass(5);
seen.clockSetForwardSaid = last();
setForward.pause();
const muffled = player();
start(muffled);
pass(40, muffled);
seen.longPlayingSaid = last();
muffled.muted = true;
muffled.fire("volumechange");
seen.mutedWhilePlayingSaid = last();
pass(40, muffled);
muffled.muted = false;
muffled.fire("volumechange");
seen.unmutedWhilePlayingSaid = last();
muffled.volume = 0;
muffled.fire("volumechange");
pass(40);
muffled.volume = 1;
muffled.fire("volumechange");
seen.turnedUpWhileStalledSaid = last();
muffled.currentTime += 1;
tick();
seen.recoveredSaid = last();
muffled.pause();
const lapsed = player();
const hushed = player();
hushed.muted = true;
start(hushed);
start(lapsed);
pass(35, hushed);
seen.lapsedSaid = last();
tell("sound:pause");
seen.lapsedPauses = lapsed.pauses;
seen.hushedPauses = hushed.pauses;
hushed.pause();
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
    fun aPlayerWhosePositionNeverMovesCountsAsSoundForHalfAMinuteOnly() {
        assertEquals("sound:1", seen.getString("loadingSaid"))
        assertEquals("sound:1", seen.getString("stillLoadingSaid"))
        assertEquals("sound:0", seen.getString("neverStartedSaid"))
        assertEquals(0, seen.getInt("repeatedWhileStalled"))
        assertEquals("sound:1", seen.getString("startedLateSaid"))
    }

    @Test
    fun aStallKeepsThePageSoundingUntilItHasLastedHalfAMinute() {
        assertEquals("sound:1", seen.getString("bufferingSaid"))
        assertEquals("sound:1", seen.getString("secondBufferingSaid"))
        assertEquals("sound:0", seen.getString("stalledSaid"))
        assertEquals("sound:1", seen.getString("playedAgainSaid"))
    }

    @Test
    fun aPlayerThatKeepsSayingItPlaysWithoutMovingIsNotSound() {
        assertEquals("sound:0", seen.getString("frozenSaid"))
    }

    @Test
    fun theStallAllowanceIgnoresTheWallClock() {
        assertEquals("sound:0", seen.getString("clockSetBackSaid"))
        assertEquals("sound:1", seen.getString("clockSetForwardSaid"))
    }

    @Test
    fun mutingAndUnmutingFollowWhetherThePlayerIsMoving() {
        assertEquals("sound:1", seen.getString("longPlayingSaid"))
        assertEquals("sound:0", seen.getString("mutedWhilePlayingSaid"))
        assertEquals("sound:1", seen.getString("unmutedWhilePlayingSaid"))
        assertEquals("sound:0", seen.getString("turnedUpWhileStalledSaid"))
        assertEquals("sound:1", seen.getString("recoveredSaid"))
    }

    @Test
    fun nativePauseReachesAStalledPlayerButNotAMutedOne() {
        assertEquals("sound:0", seen.getString("lapsedSaid"))
        assertEquals(1, seen.getInt("lapsedPauses"))
        assertEquals(0, seen.getInt("hushedPauses"))
    }

    @Test
    fun aPlayerThatStoppedSilentlyIsDroppedOnTheNextRecheck() {
        assertEquals(1, seen.getInt("recheckRunning"))
        assertEquals("sound:0", seen.getString("staleCleared"))
        assertEquals(0, seen.getInt("recheckStopped"))
    }

    @Test
    fun leavingThePageSaysItIsQuietAndStopsChecking() {
        assertEquals("sound:0", seen.getString("hideSaid"))
        assertEquals(10, seen.getInt("total"))
        assertEquals(0, seen.getInt("recheckAfterHide"))
    }
}
