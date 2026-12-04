#!/usr/bin/env node
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { GpuiControl, gpuiSeedSession, writeGpuiAccess } from "./benchmarks/desktop/gpui-driver.mjs";
import { devtools, launch, sleep } from "./lib/instance.mjs";
import { judgeRound } from "./lib/page-stretch-verdict.mjs";

const usage = `Checks that a page is never left drawn away from where it takes clicks after a trackpad rubber-band:
the page's elastic stretch must spring back to 0 px, and a click on what is drawn must reach that element.

  node scripts/page-stretch-check.mjs <Ardia.app> [--reps N] [--port CDP] [--page-port HTTP]

It opens a hidden instance on a page whose top band is the page's own and whose lower part is a cross-site iframe.
Each round first holds a real phased trackpad stretch over the band (scripts/agent/trackpad) and captures it, so the
round knows the page stretches there, lifts and lets it settle. Then one trackpad run stretches it again, lifts, and
puts the fingers straight back down over the iframe for a second scroll, as a quick second flick does (#6249).
The page and the iframe log when their wheel events arrive and the iframe how far it scrolled, so a round only counts
when the second scroll reached the iframe within 100 ms of the page's last one (Chromium holds a lift that long) and
scrolled it by everything that was posted. A round is ok, failed (left stretched, the click on the drawn band missed,
or the iframe lost part of its scroll), or not exercised (the timing or delivery didn't happen as posted).
Prints one JSON line per round. Exits 0 when every round is ok, 1 when any failed, 3 when none failed but some were
not exercised, and 2 on a usage error. The page port and the port after it serve the two sites. macOS only. It reads
the page's own compositor frame over CDP, so it works with the screen locked.`;

const { values: opt, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    reps: { type: "string", default: "3" },
    port: { type: "string", default: "9761" },
    "page-port": { type: "string", default: "9762" },
    help: { type: "boolean", short: "h", default: false },
  },
});
const whole = (text, low, high) => /^\d+$/.test(text) && Number(text) >= low && Number(text) <= high ? Number(text) : null;
const reps = whole(opt.reps, 1, 100);
const cdpPort = whole(opt.port, 1024, 65535);
const pagePort = whole(opt["page-port"], 1024, 65534);
if (opt.help || positionals.length !== 1 || reps === null || cdpPort === null || pagePort === null) {
  console.log(usage);
  process.exit(opt.help ? 0 : 2);
}
if (process.platform !== "darwin") {
  console.error("page-stretch-check: macOS only");
  process.exit(2);
}

const app = positionals[0];
const trackpad = join(dirname(fileURLToPath(import.meta.url)), "agent", "trackpad");
const framePort = pagePort + 1;
const BAND_TOP = 120;
const BAND_HEIGHT = 30;
const HELD_LIFT_MS = 100;
const STRETCH = { dy: -30, steps: 12 };
const SECOND = { dy: 30, steps: 4 };
const SECOND_POSTED_PX = SECOND.dy * (SECOND.steps + 1);

const rows = (n) => Array.from({ length: n }, (_, i) => `<div style="height:40px;border-bottom:1px solid #ddd">row ${i}</div>`).join("");
const clock = "performance.timeOrigin + performance.now()";
const PAGE = `<!doctype html><meta charset=utf-8><title>stretch</title><style>html,body{margin:0;height:100%;background:#fff}
#band{position:absolute;left:0;right:0;top:${BAND_TOP}px;height:${BAND_HEIGHT}px;background:#ff00ff}
iframe{position:absolute;left:0;top:220px;width:100%;height:calc(100% - 220px);border:0}</style>
<div id=band></div><iframe id=frame src="http://localhost:${framePort}/inner"></iframe>
<script>
window.__hits = [];
window.__page = { lastWheelAt: 0, wheels: 0 };
window.__inner = null;
addEventListener("mousedown", (e) => __hits.push([e.target.id || e.target.tagName, e.clientX, e.clientY]), true);
addEventListener("wheel", () => { __page.lastWheelAt = ${clock}; __page.wheels++; }, { passive: true });
addEventListener("message", (e) => { if (e.data && e.data.inner) __inner = e.data.inner; });
</script>`;
const INNER = `<!doctype html><meta charset=utf-8><body style="margin:0;background:#f4f4f4">${rows(200)}<script>
scrollTo(0, 1e9);
const state = { firstWheelAt: 0, wheels: 0, startY: scrollY, y: scrollY };
const report = () => parent.postMessage({ inner: { ...state, y: scrollY } }, "*");
addEventListener("wheel", () => { if (!state.wheels) state.firstWheelAt = ${clock}; state.wheels++; report(); }, { passive: true });
addEventListener("scroll", report, { passive: true });
addEventListener("message", (e) => { if (e.data === "reset") { state.firstWheelAt = 0; state.wheels = 0; state.startY = scrollY; report(); } });
report();
</script>`;
const serve = (port, host) => new Promise((resolve) => {
  const server = createServer((req, res) => {
    res.writeHead(200, { "content-type": "text/html", "cache-control": "no-store" });
    res.end(req.url.startsWith("/inner") ? INNER : PAGE);
  });
  server.listen(port, host, () => resolve(server));
});

