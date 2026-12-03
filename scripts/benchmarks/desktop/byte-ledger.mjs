import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream, existsSync, mkdirSync, mkdtempSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { binaryOf, devtools, launch, processInfo, processTable, withCleanup } from "../../lib/instance.mjs";
import { gpuiSeedSession, isGpuiApp } from "./gpui-driver.mjs";

const help = `Usage: node scripts/benchmarks/desktop/byte-ledger.mjs --app <scratch GPUI.app>
  --out <private scratch root> --interface <physical interface> --revision <app commit>
  [--url <https URL>] [--seconds <window, default 30>]

Launch a fresh hidden instance and print a JSON ledger of attributed IP bytes.
Omit --url for an about:blank startup. The capture runs tcpdump under a Perl
supervisor using noninteractive sudo. Use the Mac's active physical default
interface. The run requires bidirectional Chromium traffic.`;

const supervisor = `
my $pid = fork();
die "fork: $!" unless defined $pid;
if ($pid == 0) {
  close STDIN;
  exec @ARGV or die "exec: $!";
}
$SIG{ALRM} = sub { die "capture deadline exceeded\\n"; };
alarm 120;
eval { <STDIN> };
my $timed_out = $@;
kill 'INT', $pid;
$SIG{ALRM} = sub { kill 'KILL', $pid; };
alarm 5;
waitpid($pid, 0);
die $timed_out if $timed_out;
exit(($? & 127) ? 128 + ($? & 127) : $? >> 8);
`;

const empty = () => ({ sent: 0, received: 0, packets: 0 });
const add = (total, row) => {
  total.sent += row.sent;
  total.received += row.received;
  total.packets += row.packets;
};

