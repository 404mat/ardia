import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const header = readFileSync(new URL("../src/ardia/win/webui/webui_caption_script.h", import.meta.url), "utf8");
const source = header.slice(header.indexOf('R"ardia_caption(') + 'R"ardia_caption('.length, header.indexOf(')ardia_caption"'));
const ROW = { x: 1100, y: 0, width: 46, height: 32 };
const STRIP = { x: 1150, y: 8, width: 28, height: 20 };

function harness({ reject = () => false } = {}) {
  let now = 0;
  const timers = [];
  const frames = [];
  const schedule = (fn, ms, repeat) => timers.push({ fn, at: now + ms, every: repeat ? ms : 0 });
  const advance = (ms) => {
    const end = now + ms;
    for (;;) {
      timers.sort((a, b) => a.at - b.at);
      const nextFrame = Math.floor(now / 16) * 16 + 16;
      const next = timers[0];
      if (frames.length && nextFrame <= end && (!next || nextFrame <= next.at)) {
        now = nextFrame;
        frames.splice(0).forEach((fn) => fn());
        continue;
      }
      if (!next || next.at > end) break;
      now = next.at;
      if (next.every) next.at += next.every;
      else timers.shift();
      next.fn();
    }
    now = end;
  };
  let attributeWrites = 0;
  const observers = [];
  const mutate = () => observers.forEach(({ callback }) => callback([]));
  const element = (box) => {
    const attributes = new Map();
    return {
      box,
      shown: true,
      inert: false,
      getBoundingClientRect() { return this.box; },
      checkVisibility() { return this.shown; },
      closest(query) { return query === "[inert]" && this.inert ? this : null; },
      contains(other) { return other === this; },
      getAttribute: (name) => attributes.get(name) ?? null,
      hasAttribute: (name) => attributes.has(name),
      setAttribute: (name, value) => { attributeWrites++; attributes.set(name, value); mutate(); },
      removeAttribute: (name) => { attributeWrites++; attributes.delete(name); mutate(); },
    };
  };
  let buttons = [element({ ...ROW })];
  const resized = [];
  const listeners = new Map();
  const sent = [];
  let animations = [];
  let hostListener = null;
  let calls = 0;
  const globals = {
    window: {
      __ardiaHost: {
        bootstrap: { windowId: "main" },
        invoke: (method, args) => {
          sent.push({ at: now, method, rect: args.rect });
          return reject(++calls) ? Promise.reject(new Error("refused")) : Promise.resolve();
        },
        onEvent: (fn) => { hostListener = fn; },
      },
    },
    document: {
      documentElement: {},
      querySelector: () => buttons[0] ?? null,
      querySelectorAll: () => buttons,
      getAnimations: () => animations,
    },
    getComputedStyle: () => ({ visibility: "visible" }),
    addEventListener: (type, fn) => listeners.set(type, [...(listeners.get(type) ?? []), fn]),
    setInterval: (fn, ms) => schedule(fn, ms, true),
    setTimeout: (fn, ms) => schedule(fn, ms, false),
    requestAnimationFrame: (fn) => frames.push(fn),
    MutationObserver: class { constructor(callback) { this.callback = callback; } observe(target, options) { observers.push({ callback: this.callback, options }); } },
    ResizeObserver: class { constructor(callback) { this.callback = callback; } observe(target) { resized.push({ callback: this.callback, target }); } unobserve() {} },
  };
  new Function(...Object.keys(globals), source)(...Object.values(globals));
  return {
    sent, advance, mutate, resized, observers, element,
    get buttons() { return buttons; },
    setButtons(next) { buttons = next; mutate(); },
    fire: (type) => (listeners.get(type) ?? []).forEach((fn) => fn({})),
    animate(targets) { animations = targets.map((target) => ({ playState: "running", effect: { target } })); },
    get frames() { return frames.length; },
    hostEvent: (...args) => hostListener(...args),
    get attributeWrites() { return attributeWrites; },
  };
}

const settle = () => new Promise((resolve) => setImmediate(resolve));

test("the Maximize rect is reported as the script starts, and the observer watches the attributes that hide it", () => {
  const h = harness();
  assert.deepEqual(h.sent.map((s) => s.rect), [ROW]);
  const [{ options }] = h.observers;
  assert.equal(options.subtree, true);
  assert.equal(options.childList, true);
  for (const name of ["class", "style", "hidden", "inert", "aria-hidden"]) assert.ok(options.attributeFilter.includes(name), name);
  assert.ok(!options.attributeFilter.includes("data-ardia-nc-hover"));
});

