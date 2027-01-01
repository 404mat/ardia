import assert from "node:assert/strict";
import { test } from "node:test";
import { runInNewContext } from "node:vm";
import { read } from "../../../scripts/lib/gpui-source.mjs";

const SCRIPT_PATH = "plugins/cli/ts/src/browse/js/fields.set-value.js.txt";
const XHTML = "http://www.w3.org/1999/xhtml";
const SVG = "http://www.w3.org/2000/svg";
const DT_RE = /^(\d{4}-\d\d-\d\d)T(\d\d:\d\d)(?::(\d\d)(?:\.(\d{1,3}))?)?$/;
const TIME_RE = /^(\d\d:\d\d)(?::(\d\d)(?:\.(\d{1,3}))?)?$/;
const COLOR_RE = /^#[0-9a-fA-F]{6}$/;

function shorten(hhmm, second, fraction) {
  const trimmed = fraction === undefined ? "" : fraction.replace(/0+$/, "");
  if (trimmed !== "") return `${hhmm}:${second ?? "00"}.${trimmed}`;
  if (second !== undefined && second !== "00") return `${hhmm}:${second}`;
  return hhmm;
}

function sanitize(type, text, opts) {
  if (text === "") return opts.rejectClear ? (opts.initial ?? "") : "";
  if (type === "datetime-local") {
    const match = DT_RE.exec(text);
    if (!match) return "";
    if (opts.clamp !== undefined && text !== opts.initial) return opts.clamp;
    return `${match[1]}T${shorten(match[2], match[3], match[4])}`;
  }
  if (type === "time") {
    const match = TIME_RE.exec(text);
    if (!match) return "";
    const [hour, minute] = match[1].split(":").map(Number);
    if (hour > 23 || minute > 59 || Number(match[2] ?? "0") > 59) return "";
    if (opts.clamp !== undefined && text !== opts.initial) return opts.clamp;
    return shorten(match[1], match[2], match[3]);
  }
  if (type === "color") return COLOR_RE.test(text) ? text.toLowerCase() : "#000000";
  return text;
}

function makeInput(opts) {
  let held = opts.initial ?? "";
  const events = [];
  const doc =
    "ownerDocument" in opts
      ? opts.ownerDocument
      : {
          createElement: () => ({}),
          createElementNS:
            opts.createElementNS ??
            ((namespace, tag) =>
              namespace === XHTML && tag === "input"
                ? makeInput({ type: "text", namespaceURI: XHTML, clamp: opts.probeClamp })
                : {}),
        };
  const input = {
    type: opts.type,
    disabled: opts.disabled ?? false,
    readOnly: opts.readOnly ?? false,
    events,
    get value() {
      return held;
    },
    set value(text) {
      held = sanitize(this.type, text, opts);
    },
    dispatchEvent(event) {
      events.push(event.type);
      return true;
    },
  };
  if (opts.namespaceURI !== "omit") input.namespaceURI = opts.namespaceURI === undefined ? XHTML : opts.namespaceURI;
  if (doc !== undefined) input.ownerDocument = doc;
  return input;
}

class FakeEvent {
  constructor(type, init) {
    this.type = type;
    this.init = init;
  }
}

