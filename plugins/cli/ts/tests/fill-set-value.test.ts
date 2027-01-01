import { describe, expect, test } from "bun:test";
import { setValue } from "../src/browse/act/fields.ts";
import { BrowseError } from "../src/browse/daemon-errors.ts";
import { SET_VALUE, normalize } from "../src/browse/fields.ts";
import { Element, type Page } from "../src/browse/state/page.ts";

const XHTML = "http://www.w3.org/1999/xhtml";
const SVG = "http://www.w3.org/2000/svg";
const DT_RE = /^(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d)(?::(\d\d)(?:\.(\d{1,3}))?)?$/;
const TIME_RE = /^(\d\d):(\d\d)(?::(\d\d)(?:\.(\d{1,3}))?)?$/;
const DATE_RE = /^(\d{4})-(\d\d)-(\d\d)$/;
const MONTH_RE = /^(\d{4})-(\d\d)$/;
const WEEK_RE = /^(\d{4})-W(\d\d)$/;
const COLOR_RE = /^#[0-9a-fA-F]{6}$/;

type Outcome = { set: boolean; stored: string };
type FillFn = (el: unknown, value: string) => Outcome;
const runSetValue = new Function(`return ${SET_VALUE}`)() as FillFn;

function daysInMonth(year: number, month: number): number {
  if (month === 2) return (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0 ? 29 : 28;
  return month === 4 || month === 6 || month === 9 || month === 11 ? 30 : 31;
}

function shortenTime(hour: string, minute: string, second: string | undefined, fraction: string | undefined): string {
  const trimmed = fraction === undefined ? "" : fraction.replace(/0+$/, "");
  if (trimmed !== "") return `${hour}:${minute}:${second ?? "00"}.${trimmed}`;
  if (second !== undefined && second !== "00") return `${hour}:${minute}:${second}`;
  return `${hour}:${minute}`;
}

function validClock(hour: number, minute: number, second: number): boolean {
  return hour >= 0 && hour <= 23 && minute >= 0 && minute <= 59 && second >= 0 && second <= 59;
}

function validCalendar(year: number, month: number, day: number): boolean {
  return year >= 1 && month >= 1 && month <= 12 && day >= 1 && day <= daysInMonth(year, month);
}

type FakeOptions = {
  type: string;
  initial?: string;
  disabled?: boolean;
  readOnly?: boolean;
  verbatimTime?: boolean;
  keepOnInvalid?: boolean;
  rejectClear?: boolean;
  clamp?: string;
  min?: number;
  max?: number;
  namespaceURI?: string | null | "omit";
  ownerDocument?: unknown;
  createElementNS?: (namespace: string, tag: string) => unknown;
};

type FakeInput = {
  type: string;
  value: string;
  disabled: boolean;
  readOnly: boolean;
  namespaceURI?: string | null;
  ownerDocument?: unknown;
  events: string[];
  dispatchEvent: (event: Event) => boolean;
};

function sanitize(type: string, text: string, opts: FakeOptions): string {
  if (text === "") return opts.rejectClear ? (opts.initial ?? "") : "";
  if (type === "datetime-local") {
    const match = DT_RE.exec(text);
    if (!match) return "";
    const [, y, mo, d, h, mi, s, f] = match;
    if (!y || !mo || !d || !h || !mi) return "";
    if (!validCalendar(Number(y), Number(mo), Number(d)) || !validClock(Number(h), Number(mi), Number(s ?? "0"))) return "";
    if (opts.clamp !== undefined && text !== opts.initial) return opts.clamp;
    return `${y}-${mo}-${d}T${shortenTime(h, mi, s, f)}`;
  }
  if (type === "time") {
    const match = TIME_RE.exec(text);
    if (!match) return "";
    const [, h, mi, s, f] = match;
    if (!h || !mi) return "";
    if (!validClock(Number(h), Number(mi), Number(s ?? "0"))) return "";
    if (opts.clamp !== undefined && text !== opts.initial) return opts.clamp;
    if (opts.verbatimTime) return text;
    return shortenTime(h, mi, s, f);
  }
  if (type === "date") {
    const match = DATE_RE.exec(text);
    if (!match) return "";
    const [, y, mo, d] = match;
    if (!y || !mo || !d || !validCalendar(Number(y), Number(mo), Number(d))) return "";
    return opts.clamp !== undefined && text !== opts.initial ? opts.clamp : text;
  }
  if (type === "month") {
    const match = MONTH_RE.exec(text);
    if (!match) return "";
    const [, y, mo] = match;
    if (!y || !mo || Number(y) < 1 || Number(mo) < 1 || Number(mo) > 12) return "";
    return opts.clamp !== undefined && text !== opts.initial ? opts.clamp : text;
  }
  if (type === "week") {
    const match = WEEK_RE.exec(text);
    if (!match) return "";
    const [, y, w] = match;
    if (!y || !w || Number(y) < 1 || Number(w) < 1 || Number(w) > 53) return "";
    return opts.clamp !== undefined && text !== opts.initial ? opts.clamp : text;
  }
  if (type === "color") {
    return COLOR_RE.test(text) ? text.toLowerCase() : "#000000";
  }
  if (type === "range") {
    const lo = opts.min ?? 0;
    const hi = opts.max ?? 100;
    const parsed = Number(text);
    if (!Number.isFinite(parsed)) return String((lo + hi) / 2);
    return String(Math.min(hi, Math.max(lo, parsed)));
  }
  if (type === "number") {
    const parsed = Number(text);
    if (!Number.isFinite(parsed)) return "";
    return opts.clamp !== undefined && text !== opts.initial ? opts.clamp : text;
  }
  return text;
}

function makeInput(opts: FakeOptions): FakeInput {
  let held = opts.initial ?? "";
  const events: string[] = [];
  const doc =
    "ownerDocument" in opts
      ? opts.ownerDocument
      : {
          createElement: () => ({}),
          createElementNS:
            opts.createElementNS ??
            ((namespace: string, tag: string) =>
              namespace === XHTML && tag === "input"
                ? makeInput({
                    type: "text",
                    verbatimTime: opts.verbatimTime ?? false,
                    namespaceURI: XHTML,
                  })
                : {}),
        };
  const input: FakeInput = {
    type: opts.type,
    disabled: opts.disabled ?? false,
    readOnly: opts.readOnly ?? false,
    events,
    get value() {
      return held;
    },
    set value(text: string) {
      const next = sanitize(this.type, text, opts);
      if (opts.keepOnInvalid && next === "" && text !== "") return;
      held = next;
    },
    dispatchEvent(event: Event) {
      events.push(event.type);
      return true;
    },
  };
  if (opts.namespaceURI !== "omit") {
    input.namespaceURI = opts.namespaceURI === undefined ? XHTML : opts.namespaceURI;
  }
  if (doc !== undefined) {
    input.ownerDocument = doc;
  }
  return input;
}

describe("fields.set-value normalization", () => {
  test("accepts browser-normalized datetime-local values and fires input and change", () => {
    const cases: [string, string][] = [
      ["2026-11-09T14:30:00", "2026-11-09T14:30"],
      ["2026-11-09T14:30:00.000", "2026-11-09T14:30"],
      ["2026-11-09T14:30:15.500", "2026-11-09T14:30:15.5"],
      ["2026-11-09T14:30:15.000", "2026-11-09T14:30:15"],
      ["2026-11-09T14:30", "2026-11-09T14:30"],
    ];
    for (const [given, expected] of cases) {
      const el = makeInput({ type: "datetime-local" });
      expect(runSetValue(el, given)).toEqual({ set: true, stored: expected });
      expect(el.value).toBe(expected);
      expect(el.events).toEqual(["input", "change"]);
    }
  });

  test("accepts browser-normalized and verbatim time values", () => {
    const cases: [string, string][] = [
      ["14:30:00", "14:30"],
      ["14:30:15.500", "14:30:15.5"],
      ["14:30:00.000", "14:30"],
    ];
    for (const [given, expected] of cases) {
      const el = makeInput({ type: "time" });
      expect(runSetValue(el, given)).toEqual({ set: true, stored: expected });
      expect(el.value).toBe(expected);
      expect(el.events).toEqual(["input", "change"]);
    }
    const verbatim = makeInput({ type: "time", verbatimTime: true });
    expect(runSetValue(verbatim, "14:30:00")).toEqual({ set: true, stored: "14:30:00" });
    expect(verbatim.events).toEqual(["input", "change"]);
  });

  test("refuses invalid datetime-local and time values and restores the prior value", () => {
    const cases: [string, string, string, boolean][] = [
      ["datetime-local", "not a date", "2026-05-01T09:00", false],
      ["datetime-local", "2026-02-30T14:30", "2026-05-01T09:00", false],
      ["time", "25:99", "08:15", false],
      ["datetime-local", "not a date", "2026-05-01T09:00", true],
      ["time", "25:99", "08:15", true],
    ];
    for (const [type, bad, initial, keepOnInvalid] of cases) {
      const el = makeInput({ type, initial, keepOnInvalid });
      expect(runSetValue(el, bad)).toEqual({ set: false, stored: keepOnInvalid ? initial : "" });
      expect(el.value).toBe(initial);
      expect(el.events).toEqual([]);
    }
  });

  test("refuses page-clamped and intercepted values and restores the prior value", () => {
    const dt = makeInput({ type: "datetime-local", initial: "2026-05-01T09:00", clamp: "2026-01-01T00:00" });
    expect(runSetValue(dt, "2026-11-09T14:30:00")).toEqual({ set: false, stored: "2026-01-01T00:00" });
    expect(dt.value).toBe("2026-05-01T09:00");
    expect(dt.events).toEqual([]);

    const tm = makeInput({ type: "time", initial: "08:15", clamp: "12:00" });
    expect(runSetValue(tm, "14:30:00")).toEqual({ set: false, stored: "12:00" });
    expect(tm.value).toBe("08:15");
    expect(tm.events).toEqual([]);
  });

  test("refuses disabled and readOnly inputs without mutating or firing events", () => {
    for (const [type, initial, next] of [
      ["datetime-local", "2026-05-01T09:00", "2026-11-09T14:30:00"],
      ["time", "08:15", "14:30:00"],
      ["range", "20", "80"],
    ] as const) {
      for (const lock of [{ disabled: true }, { readOnly: true }]) {
        const el = makeInput({ type, initial, ...lock });
        expect(runSetValue(el, next)).toEqual({ set: false, stored: initial });
        expect(el.value).toBe(initial);
        expect(el.events).toEqual([]);
      }
    }
  });

  test("handles clearing with empty string and refuses when clear is rejected", () => {
    for (const [type, initial] of [
      ["datetime-local", "2026-05-01T09:00"],
      ["time", "08:15"],
      ["date", "2026-05-01"],
    ] as const) {
      const cleared = makeInput({ type, initial });
      expect(runSetValue(cleared, "")).toEqual({ set: true, stored: "" });
      expect(cleared.value).toBe("");
      expect(cleared.events).toEqual(["input", "change"]);

      const stuck = makeInput({ type, initial, rejectClear: true });
      expect(runSetValue(stuck, "")).toEqual({ set: false, stored: initial });
      expect(stuck.value).toBe(initial);
      expect(stuck.events).toEqual([]);
    }
  });

  test("handles XHTML, omitted, and non-HTML namespaces plus failing probes safely", () => {
    const xhtml = makeInput({ type: "datetime-local", namespaceURI: XHTML });
    expect(runSetValue(xhtml, "2026-11-09T14:30:00")).toEqual({ set: true, stored: "2026-11-09T14:30" });

    const omitted = makeInput({ type: "time", namespaceURI: "omit" });
    expect(runSetValue(omitted, "14:30:00")).toEqual({ set: true, stored: "14:30" });

    for (const ns of [null, SVG] as const) {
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
      expect(runSetValue(el, "2026-11-09T14:30:00")).toEqual({ set: false, stored: "2026-11-09T14:30" });
      expect(called).toBe(false);
      expect(el.value).toBe("2026-05-01T09:00");
    }

    const badProbes: FakeOptions[] = [
      { type: "datetime-local", initial: "2026-05-01T09:00", createElementNS: () => ({}) },
      { type: "datetime-local", initial: "2026-05-01T09:00", createElementNS: () => null },
      {
        type: "datetime-local",
        initial: "2026-05-01T09:00",
        createElementNS: () => {
          throw new Error("denied");
        },
      },
      { type: "datetime-local", initial: "2026-05-01T09:00", ownerDocument: undefined },
      { type: "datetime-local", initial: "2026-05-01T09:00", ownerDocument: {} },
      {
        type: "datetime-local",
        initial: "2026-05-01T09:00",
        createElementNS: () => {
          let value = "";
          return {
            get type() {
              return "text";
            },
            set type(_next: string) {},
            get value() {
              return value;
            },
            set value(next: string) {
              value = next;
            },
          };
        },
      },
    ];
    for (const opts of badProbes) {
      const mismatch = makeInput(opts);
      expect(runSetValue(mismatch, "2026-11-09T14:30:00")).toEqual({ set: false, stored: "2026-11-09T14:30" });
      expect(mismatch.value).toBe("2026-05-01T09:00");
      expect(mismatch.events).toEqual([]);

      const exact = makeInput(opts);
      expect(runSetValue(exact, "2026-11-09T14:30")).toEqual({ set: true, stored: "2026-11-09T14:30" });
      expect(exact.events).toEqual(["input", "change"]);
    }
  });

  test("preserves color, range, date, month, week, and number semantics", () => {
    const colorOk = makeInput({ type: "color", initial: "#112233" });
    expect(runSetValue(colorOk, "#3B82F6")).toEqual({ set: true, stored: "#3b82f6" });

    const colorBad = makeInput({ type: "color", initial: "#112233" });
    expect(runSetValue(colorBad, "not-a-color")).toEqual({ set: false, stored: "#000000" });
    expect(colorBad.value).toBe("#112233");
    expect(colorBad.events).toEqual([]);

    const range = makeInput({ type: "range", initial: "50", min: 0, max: 100 });
    expect(runSetValue(range, "150")).toEqual({ set: true, stored: "100" });
    expect(range.events).toEqual(["input", "change"]);

    for (const [type, good, bad, initial, clamp] of [
      ["date", "2026-11-09", "2026-02-30", "2026-01-01", "2026-06-01"],
      ["month", "2026-11", "2026-13", "2026-01", "2026-06"],
      ["week", "2026-W46", "2026-W55", "2026-W01", "2026-W20"],
      ["number", "42.5", "nope", "10", "100"],
    ] as const) {
      const ok = makeInput({ type, initial });
      expect(runSetValue(ok, good)).toEqual({ set: true, stored: good });
      const invalid = makeInput({ type, initial });
      expect(runSetValue(invalid, bad)).toEqual({ set: false, stored: "" });
      expect(invalid.value).toBe(initial);
      const clamped = makeInput({ type, initial, clamp });
      expect(runSetValue(clamped, good)).toEqual({ set: false, stored: clamp });
      expect(clamped.value).toBe(initial);
    }
  });

  test("setValue integrates normalize and SET_VALUE for datetime-local and time", async () => {
    const dt = makeInput({ type: "datetime-local" });
    const dtPage = {
      focusElement: async () => {},
      call: async (fn: string, args: unknown[]) => (new Function(`return ${fn}`)() as FillFn)(dt, String(args[1])),
    } as unknown as Page;
    expect(await setValue(dtPage, new Element("F", "O", 1, "#dt"), "datetime-local", "2026-11-09 2:30:00 PM")).toBe("2026-11-09T14:30");

    const tm = makeInput({ type: "time" });
    const tmPage = {
      focusElement: async () => {},
      call: async (fn: string, args: unknown[]) => (new Function(`return ${fn}`)() as FillFn)(tm, String(args[1])),
    } as unknown as Page;
    expect(await setValue(tmPage, new Element("F", "O", 2, "#tm"), "time", "2:30:00 PM")).toBe("14:30");

    const clamped = makeInput({ type: "time", initial: "08:15", clamp: "12:00" });
    const clampedPage = {
      focusElement: async () => {},
      call: async (fn: string, args: unknown[]) => (new Function(`return ${fn}`)() as FillFn)(clamped, String(args[1])),
    } as unknown as Page;
    await expect(setValue(clampedPage, new Element("F", "O", 3, "#tm"), "time", "2:30:00 PM")).rejects.toBeInstanceOf(BrowseError);
    expect(clamped.value).toBe("08:15");
    expect(normalize("time", "2:30:00 PM")).toBe("14:30:00");
  });
});
