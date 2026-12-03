import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { parseArgs } from "node:util";
import { binaryOf, launch, processTable } from "../../lib/instance.mjs";
import { gpuiSeedSession, isGpuiApp } from "./gpui-driver.mjs";

const help = `Usage: node scripts/benchmarks/desktop/byte-ledger.mjs --app <scratch GPUI.app>
  --out <private scratch root> --interface <physical interface> --revision <app commit>
  [--url <https URL>] [--seconds <window, default 30>]

Launch a fresh hidden instance and print a JSON ledger of attributed IP bytes.
Omit --url for an about:blank startup. tcpdump needs noninteractive sudo.`;

const empty = () => ({ sent: 0, received: 0, packets: 0 });
const add = (total, row) => {
  total.sent += row.sent;
  total.received += row.received;
  total.packets += row.packets;
};

function record(rows, line, window) {
  const packet = /^(\d+\.\d+) \(([^)]*)\) IP(6)? \(/.exec(line);
  if (!packet) return;
  const [, timestamp, meta, v6] = packet;
  const at = Number(timestamp) * 1000;
  if (at < window.start || at >= window.end) return;
  const direction = /, (in|out)$/.exec(meta)?.[1];
  const pid = Number(/(?:^|, )proc (\d+)/.exec(meta)?.[1]);
  const effective = Number(/(?:^|, )eproc (\d+)/.exec(meta)?.[1]);
  if (!direction || (!pid && !effective)) return;
  const length = (v6 ? /payload length: (\d+)/ : /\blength (\d+)\)/).exec(line)?.[1];
  const key = `${pid || 0},${effective || 0}`;
  const row = rows.get(key) ?? { pid, effective, ...empty(), unreadable: 0 };
  rows.set(key, row);
  if (length === undefined) {
    row.unreadable++;
    return;
  }
  row[direction === "out" ? "sent" : "received"] += Number(length) + (v6 ? 40 : 0);
  row.packets++;
}

async function capture(iface, signal) {
  const rows = new Map();
  const window = { start: Infinity, end: Infinity };
  const child = spawn("/usr/bin/sudo", ["-n", "/usr/bin/perl", "-e",
    'alarm(120); print STDERR "capture-pid=$$\\n"; exec @ARGV or die $!;',
    "/usr/sbin/tcpdump", "-i", `pktap,${iface}`, "-nvKl", "-tt", "-s", "256", "-k", "PD",
    "ip or ip6"], { stdio: ["ignore", "pipe", "pipe"] });
  let stderr = "";
  let failure;
  let exited = false;
  child.stderr.setEncoding("utf8").on("data", (chunk) => { stderr += chunk; });
  child.on("error", (error) => { failure = error; });
  createInterface({ input: child.stdout }).on("line", (line) => record(rows, line, window));
  const closed = new Promise((resolve) => child.once("close", (code) => {
    exited = true;
    resolve(code);
  }));
  const stop = async () => {
    const pid = /^capture-pid=(\d+)$/m.exec(stderr)?.[1];
    if (!exited && pid) execFileSync("/usr/bin/sudo", ["-n", "/bin/kill", "-INT", pid], { timeout: 5000 });
    return closed;
  };
  try {
    const deadline = Date.now() + 5000;
    while (!exited && !stderr.includes("listening on") && Date.now() < deadline) await delay(25, undefined, { signal });
    if (exited || !stderr.includes("listening on")) throw new Error(`tcpdump did not start: ${failure ?? stderr.trim()}`);
  } catch (error) {
    await stop();
    throw error;
  }
  return {
    rows,
    begin(seconds) {
      window.start = Date.now();
      window.end = window.start + seconds * 1000;
      return window.end;
    },
    begin(seconds) {
      window.start = Date.now();
      window.end = window.start + seconds * 1000;
      return window.end;
    },
    async finish() {
      if (await stop() !== 0 || !/^0 packets dropped by kernel$/m.test(stderr)) {
        throw new Error(`tcpdump did not finish with zero kernel drops: ${failure ?? stderr.trim()}`);
      }
    },
  };
}

function rememberHelpers(instance, helpers) {
  const table = processTable(["pid", "ppid", "command"]);
  if (table.status !== 0) throw new Error("ps could not list the benchmark's processes");
  for (const line of table.stdout.split("\n")) {
    const match = /^\s*(\d+)\s+(\d+)\s+(.*)$/.exec(line);
    if (!match) continue;
    const [, pid, parent, command] = match;
    if (Number(parent) === instance.pid && command.startsWith(`${instance.app}/Contents/Frameworks/Chromium Framework.framework/`)) {
      helpers.add(Number(pid));
    }
  }
}

