import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

import { blankFrame, isGpuiBundle, runScenario, transition } from "./gpui-ux-invariants.mjs";

const onMac = { skip: process.platform !== "darwin" && "macOS only" };

test("isGpuiBundle accepts local ardia builds and packaged GPUI release bundles only", onMac, () => {
  const dir = mkdtempSync(join(tmpdir(), "ac-gpui-bundle-"));
  const writePlist = (name, entries) => {
    const file = join(dir, name);
    const body = Object.entries(entries).map(([k, v]) => `<key>${k}</key><string>${v}</string>`).join("");
    writeFileSync(file, `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>${body}</dict></plist>`);
    return file;
  };
  try {
    assert.equal(isGpuiBundle(writePlist("local.plist", { CFBundleExecutable: "ardia" })), true);
    assert.equal(isGpuiBundle(writePlist("release.plist", { CFBundleExecutable: "Ardia", ArdiaMacApp: "gpui" })), true);
    assert.equal(isGpuiBundle(writePlist("legacy.plist", { CFBundleExecutable: "Ardia" })), false);
    assert.equal(isGpuiBundle(writePlist("rn.plist", { CFBundleExecutable: "Ardia", ArdiaMacApp: "react-native" })), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("one white, black or transparent compositor frame counts as a flash", () => {
  const fixture = { total: 10_000, white: 110, black: 340, transparent: 0 };
  assert.equal(blankFrame(fixture), undefined);
  for (const color of ["white", "black", "transparent"]) {
    assert.equal(blankFrame({ ...fixture, [color]: 9_700 }), color);
    assert.equal(blankFrame({ ...fixture, [color]: 9_699 }), undefined);
  }
  assert.equal(blankFrame({ blank: "capture returned no window content" }), "capture returned no window content");
  assert.equal(blankFrame({ ready: true }), undefined);
});

test("a white frame fails a transition even if the destination paints", async () => {
  const capture = { rows: [] };
  await assert.rejects(
    transition(capture, "open a local site", () => {
      capture.rows.push({ total: 100, white: 100 }, { total: 100, green: 100 });
    }, (frames) => frames.some((frame) => frame.green === 100)),
    /open a local site: a blank frame was visible/,
  );
});

test("a pending launch can finish after cancellation without starting checks or the next launch", async (t) => {
  const controller = new AbortController();
  const { promise, resolve } = Promise.withResolvers();
  const launch = t.mock.fn(() => promise);
  const check = t.mock.fn();
  const running = runScenario(controller.signal, launch, check);
  assert.equal(launch.mock.callCount(), 1);
  controller.abort();
  resolve({});
  await running;
  await runScenario(controller.signal, launch, check);
  assert.equal(check.mock.callCount(), 0);
  assert.equal(launch.mock.callCount(), 1);
});