function windowOf(pid) {
  const all = JSON.parse(execFileSync("osascript", ["-l", "JavaScript", "-e",
    `ObjC.import("CoreGraphics"); JSON.stringify(ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionAll, 0)))
     .filter((w) => w.kCGWindowOwnerPID === ${pid} && w.kCGWindowBounds.Width >= 600).map((w) => ({ id: w.kCGWindowNumber, on: !!w.kCGWindowIsOnscreen, b: w.kCGWindowBounds })))`],
  { encoding: "utf8", timeout: 20000 }));
  return all.find((w) => w.on) ?? all[0];
}

function bandRow(png, x) {
  const bmp = png.replace(/\.png$/, ".bmp");
  const converted = spawnSync("sips", ["-s", "format", "bmp", png, "--out", bmp], { encoding: "utf8", timeout: 20000 });
  if (converted.status !== 0 || !existsSync(bmp)) return null;
  const b = readFileSync(bmp);
  unlinkSync(bmp);
  const off = b.readUInt32LE(10), w = b.readInt32LE(18), hRaw = b.readInt32LE(22), bpp = b.readUInt16LE(28);
  const h = Math.abs(hRaw), stride = Math.floor((bpp * w + 31) / 32) * 4, bytes = bpp / 8;
  const column = Math.min(w - 1, Math.round(x));
  for (let row = 0; row < h; row++) {
    const i = off + (hRaw > 0 ? h - 1 - row : row) * stride + column * bytes;
    if (b[i + 2] > 200 && b[i] > 200 && b[i + 1] < 90) return row;
  }
  return null;
}