test("a removed button is reported gone within one task, long before the 250 ms timer, and a new element in its place is reported", () => {
  const h = harness();
  h.advance(300);
  const before = h.sent.length;
  h.setButtons([]);
  h.advance(1);
  assert.equal(h.sent.length, before + 1);
  assert.equal(h.sent.at(-1).rect, null);
  h.setButtons([h.element({ ...ROW, x: 900 })]);
  h.advance(1);
  assert.deepEqual(h.sent.at(-1).rect, { ...ROW, x: 900 });
});

test("with the toolbar collapsed, the inert, faded row button is skipped for the strip's", () => {
  const h = harness();
  const row = h.buttons[0];
  const strip = h.element({ ...STRIP });
  strip.inert = true;
  strip.shown = false;
  h.setButtons([row, strip]);
  h.advance(1);
  assert.deepEqual(h.sent.at(-1).rect, ROW);
  row.inert = true;
  strip.inert = false;
  strip.shown = true;
  h.mutate();
  h.advance(1);
  assert.deepEqual(h.sent.at(-1).rect, STRIP);
  row.shown = false;
  h.mutate();
  h.advance(1);
  assert.deepEqual(h.sent.at(-1).rect, STRIP);
  assert.ok(h.resized.some(({ target }) => target === strip), "the shown button is the one watched for size");
});

test("a moved, resized or faded button is reported at once, and repeated mutations send one report", () => {
  const h = harness();
  h.advance(10);
  const [button] = h.buttons;
  button.box = { ...ROW, x: 1000 };
  for (let i = 0; i < 20; i++) h.mutate();
  h.advance(1);
  assert.deepEqual(h.sent.at(-1).rect, { ...ROW, x: 1000 });
  const after = h.sent.length;
  button.box = { ...ROW, x: 1000, width: 60 };
  h.resized.forEach(({ callback }) => callback([]));
  h.advance(1);
  assert.equal(h.sent.length, after + 1);
  assert.equal(h.sent.at(-1).rect.width, 60);
  button.shown = false;
  h.mutate();
  h.advance(1);
  assert.equal(h.sent.at(-1).rect, null);
});

test("a button moved by a running transition is followed frame by frame, with no mutation", () => {
  const h = harness();
  h.advance(10);
  const [button] = h.buttons;
  h.animate([{ contains: (other) => other === button }]);
  h.fire("transitionrun");
  const xs = [];
  for (let step = 1; step <= 5; step++) {
    button.box = { ...ROW, x: 1100 - step * 10 };
    h.advance(16);
    xs.push(h.sent.at(-1).rect.x);
  }
  assert.deepEqual(xs, [1090, 1080, 1070, 1060, 1050]);
  h.animate([]);
  h.advance(40);
  const settled = h.sent.length;
  h.advance(5000);
  assert.equal(h.sent.length, settled);
});

test("an endless animation elsewhere in the shell doesn't keep the script sampling", () => {
  const h = harness();
  h.advance(10);
  h.animate([{ contains: () => false }]);
  h.fire("animationstart");
  h.advance(100);
  assert.equal(h.frames, 0);
});

test("a refused report is sent again, and an older refusal can't undo a newer report", async () => {
  const h = harness({ reject: (call) => call === 2 });
  h.advance(10);
  const [button] = h.buttons;
  button.box = { ...ROW, x: 700 };
  h.mutate();
  h.advance(1);
  button.box = { ...ROW, x: 600 };
  h.mutate();
  h.advance(1);
  await settle();
  const count = h.sent.length;
  h.advance(1);
  assert.equal(h.sent.length, count, "the refusal of the 700 report doesn't resend after 600 went out");
  const retried = harness({ reject: (call) => call === 2 });
  retried.advance(10);
  retried.buttons[0].box = { ...ROW, x: 500 };
  retried.mutate();
  retried.advance(1);
  await settle();
  const refused = retried.sent.length;
  retried.advance(100);
  assert.equal(retried.sent.length, refused, "a refusal isn't retried in a tight loop");
  retried.advance(200);
  assert.deepEqual(retried.sent.slice(-2).map((s) => s.rect.x), [500, 500]);
});

test("an unchanged button sends nothing more and its hover state doesn't feed the observer back", () => {
  const h = harness();
  h.hostEvent("ArdiaShell", "maximizeButtonState", { windowId: "main", hovered: true, pressed: false });
  h.advance(2000);
  const writes = h.attributeWrites;
  const sent = h.sent.length;
  h.advance(5000);
  assert.equal(h.attributeWrites, writes);
  assert.equal(h.sent.length, sent);
  assert.equal(h.buttons[0].getAttribute("data-ardia-nc-hover"), "true");
});