function ledger(rows, pid, helpers) {
  const processes = { app: empty(), chromiumHelpers: empty() };
  for (const row of rows.values()) {
    const owner = [row.effective, row.pid].find((id) => id === pid || helpers.has(id));
    if (!owner) continue;
    if (row.unreadable) throw new Error(`Could not read ${row.unreadable} attributed IP packet lengths`);
    add(owner === pid ? processes.app : processes.chromiumHelpers, row);
  }
  const total = empty();
  for (const row of Object.values(processes)) add(total, row);
  return { processes, total };
}

async function verifyPage(instance, url, end) {
  const page = await instance.page((target) => target.url === url, { timeout: 1000 });
  try {
    const loaded = await page.eval(`(() => {
      const nav = performance.getEntriesByType("navigation")[0];
      return nav?.responseStatus >= 200 && nav.responseStatus < 300 && nav.loadEventEnd > 0
        ? performance.timeOrigin + nav.loadEventEnd : null;
    })()`, { timeout: 1000 });
    if (!loaded || loaded >= end) throw new Error("The HTTPS document did not finish loading in the capture window");
  } finally { page.close(); }
}

async function main() {
  const { values } = parseArgs({ options: {
    app: { type: "string" }, out: { type: "string" }, interface: { type: "string" },
    revision: { type: "string" }, url: { type: "string", default: "about:blank" },
    seconds: { type: "string", default: "30" }, help: { type: "boolean", short: "h" },
  } });
  if (values.help) return console.log(help);
  const seconds = Number(values.seconds);
  if (!values.app || !values.out || !/^en\d+$/.test(values.interface ?? "") ||
      !/^[\da-f]{40}$/.test(values.revision ?? "") || !Number.isInteger(seconds) || seconds < 5 || seconds > 60) {
    throw new Error(help);
  }
  const page = new URL(values.url);
  if (page.href !== "about:blank" && (page.protocol !== "https:" || page.username || page.password)) {
    throw new Error("Use about:blank or an HTTPS URL without credentials");
  }
  const app = realpathSync(values.app);
  if (process.platform !== "darwin" || app.startsWith("/Applications/") || !isGpuiApp(app)) {
    throw new Error("Pass a scratch macOS GPUI bundle");
  }
  mkdirSync(values.out, { recursive: true, mode: 0o700 });
  const data = mkdtempSync(join(realpathSync(values.out), "ledger-"));
  const signal = new AbortController();
  for (const name of ["SIGINT", "SIGTERM"]) process.once(name, () => signal.abort());
  const version = (key) => execFileSync("/usr/bin/plutil", ["-extract", key, "raw", join(app, "Contents/Info.plist")], { encoding: "utf8" }).trim();
  const build = { version: version("CFBundleShortVersionString"), number: version("CFBundleVersion"), revision: values.revision };

  const helpers = new Set();
  const dataArg = `--data-dir=${data}`;
  const command = `${binaryOf(app)} ${dataArg}`;
  const tap = await capture(values.interface, signal.signal);
  let instance;
  const end = tap.begin(seconds);
  try {
    instance = await launch(app, { data, js: "none", ready: false, onboarded: true,
      args: [dataArg], session: gpuiSeedSession(page.href), startTimeout: seconds * 1000,
      teardown() {
        const own = processTable(["pid", "command"]).stdout.split("\n")
          .map((line) => /^\s*(\d+)\s+(.*)$/.exec(line))
          .find((row) => row?.[2] === command);
        if (own) process.kill(Number(own[1]), "SIGTERM");
      } });
    while (Date.now() < end) {
      rememberHelpers(instance, helpers);
      await delay(Math.max(0, Math.min(250, end - Date.now())), undefined, { signal: signal.signal });
    }
    if (!helpers.size || !instance.stillOwned()) throw new Error(`The Chromium instance did not run through the capture window: ${instance.log}`);
    if (page.protocol === "https:") await verifyPage(instance, page.href, end);
  } finally {
    try { await tap.finish(); } finally { await instance?.quit(); }
  }
  const totals = ledger(tap.rows, instance.pid, helpers);
  if (page.protocol === "https:" && (!totals.total.sent || !totals.total.received)) {
    throw new Error("The HTTPS scenario produced no bidirectional traffic on the selected interface");
  }
  console.log(JSON.stringify({ build, url: page.href, interface: values.interface, seconds, ...totals }, null, 2));
}

main().catch((error) => { console.error(error.message); process.exitCode = 1; });
