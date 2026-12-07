import { test } from "node:test";
import assert from "node:assert/strict";

import {
  MAX_PANES,
  Store,
  actionFor,
  adopt,
  close,
  closeAt,
  columnsOf,
  edges,
  focusAt,
  focusNext,
  focusPrevious,
  forget,
  layout,
  run,
  seed,
  spare,
  split,
  wire,
} from "../src/tiling.ts";
import type { Events, Host, TabLike } from "../src/tiling.ts";

type Listener<T> = (payload: T) => void;

function event<T>() {
  const listeners: Listener<T>[] = [];
  return {
    on: (listener: Listener<T>) => listeners.push(listener),
    fire: (payload: T) => listeners.forEach((listener) => listener(payload)),
  };
}

function fakeHost(ids: string[], active = ids[0] ?? null) {
  const tabs: TabLike[] = ids.map((id) => ({ id, windowId: "w1" }));
  tabs.push({ id: "elsewhere", windowId: "w2" });
  const opened: string[] = [];
  const host: Host = {
    tabs: () => tabs,
    active: () => tabs.find((tab) => tab.id === active) ?? null,
    open: async (url: string) => {
      opened.push(url);
      const id = `new-${opened.length}`;
      tabs.push({ id, windowId: "w1" });
      return id;
    },
  };
  return { host, tabs, opened };
}

test("the shell starts with the active tab and the next one", () => {
  assert.deepEqual(seed("b", ["a", "b", "c"]), { panes: ["b", "a"], focus: 0 });
  assert.deepEqual(seed(null, ["a"]), { panes: ["a"], focus: 0 });
  assert.deepEqual(seed("a", ["a", "a", ""], 9).panes, ["a"]);
  assert.equal(seed("a", ["b", "c", "d", "e", "f"], 9).panes.length, MAX_PANES);
});

test("splitting adds the pane after the focused one and focuses it, up to four", () => {
  let tiling = { panes: ["a", "b"], focus: 0 };
  tiling = split(tiling, "c");
  assert.deepEqual(tiling, { panes: ["a", "c", "b"], focus: 1 });
  assert.equal(split(tiling, "a"), tiling, "a tab is shown once");
  tiling = split(tiling, "d");
  assert.equal(tiling.panes.length, MAX_PANES);
  assert.equal(split(tiling, "e"), tiling, "never more than four panes");
  assert.equal(spare({ panes: ["a"], focus: 0 }, ["a", "b"]), "b");
  assert.equal(spare({ panes: ["a"], focus: 0 }, ["a"]), null);
});

test("closing never leaves the shell without a pane and keeps focus in range", () => {
  const one = { panes: ["a"], focus: 0 };
  assert.equal(close(one), one);
  assert.deepEqual(close({ panes: ["a", "b", "c"], focus: 2 }), { panes: ["a", "b"], focus: 1 });
  assert.deepEqual(closeAt({ panes: ["a", "b", "c"], focus: 2 }, 0), { panes: ["b", "c"], focus: 1 });
  assert.deepEqual(closeAt({ panes: ["a", "b"], focus: 0 }, 5), { panes: ["a", "b"], focus: 0 });
  assert.deepEqual(closeAt({ panes: ["a", "b"], focus: 0 }, 0.5), { panes: ["a", "b"], focus: 0 });
});

test("focus moves both ways and wraps around", () => {
  const tiling = { panes: ["a", "b", "c"], focus: 0 };
  assert.equal(focusNext(tiling).focus, 1);
  assert.equal(focusPrevious(tiling).focus, 2);
  assert.equal(focusNext({ panes: ["a", "b", "c"], focus: 2 }).focus, 0);
  assert.equal(focusAt(tiling, 2).focus, 2);
  assert.equal(focusAt(tiling, 3), tiling);
  assert.equal(focusNext({ panes: [], focus: 0 }).focus, 0);
});

