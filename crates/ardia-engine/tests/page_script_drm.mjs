import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
const source = readFileSync(process.argv[2], "utf8");
const stub = () => {
  const fn = function () {};
  const made = {};
  return new Proxy(fn, {
    get: (t, k) => {
      if (k === Symbol.toPrimitive) return () => "";
      if (typeof k === "symbol") return t[k];
      if (k === "then") return undefined;
      return k in made ? made[k] : (made[k] = stub());
    },
    set: (t, k, v) => ((made[k] = v), true),
    defineProperty: (t, k, d) => ((made[k] = d.value ?? (d.get ? d.get() : undefined)), true),
    apply: () => stub(),
    construct: () => stub(),
  });
};
const playedUntil = (end) => ({ length: end > 0 ? 1 : 0, end: () => end });
function run(steps, activated = true) {
  let now = 0;
  const timers = [];
  const setTimeout = (fn, ms = 0) => timers.push({ at: now + ms, fn }) && timers.length;
  const advance = (ms) => {
    const end = now + ms;
    for (;;) {
      timers.sort((a, b) => a.at - b.at);
      const next = timers[0];
      if (!next || next.at > end) break;
      timers.shift();
      now = next.at;
      next.fn();
    }
    now = end;
  };
  const listeners = {};
  class EventTarget { addEventListener() {} removeEventListener() {} }
  class Node extends EventTarget { get isConnected() { return true; } }
  class HTMLMediaElement extends Node {
    constructor(o) { super(); Object.assign(this, { paused: true, ended: false, readyState: 0, currentTime: 0, mediaKeys: null, error: null, played: playedUntil(0) }, o); }
    play() {}
    pause() {}
  }
  Object.defineProperty(HTMLMediaElement.prototype, "paused", { get() { return this._p ?? true; }, set(v) { this._p = v; }, configurable: true });
  const media = [];
  let refuse;
  class Navigator { requestMediaKeySystemAccess() { return new Promise((_, reject) => (refuse = reject)); } }
  const navigator = new Navigator();
  navigator.userActivation = { isActive: activated };
  const document = {
    readyState: "complete",
    addEventListener: (type, fn) => (listeners[type] ??= []).push(fn),
    removeEventListener() {},
    querySelectorAll: (s) => (/video|audio/.test(s) ? media.slice() : []),
    documentElement: stub(),
    body: stub(),
  };
  const posted = [];
  const base = { document, navigator, Navigator, HTMLMediaElement, Node, EventTarget, setTimeout, clearTimeout() {}, location: { protocol: "https:", href: "https://video.example/", hostname: "video.example", origin: "https://video.example" }, console };
  base.origin = "https://video.example";
  const fire = (type, target) => {
    for (const fn of listeners[type] ?? []) {
      try {
        fn({ type, target, isTrusted: true });
      } catch (e) {}
    }
  };
  const flush = () => new Promise((r) => globalThis.setImmediate(r));
  const ask = (keySystem) => navigator.requestMediaKeySystemAccess(keySystem, []);
  const page = { ask, media, fire, advance, flush, refuseAccess: () => refuse(new Error("NotSupportedError")), drm: () => posted.filter((m) => m.kind === "drm") };
  base.addEventListener = (type, fn) => (listeners["window:" + type] ??= []).push(fn);
  base.removeEventListener = () => {};
  const ctx = new Proxy(base, { get: (t, k) => (k in t ? t[k] : typeof k === "string" && /^[A-Z]/.test(k) && k in globalThis ? globalThis[k] : (t[k] = stub())), has: (t, k) => k in t || typeof k === "string" });
  base.window = base.self = base.top = base.parent = base.globalThis = ctx;
  const make = runInNewContext(source, ctx);
  make((kind, data) => posted.push({ kind, data }));
  return steps(page, (o) => new HTMLMediaElement(o));
}
const scenario = async (setup) =>
  run(async (page, video) => {
    const v = video(setup.video);
    if (setup.video) {
      page.media.push(v);
      page.fire("play", v);
    }
    page.advance(1000);
    page.ask("com.widevine.alpha");
    page.refuseAccess();
    await page.flush();
    page.advance(2000);
    setup.then?.(v);
    page.advance(4000);
    const sent = page.drm();
    if (sent.length > 1) return "reported twice";
    if (!sent.length) return "quiet";
    return JSON.parse(sent[0].data).afterStart ? "reported after start" : "reported";
  }, setup.activated ?? true);
const out = {};
const protectedPlaying = { paused: false, readyState: 4, currentTime: 3, mediaKeys: {}, played: playedUntil(3) };
const clearPlaying = { paused: false, readyState: 4, currentTime: 3, played: playedUntil(3) };
out.frozen_after_start = await scenario({ video: protectedPlaying });
out.still_playing = await scenario({ video: protectedPlaying, then: (v) => (v.currentTime = 6) });
out.seeked_back_and_playing = await scenario({ video: { ...protectedPlaying, currentTime: 40, played: playedUntil(40) }, then: (v) => (v.currentTime = 11) });
out.paused_after_refusal = await scenario({ video: protectedPlaying, then: (v) => (v.paused = true) });
out.clear_video_buffering_after_a_refused_probe = await scenario({ video: clearPlaying });
out.never_started = await scenario({ video: { paused: false, readyState: 1, currentTime: 0 } });
out.no_media = await scenario({});
out.frozen_after_start_without_activation = await scenario({ video: protectedPlaying, activated: false });
out.still_playing_without_activation = await scenario({ video: protectedPlaying, activated: false, then: (v) => (v.currentTime = 6) });
out.clear_video_buffering_without_activation = await scenario({ video: clearPlaying, activated: false });
process.stdout.write(JSON.stringify(out));
