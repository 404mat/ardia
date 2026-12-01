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
  class EventTarget {
    addEventListener(type, fn) {
      ((this._listeners ??= {})[type] ??= []).push(fn);
    }
    removeEventListener() {}
    dispatchEvent(event) {
      for (const fn of this._listeners?.[event.type] ?? []) fn.call(this, { ...event, target: this });
      return true;
    }
  }
  class Node extends EventTarget { get isConnected() { return true; } }
  class HTMLMediaElement extends Node {
    constructor(o) { super(); Object.assign(this, { paused: true, ended: false, readyState: 0, currentTime: 0, currentSrc: "https://video.example/a.mp4", mediaKeys: null, error: null, played: playedUntil(0) }, o); }
    play() {}
    pause() {}
  }
  Object.defineProperty(HTMLMediaElement.prototype, "paused", { get() { return this._p ?? true; }, set(v) { this._p = v; }, configurable: true });
  class MediaKeyStatusMap {
    constructor(statuses) { this._statuses = statuses; }
    forEach(fn) { for (const s of this._statuses) fn(s); }
  }
  class MediaKeySession extends EventTarget {
    constructor() { super(); this._statuses = []; this.licenceOk = false; }
    update() { return this.licenceOk ? Promise.resolve() : Promise.reject(new Error("licence refused")); }
    get keyStatuses() { return new MediaKeyStatusMap(this._statuses); }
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
  const base = { document, navigator, Navigator, HTMLMediaElement, Node, EventTarget, MediaKeySystemAccess, MediaKeys, MediaKeySession, MediaKeyStatusMap, WeakRef, setTimeout, clearTimeout() {}, location: { protocol: "https:", href: "https://video.example/", hostname: "video.example", origin: "https://video.example" }, console };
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
  const keysFor = async (keySystem = "com.apple.fps.1_0") => {
    const access = await navigator.requestMediaKeySystemAccess(keySystem, []);
    const keys = await access.createMediaKeys();
    await flush();
    return keys;
  };
  const sessionOn = (keys) => keys.createSession();
  const licence = async (session, ok) => {
    session.licenceOk = ok;
    session.update(new Uint8Array(1)).catch(() => {});
    await flush();
  };
  const keyStatus = (session, status) => {
    session._statuses = [status];
    session.dispatchEvent({ type: "keystatuseschange" });
  };
  const page = { media, fire, advance, flush, probe, keysFor, sessionOn, licence, keyStatus, drm: () => posted.filter((m) => m.kind === "drm") };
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
const playing = (t) => ({ paused: false, readyState: 4, currentTime: t, played: playedUntil(t) });
const protectedVideo = async (page, video, state, keys) => {
  const v = video({ ...state, mediaKeys: keys });
  page.media.push(v);
  page.fire("play", v);
  return v;
};
const play = (v, page, seconds, from = v.currentTime) => {
  for (let s = 1; s <= seconds; s++) {
    v.currentTime = from + s;
    v.played = playedUntil(v.currentTime);
    page.advance(1000);
  }
};
const cases = {
  frozen_after_start: async (page, video) => {
    const keys = await page.keysFor();
    const v = await protectedVideo(page, video, playing(3), keys);
    page.advance(1000);
    await page.licence(page.sessionOn(keys), false);
    page.advance(12000);
  },
  frozen_after_start_by_key_status: async (page, video) => {
    const keys = await page.keysFor();
    const session = page.sessionOn(keys);
    const v = await protectedVideo(page, video, playing(3), keys);
    page.advance(1000);
    page.keyStatus(session, "output-restricted");
    page.advance(12000);
  },
  still_playing: async (page, video) => {
    const keys = await page.keysFor();
    const v = await protectedVideo(page, video, playing(3), keys);
    await page.licence(page.sessionOn(keys), false);
    play(v, page, 40);
  },
  seeked_back_and_playing: async (page, video) => {
    const keys = await page.keysFor();
    const v = await protectedVideo(page, video, playing(40), keys);
    await page.licence(page.sessionOn(keys), false);
    play(v, page, 40, 1);
  },
  paused_after_failure: async (page, video) => {
    const keys = await page.keysFor();
    const v = await protectedVideo(page, video, playing(3), keys);
    await page.licence(page.sessionOn(keys), false);
    v.paused = true;
    page.advance(30000);
  },
  paused_failure_then_resumes_into_a_stall: async (page, video) => {
    const keys = await page.keysFor();
    const v = await protectedVideo(page, video, { ...playing(3), paused: true }, keys);
    await page.licence(page.sessionOn(keys), false);
    page.advance(20000);
    v.paused = false;
    page.advance(12000);
  },
  failure_before_first_frame_then_a_second_of_frames: async (page, video) => {
    const keys = await page.keysFor();
    const v = await protectedVideo(page, video, { paused: false, readyState: 1, currentTime: 0 }, keys);
    await page.licence(page.sessionOn(keys), false);
    play(v, page, 1);
    page.fire("waitingforkey", v);
    page.advance(12000);
  },
  last_frames_then_frozen: async (page, video) => {
    const keys = await page.keysFor();
    const v = await protectedVideo(page, video, playing(3), keys);
    await page.licence(page.sessionOn(keys), false);
    play(v, page, 2);
    page.advance(12000);
  },
  keys_replaced: async (page, video) => {
    const keys = await page.keysFor();
    const fresh = await page.keysFor();
    const v = await protectedVideo(page, video, playing(3), keys);
    await page.licence(page.sessionOn(keys), false);
    v.mediaKeys = fresh;
    page.advance(20000);
  },
  retry_succeeds: async (page, video) => {
    const keys = await page.keysFor();
    const session = page.sessionOn(keys);
    const v = await protectedVideo(page, video, playing(3), keys);
    await page.licence(session, false);
    play(v, page, 2);
    await page.licence(session, true);
    page.advance(20000);
  },
  fresh_failure_near_the_end_of_a_watch: async (page, video) => {
    const keys = await page.keysFor();
    const session = page.sessionOn(keys);
    const v = await protectedVideo(page, video, playing(3), keys);
    await page.licence(session, false);
    play(v, page, 28);
    await page.licence(session, false);
    page.advance(15000);
  },
  source_changed: async (page, video) => {
    const keys = await page.keysFor();
    const v = await protectedVideo(page, video, playing(3), keys);
    await page.licence(page.sessionOn(keys), false);
    v.currentSrc = "https://video.example/b.mp4";
    page.advance(20000);
  },
  unused_session_fails_while_a_clear_video_stalls: async (page, video) => {
    const used = await page.keysFor();
    const unused = await page.keysFor();
    const healthy = await protectedVideo(page, video, playing(3), used);
    const clear = video({ paused: false, readyState: 1, currentTime: 0 });
    page.media.push(clear);
    page.fire("play", clear);
    await page.licence(page.sessionOn(unused), false);
    play(healthy, page, 20);
  },
  decode_error_on_unrelated_clear_media: async (page, video) => {
    const clear = video({ ...playing(3), error: { code: 3, message: "PIPELINE_ERROR_DECODE" } });
    page.media.push(clear);
    page.fire("play", clear);
    await page.probe("com.widevine.alpha");
    page.fire("error", clear);
    page.advance(12000);
  },
  another_instance_of_the_same_system_fails: async (page, video) => {
    const failing = await page.keysFor();
    const mine = await page.keysFor();
    const v = await protectedVideo(page, video, playing(3), mine);
    await page.licence(page.sessionOn(failing), false);
    v.readyState = 1;
    page.advance(20000);
  },
  other_systems_keys_stall_after_a_refused_probe: async (page, video) => {
    const v = await protectedVideo(page, video, playing(3), await page.keysFor());
    await page.probe("com.widevine.alpha");
    page.advance(20000);
  },
  clear_video_drained_after_a_refused_probe: async (page, video) => {
    const clear = video(playing(3));
    page.media.push(clear);
    page.fire("play", clear);
    await page.probe("com.widevine.alpha");
    clear.readyState = 1;
    page.advance(12000);
  },
  encrypted_video_without_keys_after_a_refused_probe: async (page, video) => {
    const v = video({ paused: false, readyState: 1, currentTime: 0 });
    page.media.push(v);
    page.fire("play", v);
    page.fire("encrypted", v);
    await page.probe("com.widevine.alpha");
    page.advance(12000);
  },
  user_activated_refusal_on_a_page_with_no_media: async (page) => {
    await page.probe("com.widevine.alpha");
    page.advance(6000);
  },
};
const table = {};
for (const [name, story] of Object.entries(cases)) {
  table[name] = await run(async (page, video) => {
    await story(page, video);
    return verdict(page);
  }, true);
}
table.frozen_after_start_without_activation = await run(async (page, video) => {
  await cases.frozen_after_start(page, video);
  return verdict(page);
}, false);
process.stdout.write(JSON.stringify(table));
