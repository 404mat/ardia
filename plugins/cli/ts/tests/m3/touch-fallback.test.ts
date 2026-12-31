import { expect, test } from "bun:test";
import { runInNewContext } from "node:vm";
import { tap } from "../../src/browse/act/pointer.ts";
import { BrowseError, ConnectionLost, OutcomeUnknown } from "../../src/browse/daemon-errors.ts";
import { Element } from "../../src/browse/state/page.ts";
import { FakeRenderer } from "./act-fakes.ts";

const target = new Element("F", "S", 1, "@e1");

function renderer(probe: (fn: string) => unknown): FakeRenderer {
  const page = new FakeRenderer();
  const call = page.call.bind(page);
  page.call = async (fn, args) => fn.includes("maxTouchPoints") ? probe(fn) : call(fn, args);
  return page;
}

test("a tap follows the touch point count regardless of ontouchstart and dispatches one kind of input", async () => {
  for (const maxTouchPoints of [0, 1]) {
    for (const touchStart of [false, true]) {
      const window = touchStart ? { ontouchstart: null } : {};
      const page = renderer((fn) => runInNewContext(`(${fn})()`, { navigator: { maxTouchPoints }, window }));
      const result = await tap(page.page, target, false);
      const events = page.calls().map(([, kind]) => kind).filter((kind) => kind !== "mouseMoved");
      if (maxTouchPoints > 0) {
        expect(result).toEqual({ touch: true });
        expect(events).toEqual(["touchStart", "touchEnd"]);
      } else {
        expect(result).toEqual({ touch: false, reason: expect.stringContaining("maxTouchPoints is 0") });
        expect(events).toEqual(["mousePressed", "mouseReleased"]);
      }
    }
  }
});

test("an unreadable probe never claims zero touch points or retries an uncertain action", async () => {
  for (const probe of [() => { throw new BrowseError("probe failed"); }, (fn: string) => runInNewContext(`(${fn})()`, { navigator: {} })]) {
    const page = renderer(probe);
    expect(await tap(page.page, target, false)).toEqual({ touch: false, reason: expect.stringContaining("couldn't check") });
    expect(page.calls().map(([, kind]) => kind).filter((kind) => kind !== "mouseMoved")).toEqual(["mousePressed", "mouseReleased"]);
  }
  for (const error of [new ConnectionLost(), new OutcomeUnknown("tap", "interrupted")]) {
    const interrupted = renderer(() => { throw error; });
    await expect(tap(interrupted.page, target, false)).rejects.toBe(error);
    expect(interrupted.calls()).toEqual([]);
  }
});
