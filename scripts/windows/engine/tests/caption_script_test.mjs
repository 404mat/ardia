import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const header = readFileSync(new URL("../src/ardia/win/webui/webui_caption_script.h", import.meta.url), "utf8");
const source = header.slice(header.indexOf('R"ardia_caption(') + 'R"ardia_caption('.length, header.indexOf(')ardia_caption"'));

function harness() {
  let now = 0;
  const timers = [];
  const schedule = (fn, ms, repeat) => timers.push({ fn, at: now + ms, every: repeat ? ms : 0 });
  const advance = (ms) => {
    const end = now + ms;
    for (;;) {
      timers.sort((a, b) => a.at - b.at);
      const next = timers[0];
      if (!next || next.at > end) break;
      now = next.at;
      if (next.every) next.at += next.every;
      else timers.shift();
      next.fn();
    }
    now = end;
  };
  const attributes = new Map();
  let attributeWrites = 0;
  const button = {
    box: { x: 1100, y: 0, width: 46, height: 32 },
    shown: true,
    getBoundingClientRect() { return this.box; },
    checkVisibility() { return this.shown; },
    getAttribute: (name) => attributes.get(name) ?? null,
    hasAttribute: (name) => attributes.has(name),
    setAttribute: (name, value) => { attributeWrites++; attributes.set(name, value); mutate(); },
    removeAttribute: (name) => { attributeWrites++; attributes.delete(name); mutate(); },
  };
  let present = true;
  const observers = [];
  const resized = [];
  const mutate = () => observers.forEach((callback) => callback([]));
  const sent = [];
  let listener = null;
  const window = {
    __ardiaHost: {
      bootstrap: { windowId: "main" },
      invoke: (method, args) => { sent.push({ at: now, method, rect: args.rect }); return Promise.resolve(); },
      onEvent: (fn) => { listener = fn; },
    },
  };
  const globals = {
    window,
    document: { documentElement: {}, querySelector: () => (present ? button : null) },
    getComputedStyle: () => ({ visibility: "visible" }),
    addEventListener: () => {},
    setInterval: (fn, ms) => schedule(fn, ms, true),
    setTimeout: (fn, ms) => schedule(fn, ms, false),
    MutationObserver: class { constructor(callback) { this.callback = callback; } observe() { observers.push(this.callback); } },
    ResizeObserver: class { constructor(callback) { this.callback = callback; } observe() { resized.push(this.callback); } unobserve() {} },
  };
  new Function(...Object.keys(globals), source)(...Object.values(globals));
  return {
    sent, button, advance, mutate, resized, listener: () => listener,
    remove() { present = false; mutate(); },
    restore() { present = true; mutate(); },
    get attributeWrites() { return attributeWrites; },
    get now() { return now; },
  };
}

test("the Maximize rect is reported as the script starts", () => {
  const h = harness();
  assert.deepEqual(h.sent.map((s) => s.rect), [{ x: 1100, y: 0, width: 46, height: 32 }]);
});

test("a removed button is reported gone within one task, long before the 250 ms timer", () => {
  const h = harness();
  h.advance(300);
  const before = h.sent.length;
  h.remove();
  h.advance(1);
  assert.equal(h.sent.length, before + 1);
  assert.equal(h.sent.at(-1).rect, null);
  h.restore();
  h.advance(1);
  assert.deepEqual(h.sent.at(-1).rect, { x: 1100, y: 0, width: 46, height: 32 });
});

test("a moved, resized or faded button is reported at once, and repeated mutations send one report", () => {
  const h = harness();
  h.advance(10);
  h.button.box = { x: 1000, y: 0, width: 46, height: 32 };
  for (let i = 0; i < 20; i++) h.mutate();
  h.advance(1);
  assert.deepEqual(h.sent.at(-1).rect, { x: 1000, y: 0, width: 46, height: 32 });
  const after = h.sent.length;
  h.button.box = { x: 1000, y: 0, width: 60, height: 32 };
  h.resized.forEach((callback) => callback([]));
  h.advance(1);
  assert.equal(h.sent.length, after + 1);
  assert.equal(h.sent.at(-1).rect.width, 60);
  h.button.shown = false;
  h.mutate();
  h.advance(1);
  assert.equal(h.sent.at(-1).rect, null);
});

test("an unchanged button sends nothing more and its hover state doesn't feed the observer back", () => {
  const h = harness();
  h.listener()("ArdiaShell", "maximizeButtonState", { windowId: "main", hovered: true, pressed: false });
  h.advance(2000);
  const writes = h.attributeWrites;
  const sent = h.sent.length;
  h.advance(5000);
  assert.equal(h.attributeWrites, writes);
  assert.equal(h.sent.length, sent);
  assert.equal(h.button.getAttribute("data-ardia-nc-hover"), "true");
});