const data = mkdtempSync(join(homedir(), ".psc-"));
chmodSync(data, 0o700);
writeGpuiAccess(data);
const servers = [await serve(pagePort, "127.0.0.1"), await serve(framePort, "::")];
const inst = await launch(app, {
  data, port: cdpPort, js: "none", ready: false, onboarded: true,
  session: gpuiSeedSession(`http://127.0.0.1:${pagePort}/`, { warnBeforeQuitting: false }),
  files: { "telemetry.json": { sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 } },
  env: { ARDIA_TEST_INPUT: "1" },
});
let control = null;
const tally = { ok: 0, failed: 0, "not-exercised": 0 };
try {
  control = await GpuiControl.open(data, { timeoutMs: 60000 });
  let target = null;
  for (const end = Date.now() + 30000; !target && Date.now() < end; await sleep(200)) {
    target = (await inst.targets()).find((t) => t.type === "page" && t.url.startsWith(`http://127.0.0.1:${pagePort}/`));
  }
  if (!target) throw new Error("the seeded tab never loaded");
  const page = await devtools(target);
  const windows = await control.call("windows", {}, 15000);
  const windowId = (windows.result?.windows ?? windows.result)?.[0]?.id;
  let win = null;
  for (const end = Date.now() + 15000; !win && Date.now() < end; await sleep(500)) win = windowOf(inst.pid);
  if (!win || !windowId) throw new Error("no window");
  const capture = async (name) => {
    const png = join(data, `${name}.png`);
    const shot = await page.send("Page.captureScreenshot", { format: "png", fromSurface: true }, { timeout: 15000 });
    writeFileSync(png, Buffer.from(shot.data, "base64"));
    const { width, scale } = await page.eval("({ width: innerWidth, scale: devicePixelRatio })");
    const row = bandRow(png, width * 0.75 * scale);
    unlinkSync(png);
    return row === null ? null : Math.round(row / scale);
  };
  const settle = async (name, rest, ms) => {
    let row = null;
    for (const end = Date.now() + ms; row !== rest && Date.now() < end; await sleep(100)) row = await capture(name);
    return row;
  };
  const click = async (x, y) => {
    await page.eval("__hits.length = 0");
    await control.call("input", { window: windowId, actions: [{ type: "click", x: Math.round(x), y: Math.round(y), native: true }] }, 15000);
    for (const end = Date.now() + 2000; Date.now() < end; await sleep(50)) {
      const hit = await page.eval("__hits[0] || null");
      if (hit) return hit;
    }
    return null;
  };
  const scroll = (args) => {
    const run = spawnSync(trackpad, [inst.pid, win.id, ...args].map(String), { encoding: "utf8", timeout: 60000 });
    if (run.status !== 0) throw new Error(`trackpad ${args.join(" ")}: ${run.stderr || run.error}`);
  };
  for (let round = 0; round < reps; round++) {
    await page.send("Page.navigate", { url: `http://127.0.0.1:${pagePort}/?round=${round}` });
    for (const end = Date.now() + 15000; Date.now() < end; await sleep(150)) {
      if (await page.eval("document.readyState === 'complete' && !!window.__hits && !!window.__inner").catch(() => false)) break;
    }
    const calibration = await click(win.b.Width * 0.6, 150);
    if (!calibration) throw new Error("a native click never reached the page");
    const origin = { x: win.b.Width * 0.6 - calibration[1], y: 150 - calibration[2] };
    const width = await page.eval("innerWidth");
    const header = [Math.round(origin.x + width * 0.75), Math.round(origin.y + 60)];
    const frame = [Math.round(origin.x + width * 0.5), Math.round(origin.y + 500)];
    const rest = await settle("rest", BAND_TOP, 5000);
    scroll([...header, STRETCH.dy, STRETCH.steps, "hold"]);
    const held = await capture("held");
    scroll([...header, 0, 0, "end"]);
    await settle("released", rest, 3000);
    await page.eval("__page.lastWheelAt = 0; __page.wheels = 0; document.getElementById('frame').contentWindow.postMessage('reset', '*')");
    for (const end = Date.now() + 2000; Date.now() < end; await sleep(50)) {
      if (await page.eval("!!__inner && __inner.wheels === 0")) break;
    }
    scroll([...header, STRETCH.dy, STRETCH.steps, "retouch", ...frame, SECOND.dy, SECOND.steps]);
    const after = await settle("after", rest, 2500);
    let inner = null;
    for (const end = Date.now() + 2000; Date.now() < end; await sleep(100)) {
      inner = await page.eval("__inner");
      if (inner && inner.startY - inner.y >= SECOND_POSTED_PX) break;
    }
    const pageWheels = await page.eval("__page");
    const hit = after === null ? null : await click(origin.x + width * 0.75, origin.y + after + BAND_HEIGHT / 2);
    const measured = {
      heldPx: held !== null && rest !== null ? held - rest : null,
      leftPx: after !== null && rest !== null ? after - rest : null,
      hit: hit?.[0] ?? null,
      gapMs: inner?.wheels && pageWheels.wheels ? Math.round(inner.firstWheelAt - pageWheels.lastWheelAt) : null,
      innerWheels: inner?.wheels ?? 0,
      innerScrolledPx: inner ? Math.round(inner.startY - inner.y) : null,
    };
    const verdict = judgeRound(measured, { holdMs: HELD_LIFT_MS, postedPx: SECOND_POSTED_PX });
    tally[verdict.status]++;
    console.log(JSON.stringify({ round, ...verdict, ...measured }));
  }
  page.close();
} catch (error) {
  tally.failed++;
  console.log(JSON.stringify({ error: String(error?.message || error) }));
} finally {
  control?.close();
  await inst.quit().catch(() => inst.kill());
  for (const server of servers) server.close();
  rmSync(data, { recursive: true, force: true });
}
console.log(JSON.stringify({ check: "page-stretch", rounds: reps, ...tally }));
process.exit(tally.failed ? 1 : tally["not-exercised"] ? 3 : 0);