function verifySetValueScript(source) {
  const rawRun = runInNewContext(`(${source})`, { Event: FakeEvent });
  const run = (el, value) => {
    const out = rawRun(el, value);
    return { set: out.set, stored: out.stored };
  };

  for (const [type, given, expected] of [
    ["datetime-local", "2026-11-09T14:30:00", "2026-11-09T14:30"],
    ["datetime-local", "2026-11-09T14:30:15.500", "2026-11-09T14:30:15.5"],
    ["time", "14:30:00", "14:30"],
    ["time", "14:30:15.500", "14:30:15.5"],
  ]) {
    const el = makeInput({ type });
    assert.deepEqual(run(el, given), { set: true, stored: expected }, `${type} ${given}`);
    assert.deepEqual(el.events, ["input", "change"]);
  }

  for (const [type, bad, initial] of [
    ["datetime-local", "not a date", "2026-05-01T09:00"],
    ["time", "25:99", "08:15"],
  ]) {
    const el = makeInput({ type, initial });
    assert.deepEqual(run(el, bad), { set: false, stored: "" }, `${type} invalid`);
    assert.equal(el.value, initial);
    assert.deepEqual(el.events, []);
  }

  for (const [type, initial, clamp, given] of [
    ["datetime-local", "2026-05-01T09:00", "2026-01-01T00:00", "2026-11-09T14:30:00"],
    ["time", "08:15", "12:00", "14:30:00"],
  ]) {
    const el = makeInput({ type, initial, clamp });
    assert.deepEqual(run(el, given), { set: false, stored: clamp }, `${type} clamped`);
    assert.equal(el.value, initial);
    assert.deepEqual(el.events, []);
  }

  for (const lock of [{ disabled: true }, { readOnly: true }]) {
    const el = makeInput({ type: "datetime-local", initial: "2026-05-01T09:00", ...lock });
    assert.deepEqual(run(el, "2026-11-09T14:30:00"), { set: false, stored: "2026-05-01T09:00" });
    assert.equal(el.value, "2026-05-01T09:00");
    assert.deepEqual(el.events, []);
  }

  const colorOk = makeInput({ type: "color", initial: "#112233" });
  assert.deepEqual(run(colorOk, "#3B82F6"), { set: true, stored: "#3b82f6" });
  const colorBad = makeInput({ type: "color", initial: "#112233" });
  assert.deepEqual(run(colorBad, "not-a-color"), { set: false, stored: "#000000" });
  assert.equal(colorBad.value, "#112233");

  const cleared = makeInput({ type: "datetime-local", initial: "2026-05-01T09:00" });
  assert.deepEqual(run(cleared, ""), { set: true, stored: "" });
  const stuckClear = makeInput({ type: "time", initial: "08:15", rejectClear: true });
  assert.deepEqual(run(stuckClear, ""), { set: false, stored: "08:15" });
  assert.equal(stuckClear.value, "08:15");

  for (const ns of [null, SVG]) {
    let called = false;
    const el = makeInput({
      type: "datetime-local",
      initial: "2026-05-01T09:00",
      namespaceURI: ns,
      createElementNS: () => {
        called = true;
        return makeInput({ type: "text", namespaceURI: XHTML });
      },
    });
    assert.deepEqual(run(el, "2026-11-09T14:30:00"), { set: false, stored: "2026-11-09T14:30" });
    assert.equal(called, false);
    assert.equal(el.value, "2026-05-01T09:00");
  }

  const badProbes = [
    { ownerDocument: undefined },
    { createElementNS: () => ({}) },
    { createElementNS: () => null },
    {
      createElementNS: () => {
        throw new Error("boom");
      },
    },
    {
      clamp: "2026-01-01T00:00",
      createElementNS: () => {
        let value = "";
        return {
          get type() {
            return "text";
          },
          set type(_next) {},
          get value() {
            return value;
          },
          set value(_next) {
            value = "2026-01-01T00:00";
          },
        };
      },
    },
  ];
  for (const extra of badProbes) {
    const el = makeInput({ type: "datetime-local", initial: "2026-05-01T09:00", ...extra });
    const outcome = run(el, "2026-11-09T14:30:00");
    assert.equal(outcome.set, false);
    assert.equal(el.value, "2026-05-01T09:00");
  }
}

test("fields.set-value.js.txt accepts normalized datetime-local and time values safely (#20585)", () => {
  verifySetValueScript(read(SCRIPT_PATH));
});

test("the fields.set-value invariant rejects every broken variant (#20585)", () => {
  const current = read(SCRIPT_PATH);
  assert.throws(() =>
    verifySetValueScript(`(el, value) => {
  const before = el.value;
  el.value = value;
  const stored = el.value;
  const same = el.type === "color" ? stored.toLowerCase() === value.toLowerCase() : stored === value;
  if (!same && el.type !== "range") {
    el.value = before;
    return { set: false, stored };
  }
  el.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
  return { set: true, stored: el.value };
}`),
    assert.AssertionError,
  );
  const mutateAll = (name, edits, expectedError = assert.AssertionError) => {
    let mutated = current;
    for (const [from, to] of edits) {
      assert.ok(mutated.includes(from), `mutation anchor missing for ${name}`);
      mutated = mutated.replace(from, to);
    }
    assert.throws(() => verifySetValueScript(mutated), expectedError, `mutation not caught: ${name}`);
  };
  mutateAll("datetime-local only probe", [['(type === "datetime-local" || type === "time")', 'type === "datetime-local"']]);
  mutateAll("accepts empty probe value", [
    ['value !== "" && stored !== ""', 'value !== ""'],
    ['if (probe.type === type && probe.value !== "") {', "if (probe.type === type) {"],
  ]);
  mutateAll("uses createElement instead of createElementNS", [['doc.createElementNS(xhtml, "input")', 'doc.createElement("input")']]);
  mutateAll("probes color inputs", [['(type === "datetime-local" || type === "time")', '(type === "datetime-local" || type === "time" || type === "color")']]);
  mutateAll("drops disabled and readOnly guard", [["  if (el.disabled || el.readOnly) {\n    return { set: false, stored: before };\n  }\n", ""]]);
  mutateAll(
    "drops ownerDocument and non-input guards",
    [
      [
        'if ((el.namespaceURI === undefined || el.namespaceURI === xhtml) && doc && typeof doc.createElementNS === "function") {\n      try {\n        const probe = doc.createElementNS(xhtml, "input");\n        if (probe && typeof probe.type === "string" && typeof probe.value === "string") {',
        'if (el.namespaceURI === undefined || el.namespaceURI === xhtml) {\n      {\n        const probe = doc.createElementNS(xhtml, "input");\n        if (true) {',
      ],
      ["      } catch {}\n", "      }\n"],
    ],
    (error) => error?.name === "TypeError",
  );
  mutateAll("drops probe.type check", [['if (probe.type === type && probe.value !== "") {', 'if (probe.value !== "") {']]);
  mutateAll("accepts non-HTML namespaceURI", [["el.namespaceURI === undefined || el.namespaceURI === xhtml", "true"]]);
});
