import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { liveCases, liveLoadFailure, navigationFailure, pageLoadFailure } from "./scroll-frames-live.mjs";

const bench = join(dirname(fileURLToPath(import.meta.url)), "scroll-frames.mjs");

test("each --url adds a trackpad and a wheel case for its page", () => {
  assert.deepEqual(liveCases(["amazon=https://www.amazon.de/dp/B0DTHS5J3G"]), [
    { id: "amazon/trackpad", page: "amazon", src: "trackpad", url: "https://www.amazon.de/dp/B0DTHS5J3G", noRaf: true },
    { id: "amazon/wheel", page: "amazon", src: "wheel", url: "https://www.amazon.de/dp/B0DTHS5J3G", noRaf: true },
  ]);
  for (const bad of ["https://x.example", "=https://x.example", "x=file:///etc/hosts", "x=https://", "x=javascript:1"])
    assert.throws(() => liveCases([bad]), /invalid --url/, bad);
});

test("a navigation that errors or never starts fails the case", () => {
  assert.equal(navigationFailure("https://x.example", { frameId: "f", loaderId: "l" }), null);
  assert.match(navigationFailure("https://x.example", { frameId: "f", errorText: "net::ERR_NAME_NOT_RESOLVED" }), /failed to load: net::ERR_NAME_NOT_RESOLVED/);
  assert.match(navigationFailure("https://x.example", undefined), /didn't start/);
});

test("a page that never finishes loading or lands on an error page fails the case", () => {
  assert.equal(liveLoadFailure("https://x.example", { loaded: true, location: "https://x.example/" }), null);
  assert.match(liveLoadFailure("https://x.example", { loaded: false, location: "https://x.example/" }), /didn't finish loading/);
  assert.match(liveLoadFailure("https://x.example", { loaded: true, location: "chrome-error://chromewebdata/" }), /ended on chrome-error/);
});

test("a local bench page that never gets ready fails the case", () => {
  assert.equal(pageLoadFailure("http://127.0.0.1:9571/article", true), null);
  assert.match(pageLoadFailure("http://127.0.0.1:9571/article", false), /article didn't finish loading/);
});

test("the bench lists --url cases and refuses a malformed one", () => {
  const listed = spawnSync(process.execPath, [bench, "--list", "--url", "rex=https://www.superlogical.com/rex"], { encoding: "utf8" });
  assert.equal(listed.status, 0, listed.stderr);
  assert.deepEqual(listed.stdout.trim().split("\n").slice(-2), ["rex/trackpad", "rex/wheel"]);
  const refused = spawnSync(process.execPath, [bench, "--list", "--url", "rex"], { encoding: "utf8" });
  assert.equal(refused.status, 64);
  assert.match(refused.stderr, /invalid --url "rex"/);
});
