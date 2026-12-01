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
  class MediaKeyStatusMap { forEach() {} }
  class MediaKeySession extends EventTarget {
    update() { return Promise.reject(new Error("licence refused")); }
    get keyStatuses() { return new MediaKeyStatusMap(); }
  }
  class MediaKeys { createSession() { return new MediaKeySession(); } }
  class MediaKeySystemAccess {
    constructor(keySystem) { this._keySystem = keySystem; }
    get keySystem() { return this._keySystem; }
    createMediaKeys() { return Promise.resolve(new MediaKeys()); }
  }
  const media = [];
  const denied = new Set(["com.widevine.alpha"]);
  class Navigator {
    requestMediaKeySystemAccess(keySystem) {
      return denied.has(keySystem) ? Promise.reject(new Error("NotSupportedError")) : Promise.resolve(new MediaKeySystemAccess(keySystem));
    }
  }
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
  const base = { document, navigator, Navigator, HTMLMediaElement, Node, EventTarget, MediaKeySystemAccess, MediaKeys, MediaKeySession, MediaKeyStatusMap, setTimeout, clearTimeout() {}, location: { protocol: "https:", href: "https://video.example/", hostname: "video.example", origin: "https://video.example" }, console };
  base.origin = "https://video.example";
  const fire = (type, target) => {
    for (const fn of listeners[type] ?? []) {
      try {
        fn({ type, target, isTrusted: true });
      } catch (e) {}
    }
  };
  const flush = async () => {
    for (let i = 0; i < 4; i++) await new Promise((r) => globalThis.setImmediate(r));
  };
  const probe = async (keySystem) => {
    navigator.requestMediaKeySystemAccess(keySystem, []).catch(() => {});
    await flush();
  };
  const keysFor = async (keySystem) => {
    const access = await navigator.requestMediaKeySystemAccess(keySystem, []);
    const keys = await access.createMediaKeys();
    await flush();
    return keys;
  };
  const failLicence = async (keys) => {
    keys.createSession().update(new Uint8Array(1)).catch(() => {});
    await flush();
  };
  const page = { media, fire, advance, flush, probe, keysFor, failLicence, now: () => now, drm: () => posted.filter((m) => m.kind === "drm") };
  base.addEventListener = (type, fn) => (listeners["window:" + type] ??= []).push(fn);
  base.removeEventListener = () => {};
  const ctx = new Proxy(base, { get: (t, k) => (k in t ? t[k] : typeof k === "string" && /^[A-Z]/.test(k) && k in globalThis ? globalThis[k] : (t[k] = stub())), has: (t, k) => k in t || typeof k === "string" });
  base.window = base.self = base.top = base.parent = base.globalThis = ctx;
  const make = runInNewContext(source, ctx);
  make((kind, data) => posted.push({ kind, data }));
  return steps(page, (o) => new HTMLMediaElement(o));
}
const verdict = (page) => {
  const sent = page.drm();
  if (sent.length > 1) return "reported twice";
  if (!sent.length) return "quiet";
  return JSON.parse(sent[0].data).afterStart ? "reported after start" : "reported";
};
const startedAt = (t) => ({ paused: false, readyState: 4, currentTime: t, played: playedUntil(t) });
const licenceFails = (story, activated = true) =>
  run(async (page, video) => {
    const failing = await page.keysFor("com.apple.fps.1_0");
    const other = await page.keysFor("com.apple.fps.1_0");
    const v = video({ ...startedAt(3), mediaKeys: failing });
    page.media.push(v);
    page.fire("play", v);
    page.advance(1000);
    await story(page, v, { failing, other });
    return verdict(page);
  }, activated);
const failThen = (during) => async (page, v, keys) => {
  await page.failLicence(keys.failing);
  page.advance(2000);
  during?.(v, keys);
  page.advance(13000);
};
const out = {};
out.frozen_after_start = await licenceFails(failThen());
out.frozen_after_start_without_activation = await licenceFails(failThen(), false);
out.still_playing = await licenceFails(async (page, v, keys) => {
  await page.failLicence(keys.failing);
  for (let t = 4; t < 40; t += 1) {
    v.currentTime = t;
    page.advance(1000);
  }
});
out.seeked_back_and_playing = await licenceFails(async (page, v, keys) => {
  await page.failLicence(keys.failing);
  for (let t = 1; t < 30; t += 1) {
    v.currentTime = t;
    page.advance(1000);
  }
});
out.paused_after_failure = await licenceFails(failThen((v) => (v.paused = true)));
out.last_frames_then_frozen = await licenceFails(failThen((v) => (v.currentTime = 4)));
out.keys_replaced_during_grace = await licenceFails(failThen((v, keys) => (v.mediaKeys = keys.other)));
out.another_instance_of_the_same_system_fails = await run(async (page, video) => {
  const failing = await page.keysFor("com.apple.fps.1_0");
  const mine = await page.keysFor("com.apple.fps.1_0");
  const v = video({ ...startedAt(3), mediaKeys: mine });
  page.media.push(v);
  page.fire("play", v);
  page.advance(1000);
  await page.failLicence(failing);
  page.advance(2000);
  v.readyState = 1;
  page.advance(13000);
  return verdict(page);
});
out.other_systems_keys_stall_after_a_refused_probe = await run(async (page, video) => {
  const v = video({ ...startedAt(3), mediaKeys: await page.keysFor("com.apple.fps.1_0") });
  page.media.push(v);
  page.fire("play", v);
  page.advance(1000);
  await page.probe("com.widevine.alpha");
  page.advance(15000);
  return verdict(page);
});
out.never_started = await run(async (page, video) => {
  const v = video({ paused: false, readyState: 1, currentTime: 0 });
  page.media.push(v);
  page.fire("play", v);
  page.advance(1000);
  await page.probe("com.widevine.alpha");
  page.advance(6000);
  return verdict(page);
});
out.no_media = await run(async (page) => {
  await page.probe("com.widevine.alpha");
  page.advance(6000);
  return verdict(page);
});
out.clear_video_drained_after_a_refused_probe = await run(async (page, video) => {
  const v = video(startedAt(3));
  page.media.push(v);
  page.fire("play", v);
  page.advance(1000);
  await page.probe("com.widevine.alpha");
  page.advance(2000);
  v.readyState = 1;
  page.advance(6000);
  return verdict(page);
});
process.stdout.write(JSON.stringify(out));