test("closed tabs leave their pane and an emptied shell reseeds from the window", () => {
  assert.deepEqual(forget({ panes: ["a", "b", "c"], focus: 2 }, "a"), { panes: ["b", "c"], focus: 1 });
  assert.deepEqual(adopt({ panes: ["gone"], focus: 0 }, ["x", "y"], "y"), { panes: ["y", "x"], focus: 0 });
  const kept = { panes: ["x", "y"], focus: 1 };
  assert.equal(adopt(kept, ["x", "y", "z"], "x"), kept);
});

test("commands map to tiling actions", () => {
  assert.equal(actionFor("zen.split"), "split");
  assert.equal(actionFor("zen.focusPrevious"), "focusPrevious");
  assert.equal(actionFor("toString"), null);
  assert.equal(actionFor("other.command"), null);
});

test("columns hold one, two, three and four panes", () => {
  assert.deepEqual(columnsOf(0), []);
  assert.deepEqual(columnsOf(1), [[0]]);
  assert.deepEqual(columnsOf(2), [[0], [1]]);
  assert.deepEqual(columnsOf(3), [[0], [1, 2]]);
  assert.deepEqual(columnsOf(4), [[0, 2], [1, 3]]);
  assert.deepEqual(columnsOf(Number.NaN), []);
});

test("pane rects tile the container exactly at fractional sizes", () => {
  for (const [width, height, gap] of [
    [1001.5, 667.25, 8],
    [333.333, 200.75, 7.5],
    [1280, 800, 0],
  ]) {
    for (let count = 1; count <= MAX_PANES; count++) {
      const rects = layout(count, width, height, gap);
      assert.equal(rects.length, count);
      for (const rect of rects) {
        for (const value of [rect.x, rect.y, rect.width, rect.height]) {
          assert.ok(Number.isInteger(value) && value >= 0, `${value} is a whole, non-negative pixel`);
        }
        assert.ok(rect.x + rect.width <= Math.round(width));
        assert.ok(rect.y + rect.height <= Math.round(height));
      }
      const right = Math.max(...rects.map((rect) => rect.x + rect.width));
      const bottom = Math.max(...rects.map((rect) => rect.y + rect.height));
      assert.equal(right, Math.round(width), `${count} panes reach the right edge`);
      assert.equal(bottom, Math.round(height), `${count} panes reach the bottom edge`);
    }
  }
  const [left, right] = edges(101, 2, 1);
  assert.deepEqual([left, right], [[0, 50], [51, 101]]);
  assert.deepEqual(layout(2, Number.NaN, -5), [
    { x: 0, y: 0, width: 0, height: 0 },
    { x: 0, y: 0, width: 0, height: 0 },
  ]);
});

test("wiring once follows commands and tab events and opens a second tab when alone", async () => {
  const { host, tabs, opened } = fakeHost(["a"]);
  const store = new Store();
  const fired = { command: event<{ command: string }>(), opened: event<TabLike>(), closed: event<{ id: string }>(), activeChanged: event<TabLike | null>() };
  const events: Events = fired;
  const seen: number[] = [];
  store.subscribe((next) => seen.push(next.panes.length));
  assert.equal(wire(store, host, events), true);
  assert.equal(wire(store, host, events), false, "a second wire is a no-op");
  await new Promise((done) => setTimeout(done, 0));
  assert.deepEqual(opened, ["ardia://newtab"]);
  assert.deepEqual(store.state, { panes: ["a", "new-1"], focus: 1 });
  fired.command.fire({ command: "zen.focusNext" });
  assert.equal(store.state.focus, 0);
  tabs.push({ id: "c", windowId: "w1" });
  await run(store, host, "split");
  assert.deepEqual(store.state.panes, ["a", "c", "new-1"]);
  fired.closed.fire({ id: "c" });
  assert.deepEqual(store.state.panes, ["a", "new-1"]);
  assert.ok(!store.state.panes.includes("elsewhere"), "a tab from another window never gets a pane");
  assert.ok(seen.length >= 3);
});
