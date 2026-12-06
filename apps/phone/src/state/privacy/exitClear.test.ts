import assert from "node:assert/strict";
import { test } from "node:test";
import { answerLeavesForPage, exitClear, leavingSignal, mediaKeepsPageAlive, type ExitClearMoment } from "./exitClear.ts";

type Phone = {
  enabled: boolean;
  marked: boolean;
  waits: boolean;
  tabsAndHistory: boolean;
  websiteData: boolean;
  websiteFails: boolean;
  cleared: ExitClearMoment[];
  calls: string[];
  finishWebsite: (() => void) | null;
  holdsWebsite: boolean;
};

function phone(start: Partial<Phone> = {}) {
  const state: Phone = { enabled: true, marked: false, waits: false, tabsAndHistory: true, websiteData: true, websiteFails: false, cleared: [], calls: [], finishWebsite: null, holdsWebsite: false, ...start };
  const clear = exitClear({
    enabled: () => state.enabled,
    sessionMarked: () => state.marked,
    markSession: (marked) => {
      state.calls.push(`mark ${marked}`);
      state.marked = marked;
    },
    mustWait: () => state.waits,
    clearTabsAndHistory: () => {
      state.calls.push("tabsAndHistory");
      state.tabsAndHistory = false;
    },
    clearWebsiteData: () => {
      state.calls.push("websiteData");
      if (state.websiteFails) return Promise.reject(new Error("store unavailable"));
      if (state.holdsWebsite)
        return new Promise<void>((resolve) => {
          state.finishWebsite = () => {
            state.websiteData = false;
            resolve();
          };
        });
      state.websiteData = false;
      return Promise.resolve();
    },
    cleared: (moment) => void state.cleared.push(moment),
  });
  return { state, clear };
}

test("with the setting off nothing is cleared or marked on launch, return or leaving", async () => {
  const { state, clear } = phone({ enabled: false, marked: true });
  assert.equal(await clear.launched(), false);
  clear.becameActive();
  assert.equal(await clear.left(), false);
  assert.deepEqual(state.calls, []);
  assert.equal(state.tabsAndHistory, true);
  assert.equal(state.websiteData, true);
});

test("leaving clears tabs and history before website data, counts it and unmarks the session", async () => {
  const { state, clear } = phone({ marked: true });
  assert.equal(await clear.left(), true);
  assert.deepEqual(state.calls, ["tabsAndHistory", "websiteData", "mark false"]);
  assert.equal(state.tabsAndHistory, false);
  assert.equal(state.websiteData, false);
  assert.deepEqual(state.cleared, ["leaving"]);
  assert.equal(state.marked, false);
});

test("a launch after a session that never cleared clears everything and keeps the new session marked", async () => {
  const { state, clear } = phone({ marked: true });
  assert.equal(await clear.launched(), true);
  assert.deepEqual(state.cleared, ["launch"]);
  assert.equal(state.tabsAndHistory, false);
  assert.equal(state.websiteData, false);
  assert.equal(state.marked, true);
});

test("a launch after a session that cleared on leaving clears nothing and marks the new session", async () => {
  const { state, clear } = phone({ marked: false });
  assert.equal(await clear.launched(), false);
  assert.deepEqual(state.calls, ["mark true"]);
  assert.equal(state.tabsAndHistory, true);
  assert.equal(state.marked, true);
});

test("the app killed in the background after leaving without finishing is cleared on the next launch", async () => {
  const first = phone({ marked: false });
  await first.clear.launched();
  first.state.websiteFails = true;
  assert.equal(await first.clear.left(), false);
  assert.equal(first.state.marked, true);
  assert.deepEqual(first.state.cleared, []);
  const next = phone({ marked: first.state.marked });
  assert.equal(await next.clear.launched(), true);
  assert.deepEqual(next.state.cleared, ["launch"]);
  assert.equal(next.state.websiteData, false);
});

test("coming back marks the session again, so a crash while in front still clears on the next launch", async () => {
  const { state, clear } = phone({ marked: true });
  await clear.left();
  assert.equal(state.marked, false);
  clear.becameActive();
  assert.equal(state.marked, true);
  const relaunched = phone({ marked: state.marked });
  assert.equal(await relaunched.clear.launched(), true);
});

test("a return before website data finishes clearing keeps the new session marked", async () => {
  const { state, clear } = phone({ marked: true, holdsWebsite: true });
  const leaving = clear.left();
  clear.becameActive();
  state.finishWebsite?.();
  assert.equal(await leaving, true);
  assert.equal(state.marked, true);
});

test("leaving while a page waits for a picker or media keeps playing clears nothing and keeps the session marked", async () => {
  const { state, clear } = phone({ marked: true, waits: true });
  assert.equal(await clear.left(), false);
  assert.deepEqual(state.calls, []);
  assert.equal(state.marked, true);
});

test("turning the setting on marks the session and turning it off unmarks it", () => {
  const { state, clear } = phone({ marked: false });
  clear.turnedOn();
  assert.equal(state.marked, true);
  clear.turnedOn();
  assert.deepEqual(state.calls, ["mark true"]);
  clear.turnedOff();
  assert.equal(state.marked, false);
});

test("media keeps its page only while it plays and would keep playing once Ardia leaves", () => {
  const video = { state: "playing" as const, hasVideo: true };
  const music = { state: "playing" as const, hasVideo: false };
  assert.equal(mediaKeepsPageAlive([], true, true), false);
  assert.equal(mediaKeepsPageAlive([{ ...video, state: "paused" }], true, true), false);
  assert.equal(mediaKeepsPageAlive([music], true, false), true);
  assert.equal(mediaKeepsPageAlive([music], false, true), false);
  assert.equal(mediaKeepsPageAlive([video], false, true), true);
  assert.equal(mediaKeepsPageAlive([video], false, false), false);
});

test("only a picker, photo, video or an allowed site permission sends Ardia away for the page", () => {
  const chooser = { kind: "fileChooser" };
  for (const type of ["pickFiles", "takePhoto", "recordVideo"]) assert.equal(answerLeavesForPage(chooser, { type }), true);
  for (const type of ["dismiss", "files"]) assert.equal(answerLeavesForPage(chooser, { type }), false);
  assert.equal(answerLeavesForPage({ kind: "permission" }, { type: "accept" }), true);
  assert.equal(answerLeavesForPage({ kind: "permission" }, { type: "dismiss" }), false);
  for (const kind of ["alert", "confirm", "prompt", "openExternal", "httpAuthentication"]) assert.equal(answerLeavesForPage({ kind }, { type: "accept" }), false);
});

test("iPhone clears when the app goes to the background, Android only once its activity stops, not on a pause for a system sheet", () => {
  assert.equal(leavingSignal("ios"), "appState");
  assert.equal(leavingSignal("android"), "hostHidden");
});
