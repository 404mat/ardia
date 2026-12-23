import assert from "node:assert/strict";
import { test } from "node:test";
import { QUICK_COUNTS, QUICK_GATE_ROWS, gateVerdict, quickRoundProblems } from "./gate-verdict.mjs";
import { QUICK_ROW_NAMES, summary } from "./native-summary.mjs";
import { PREMAIN_ROW_NAMES } from "./premain.mjs";

const idle = (wakeups) => ({ total: { cpu: 0.5, wakeups: wakeups + 5 }, kinds: { browser: { cpu: 0.3, wakeups } } });
const window = (ms) => ({ window: ms, withContent: ms, firstPaint: ms + 40, firstFrame: ms + 20 });
const quickRun = ({ wakeups = 2, swipeP99 = 9, switched = QUICK_COUNTS.swipes, switchMs = 6, windowMs = 50, unopened = 600, opened = 30 } = {}) => ({
  idle: { tabs1: idle(wakeups) },
  tabSwitch: Array(QUICK_COUNTS.switches).fill(switchMs),
  throttled: { tabSwitch: 0 },
  swipe: { p99: swipeP99, max: swipeP99 + 2, turns: 40, switched, swipes: QUICK_COUNTS.swipes, unopened, opened: Array(QUICK_COUNTS.pageSwipes).fill(opened) },
  newWindow: Array.from({ length: QUICK_COUNTS.windows }, () => window(windowMs)),
});
const results = (overrides = {}, launchMs = 420) => ({
  meta: { quick: true, kind: "gpui", source: { version: "0.2.50-nightly.2", build: "143", cdhash: "abc" }, bundleSha: "gpui:x" },
  launch: Array.from({ length: 4 }, () => ({ window: launchMs, withContent: launchMs, js: null, firstPaint: launchMs + 60, firstFrame: launchMs + 40 })),
  session: [],
  windows: [],
  quick: [quickRun(overrides)],
});

test("a complete quick round has no problems, and the summary names all seven judged rows", () => {
  assert.deepEqual(quickRoundProblems(results()), []);
  const names = summary(results()).map((r) => r.name);
  for (const [, name, limit] of QUICK_GATE_ROWS) if (!limit.optional) assert.ok(names.includes(name), name);
  assert.equal(QUICK_GATE_ROWS.filter(([, , limit]) => !limit.optional).length, 7);
});