export function record(rows, line, window) {
  const packet = /^(\d+\.\d+) \(([^)]*)\) (.*)$/.exec(line);
  if (!packet) return;
  const [, timestamp, meta, header] = packet;
  const at = Number(timestamp) * 1000;
  if (at < window.start || at >= window.end) return;
  const direction = /, (in|out)$/.exec(meta)?.[1];
  const pid = Number(/(?:^|, )proc (\d+)/.exec(meta)?.[1]);
  const effective = Number(/(?:^|, )eproc (\d+)/.exec(meta)?.[1]);
  if (!pid && !effective) return;
  const v6 = header.startsWith("IP6 (");
  const length = Number((v6 ? /^IP6 \(.*?payload length: (\d+)/ : /^IP \(.*?\blength (\d+)(?=[,)])/)
    .exec(header)?.[1]);
  const key = `${pid || 0},${effective || 0}`;
  const row = rows.get(key) ?? { pid, effective, last: at, ...empty(), unreadable: 0 };
  row.last = Math.max(row.last, at);
  rows.set(key, row);
  const emptyV6 = v6 && length === 0 && /next-header [^(]*\(59\)/.test(header);
  if (!direction || (!length && !emptyV6)) {
    row.unreadable++;
    return;
  }
  row[direction === "out" ? "sent" : "received"] += length + (v6 ? 40 : 0);
  row.packets++;
}

async function capture(iface, signal) {
  const rows = new Map();
  const window = { start: Infinity, end: Infinity };
  const child = spawn("/usr/bin/sudo", ["-n", "/usr/bin/perl", "-e", supervisor,
    "/usr/sbin/tcpdump", "-i", `pktap,${iface}`, "--immediate-mode", "-B", "8192", "-nvKl", "-tt", "-s", "256", "-k", "PD",
    "ip or ip6"], { stdio: ["pipe", "pipe", "pipe"], env: { ...process.env, LC_ALL: "C" } });
  let stderr = "";
  let failure;
  let exited = false;
  child.stderr.setEncoding("utf8").on("data", (chunk) => { stderr += chunk; });
  child.on("error", (error) => { failure = error; });
  child.stdin.on("error", (error) => { failure ??= error; });
  createInterface({ input: child.stdout }).on("line", (line) => record(rows, line, window));
  const closed = new Promise((resolve) => child.once("close", (code) => {
    exited = true;
    resolve(code);
  }));
  const stop = async () => {
    child.stdin.end();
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
    begin(start, seconds) {
      window.start = start;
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

function processes() {
  const table = processTable(["pid", "ppid", "command"]);
  if (table.status !== 0) throw new Error("ps could not list the benchmark's processes");
  return table.stdout.split("\n").map((line) => /^\s*(\d+)\s+(\d+)\s+(.*)$/.exec(line)).filter(Boolean)
    .map(([, pid, parent, args]) => ({ pid: Number(pid), parent: Number(parent), args }));
}

export function observeHelpers(rows, command, helperPrefix, helpers, now) {
  const app = rows.find(({ args }) => args === command);
  const visible = new Set(rows.filter(({ parent, args }) => parent === app?.pid && args.startsWith(helperPrefix)).map(({ pid }) => pid));
  const activePids = new Set(rows.map(({ pid }) => pid));
  for (const [pid, seen] of helpers) {
    if (visible.has(pid) && seen.until === Infinity) seen.last = now;
    else if (activePids.has(pid)) seen.until = seen.last;
    else if (seen.until === Infinity) seen.until = now;
  }
  for (const pid of visible) {
    if (!helpers.has(pid)) helpers.set(pid, { last: now, until: Infinity });
  }
}

export function ledger(rows, pid, helpers) {
  const processes = { app: empty(), chromiumHelpers: empty() };
  for (const row of rows.values()) {
    const owner = [row.effective, row.pid].find((id) => id === pid || helpers.has(id));
    if (!owner) continue;
    if (row.last > (helpers.get(owner)?.until ?? Infinity)) throw new Error(`Packet ownership changed during the run for helper PID ${owner}`);
    if (row.unreadable) throw new Error(`Could not read ${row.unreadable} attributed IP packet headers`);
    add(owner === pid ? processes.app : processes.chromiumHelpers, row);
  }
  const total = empty();
  for (const row of Object.values(processes)) add(total, row);
  if (!processes.chromiumHelpers.sent || !processes.chromiumHelpers.received) {
    throw new Error("No bidirectional Chromium traffic was captured on the selected interface");
  }
  return { processes, total };
}

async function verifyPage(instance, url, end) {
  const response = await fetch(`http://127.0.0.1:${instance.port}/json/list`, { signal: AbortSignal.timeout(1000) });
  const target = (await response.json()).find((target) => target.type === "page" && target.url === url);
  if (!target) throw new Error("The HTTPS document did not reach the supplied URL");
  const page = await devtools(target, { connectTimeout: 1000 });
  try {
    const loaded = await page.eval(`(() => {
      const nav = performance.getEntriesByType("navigation")[0];
      return nav?.responseStatus >= 200 && nav.responseStatus < 300 && nav.loadEventEnd > 0
        ? performance.timeOrigin + nav.loadEventEnd : null;
    })()`, { timeout: 1000 });
    if (!loaded || loaded >= end) throw new Error("The HTTPS document did not finish loading in the capture window");
  } finally { page.close(); }
}

async function stopPendingApp(command) {
  const app = processes().find(({ args }) => args === command);
  if (!app) return;
  const { pid } = app;
  const owned = () => processInfo(pid)?.command === command;
  const kill = (signal) => {
    if (!owned()) return;
    try { process.kill(pid, signal); } catch (error) { if (error.code !== "ESRCH") throw error; }
  };
  kill("SIGTERM");
  const end = Date.now() + 2000;
  while (owned() && Date.now() < end) await delay(50);
  kill("SIGKILL");
}

async function sha256(path) {
  const hash = createHash("sha256");
  for await (const bytes of createReadStream(path)) hash.update(bytes);
  return hash.digest("hex");
}

async function identity(app, binary, chromiumBinary, revision) {
  const read = (tool, args) => execFileSync(tool, args, { encoding: "utf8" }).trim();
  const plist = (key) => read("/usr/bin/plutil", ["-extract", key, "raw", join(app, "Contents/Info.plist")]);
  const [binarySha256, chromiumSha256] = await Promise.all([sha256(binary), sha256(chromiumBinary)]);
  return {
    build: {
      version: plist("CFBundleShortVersionString"), number: plist("CFBundleVersion"),
      reportedSourceRevision: revision, binarySha256, chromiumSha256,
    },
    host: {
      model: read("/usr/sbin/sysctl", ["-n", "hw.model"]), arch: process.arch,
      macOS: read("/usr/bin/sw_vers", ["-productVersion"]), osBuild: read("/usr/bin/sw_vers", ["-buildVersion"]),
    },
  };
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
  let link;
  try {
    link = execFileSync("/sbin/ifconfig", [values.interface], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  } catch (error) {
    throw new Error(`Could not inspect ${values.interface}: ${error.stderr?.trim() || error.message}`);
  }
  if (!/^\s*status: active$/m.test(link)) throw new Error(`Interface ${values.interface} is inactive`);
  const route = execFileSync("/sbin/route", ["-n", "get", "default"], { encoding: "utf8" });
  const egress = /^\s*interface:\s+(\S+)\s*$/m.exec(route)?.[1];
  if (egress !== values.interface) throw new Error(`The default route must use ${values.interface} (found ${egress ?? "no interface"})`);
  mkdirSync(values.out, { recursive: true, mode: 0o700 });
  const data = mkdtempSync(join(realpathSync(values.out), "ledger-"));
  const signal = new AbortController();
  for (const name of ["SIGINT", "SIGTERM"]) process.once(name, () => signal.abort());
  const binary = binaryOf(app);
  const chromiumBinary = join(app, "Contents/Frameworks/Chromium Framework.framework/Chromium Framework");
  const provenance = await identity(app, binary, chromiumBinary, values.revision);

  const helpers = new Map();
  const helperPrefix = `${app}/Contents/Frameworks/Chromium Framework.framework/`;
  const dataArg = `--data-dir=${data}`;
  const command = `${binary} ${dataArg}`;
  const sample = () => observeHelpers(processes(), command, helperPrefix, helpers, Date.now());
  const tap = await capture(values.interface, signal.signal);
  let instance;
  let started;
  let end;
  await withCleanup(async () => {
    await withCleanup(async () => {
      instance = await launch(app, { data, js: "none", ready: false, onboarded: true,
        env: { ARDIACORE_FRAMEWORK: chromiumBinary },
        args: [dataArg], session: gpuiSeedSession(page.href), startTimeout: seconds * 1000,
        beforeOpen(start) {
          signal.signal.throwIfAborted();
          started = start;
          end = tap.begin(start, seconds);
        },
        track() {
          signal.signal.throwIfAborted();
          sample();
        },
        teardown() { return stopPendingApp(command); } });
      while (Date.now() < end) {
        sample();
        await delay(Math.max(0, Math.min(250, end - Date.now())), undefined, { signal: signal.signal });
      }
      await delay(250, undefined, { signal: signal.signal });
      sample();
      if (!helpers.size || !instance.stillOwned()) throw new Error(`The Chromium instance did not run through the capture window: ${instance.log}`);
    }, () => tap.finish());
    if (page.protocol === "https:") await verifyPage(instance, page.href, end);
  }, async () => {
    if (instance) await instance.quit();
    else await stopPendingApp(command);
  });
  const totals = ledger(tap.rows, instance.pid, helpers);
  console.log(JSON.stringify({ ...provenance, startedAt: new Date(started).toISOString(),
    url: page.href, interface: values.interface, seconds, ...totals }, null, 2));
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => { console.error(error.message); process.exitCode = 1; });
}
