import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import v8 from "node:v8";
import vm from "node:vm";

const source = join(dirname(fileURLToPath(import.meta.url)), "../../../packages/phone/ios/ArdiaKit/Sources/ArdiaBrowser/Web/PageMedia.swift");
const script = readFileSync(source, "utf8").split('static let body = #"""\n')[1].split('\n  """#')[0].replaceAll("__ARDIA_MEDIA_KEEPS_PLAYING__", "true").replaceAll("__ARDIA_MEDIA_PAUSED_HOLD_MS__", "600000");

v8.setFlagsFromString("--expose-gc");
const collect = vm.runInNewContext("gc");

function page() {
  const timers = [];
  let clock = 0;
  const sent = [];
  class Event {
    constructor(type, options = {}) {
      this.type = type;
      Object.assign(this, options);
    }
    stopImmediatePropagation() {
      this.stopped = true;
    }
  }
  class Target {
    constructor() {
      this.listeners = new Map();
    }
    addEventListener(name, listener) {
      this.listeners.set(name, [...(this.listeners.get(name) ?? []), listener]);
    }
    dispatchEvent(event) {
      if (!event.target) event.target = this;
      for (const listener of this.listeners.get(event.type) ?? []) {
        listener(event);
        if (event.stopped) break;
      }
      return true;
    }
  }
  class Document extends Target {
    get hidden() {
      return true;
    }
    get visibilityState() {
      return "hidden";
    }
    get baseURI() {
      return "https://media.example/";
    }
  }
  class Media extends Target {
    constructor(duration = 120) {
      super();
      this.stopped = true;
      this.length = duration;
      this.isConnected = true;
    }
    get paused() {
      return this.stopped;
    }
    get ended() {
      return false;
    }
    get muted() {
      return false;
    }
    get volume() {
      return 1;
    }
    get currentTime() {
      return 0;
    }
    get duration() {
      return this.length;
    }
    get playbackRate() {
      return 1;
    }
    play() {
      this.stopped = false;
      this.dispatchEvent(new Event("play"));
      this.dispatchEvent(new Event("playing"));
      return Promise.resolve();
    }
    pause() {
      this.stopped = true;
      this.dispatchEvent(new Event("pause"));
    }
  }
  class Video extends Media {}
  const document = new Document();
  const window = new Target();
  window.webkit = { messageHandlers: { ardiaMedia: { postMessage: (body) => sent.push({ ...body }) } } };
  window.HTMLMediaElement = Media;
  const context = vm.createContext({ window, document, Document, HTMLMediaElement: Media, HTMLVideoElement: Video, navigator: {}, console, Event, URL, queueMicrotask, Math, JSON, Map, Set, WeakMap, WeakSet, Object, Array, Number, String, isFinite, setTimeout: (run, delay = 0) => timers.push({ run, at: clock + delay }), Date: class extends Date {
    static now() {
      return clock;
    }
  } });
  vm.runInContext(script, context);
  const flush = (ms = 0) => {
    const end = clock + ms;
    for (let guard = 0; guard < 10_000; guard += 1) {
      timers.sort((a, b) => a.at - b.at);
      if (!timers.length || timers[0].at > end) break;
      const next = timers.shift();
      clock = next.at;
      next.run();
    }
    clock = end;
  };
  return { Media, flush, sent };
}

async function retained(refs) {
  let alive = refs.length;
  for (let pass = 0; pass < 8 && alive > 0; pass += 1) {
    await new Promise(setImmediate);
    collect({ type: "major", execution: "sync" });
    alive = refs.filter((ref) => ref.deref()).length;
  }
  return alive;
}

test("a burst of long sounds that all stop leaves at most the 8 listed and the current one held, with no new play needed", async () => {
  const { Media, flush } = page();
  let burst = Array.from({ length: 100 }, () => new Media());
  for (const one of burst) {
    one.play();
    flush();
  }
  for (const one of burst) one.pause();
  flush();
  const refs = burst.map((one) => new WeakRef(one));
  burst = null;
  const alive = await retained(refs);
  assert.ok(alive <= 9, `${alive} of 100 still held`);
});

test("long sounds still playing are all kept, however many short ones come after", async () => {
  const { Media, flush, sent } = page();
  const playing = Array.from({ length: 10 }, () => new Media());
  for (const one of playing) {
    one.play();
    flush();
  }
  for (let ding = 0; ding < 20; ding += 1) {
    const short = new Media(1);
    short.play();
    flush();
    short.pause();
    flush();
  }
  playing.at(-1).pause();
  flush();
  assert.equal(sent.filter((body) => body.type === "media").at(-1).state, "playing");
});