test("a quick round is invalid when a swipe didn't switch the profile, a sample is missing or it isn't a quick round", () => {
  assert.match(quickRoundProblems(results({ switched: QUICK_COUNTS.swipes - 1 })).join(), /profile swipes switched/);
  const short = results();
  short.quick[0].tabSwitch[2] = NaN;
  assert.match(quickRoundProblems(short).join(), /7 of 8 tab switches/);
  const stable = results();
  delete stable.meta.quick;
  assert.match(quickRoundProblems(stable).join(), /isn't a --quick round/);
  const launches = results();
  launches.launch.pop();
  assert.match(quickRoundProblems(launches).join(), /3 launches, wanted 4/);
});

test("the quick verdict judges only its seven rows and fails the one that got worse in both rounds", () => {
  const round = (candidate) => ({ control: summary(results()), candidate: summary(candidate) });
  const v = gateVerdict([round(results({ wakeups: 9 })), round(results({ wakeups: 9.5 }))], { rows: QUICK_GATE_ROWS });
  assert.deepEqual(v.rows.map((r) => r.label), QUICK_GATE_ROWS.map(([label]) => label));
  assert.deepEqual(v.fails, ["idle wakeups 1 tab, browser"]);
  assert.equal(v.rows.find((r) => r.name === QUICK_ROW_NAMES.swipeTurnP99).fail, false);
});

test("a profile swipe that shows its page later fails its own row, and a missing page time makes the round invalid", () => {
  const round = (candidate) => ({ control: summary(results()), candidate: summary(candidate) });
  const judged = (slower) => gateVerdict([round(results(slower)), round(results(slower))], { rows: QUICK_GATE_ROWS }).fails;
  assert.deepEqual(judged({ unopened: 730 }), ["swipe to an unopened profile → page"]);
  assert.deepEqual(judged({ unopened: 700 }), []);
  assert.deepEqual(judged({ opened: 55 }), ["swipe to an opened profile → page"]);
  assert.deepEqual(judged({ opened: 45 }), []);
  assert.match(quickRoundProblems(results({ unopened: NaN })).join(), /unopened profile didn't/);
  const short = results();
  short.quick[0].swipe.opened[1] = NaN;
  assert.match(quickRoundProblems(short).join(), /3 of 4 swipes to an opened profile/);
});

test("the same build on both sides passes: a few ms worse in both rounds is inside the row's limit", () => {
  const round = (control, candidate) => ({ control: summary(control), candidate: summary(candidate) });
  const v = gateVerdict([round(results({}, 441), results({}, 449)), round(results({}, 438), results({}, 463))], { rows: QUICK_GATE_ROWS });
  const launch = v.rows.find((r) => r.label === "launch → with content");
  assert.equal(launch.worseEveryRound, true);
  assert.equal(launch.fail, false);
  assert.deepEqual(v.fails, []);
});

test("energy rows are judged only from runs on an awake, unlocked screen, and a round without them is still valid", () => {
  const energy = (mW, display = { asleep: false, locked: false }) => ({
    display,
    videoPlaying: true,
    idle: { total: { cpu: 0.5, wakeups: 10, milliwatts: mW }, kinds: { browser: { cpu: 0.3 } }, framesPerSec: 0 },
    video: { total: { cpu: 5, wakeups: 100, milliwatts: mW * 10 }, kinds: {}, framesPerSec: 30 },
  });
  const withEnergy = (mW, display) => ({ ...results(), energy: [energy(mW, display)] });
  const round = (control, candidate) => ({ control: summary(control), candidate: summary(candidate) });
  const locked = gateVerdict([round(withEnergy(100, { locked: true }), withEnergy(400, { locked: true })), round(withEnergy(100, { locked: true }), withEnergy(400, { locked: true }))], { rows: QUICK_GATE_ROWS });
  assert.deepEqual(locked.problems, []);
  assert.equal(locked.rows.find((r) => r.label === "idle power, visible window").missing, true);
  const awake = gateVerdict([round(withEnergy(100), withEnergy(400)), round(withEnergy(110), withEnergy(420))], { rows: QUICK_GATE_ROWS });
  assert.ok(awake.fails.includes("idle power, visible window"));
});

test("a quick verdict with fewer than two rounds is invalid", () => {
  const round = { control: summary(results()), candidate: summary(results({ wakeups: 99 })) };
  const v = gateVerdict([round], { rows: QUICK_GATE_ROWS });
  assert.match(v.problems.join(), /at least 2 rounds/);
});

test("a library pulled into pre-main loading fails launch → before main(), and rounds without the mark stay valid", () => {
  const withPremain = (premain) => {
    const r = results();
    r.launch = r.launch.map((l) => ({ ...l, premain, premainOffCpu: premain / 2 }));
    return r;
  };
  const round = (control, candidate) => ({ control: summary(control), candidate: summary(candidate) });
  const label = "launch → before main()";
  const stall = gateVerdict([round(withPremain(30), withPremain(1900)), round(withPremain(32), withPremain(2400))], { rows: QUICK_GATE_ROWS });
  assert.deepEqual(stall.fails, [label]);
  const noise = gateVerdict([round(withPremain(30), withPremain(45)), round(withPremain(32), withPremain(60))], { rows: QUICK_GATE_ROWS });
  assert.equal(noise.rows.find((r) => r.label === label).worseEveryRound, true);
  assert.deepEqual(noise.fails, []);
  const unmarked = gateVerdict([round(results(), results()), round(results(), results())], { rows: QUICK_GATE_ROWS });
  assert.deepEqual(unmarked.problems, []);
  const row = unmarked.rows.find((r) => r.name === PREMAIN_ROW_NAMES.premain);
  assert.equal(row.missing, true);
  assert.match(row.unmeasured, /pre-main mark/);
});
