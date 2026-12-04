import { spawn } from "node:child_process";
import { once } from "node:events";
import { closeSync, mkdirSync, mkdtempSync, openSync, renameSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const help = `Usage: run-pairs.mjs --out SCRATCH_ROOT --app GPUI.app --interface en1
  --revision APP_COMMIT --url HTTPS_URL [--pairs 6] [--seconds 30]

Run alternating fresh blank and HTTPS captures. Keep the original data in private/
and write the redacted records and URLhaus-matched accounting to share/.`;

async function main() {
  const { values } = parseArgs({ options: {
    out: { type: "string" }, app: { type: "string" }, interface: { type: "string" },
    revision: { type: "string" }, url: { type: "string" }, pairs: { type: "string", default: "6" },
    seconds: { type: "string", default: "30" }, help: { type: "boolean", short: "h" },
  } });
  if (values.help) return console.log(help);
  if (!values.out || !values.app || !/^en\d+$/.test(values.interface ?? "") || !/^[\da-f]{40}$/.test(values.revision ?? "")) {
    throw new Error(help);
  }
  const url = URL.parse(values.url ?? "");
  if (!url || url.protocol !== "https:" || url.username || url.password) {
    throw new Error("--url must be an HTTPS URL without credentials");
  }
  const pairs = Number(values.pairs);
  const seconds = Number(values.seconds);
  if (!/^[1-9][0-9]*$/.test(values.pairs) || !Number.isSafeInteger(pairs) ||
      !/^[1-9][0-9]?$/.test(values.seconds) || seconds < 5 || seconds > 60) {
    throw new Error("Use a positive integer pair count and a 5–60 second capture window.");
  }

  const tools = fileURLToPath(new URL(".", import.meta.url));
  mkdirSync(values.out, { recursive: true, mode: 0o700 });
  const series = mkdtempSync(join(resolve(values.out), "byte-ledger-series."));
  const privateDir = join(series, "private");
  const staging = join(series, "share-preparing");
  mkdirSync(privateDir, { mode: 0o700 });
  console.log(`Series directory ${series}`);

  let child;
  let cancelled = false;
  function interrupt() {
    if (cancelled) return;
    cancelled = true;
    child?.kill("SIGTERM");
  }
  process.on("SIGINT", interrupt);
  process.on("SIGTERM", interrupt);

  async function run(command, args, output) {
    if (cancelled) throw new Error("Byte ledger series interrupted");
    const stdout = output ? openSync(output, "wx", 0o600) : "inherit";
    try {
      child = spawn(command, args, { detached: true, stdio: ["ignore", stdout, "inherit"] });
    } finally {
      if (typeof stdout === "number") closeSync(stdout);
    }
    const [code, signal] = await once(child, "close");
    child = undefined;
    if (cancelled) throw new Error("Byte ledger series interrupted");
    if (code !== 0) throw new Error(`${args[0]} failed (${signal ?? code})`);
  }

  const capture = [join(tools, "../byte-ledger.mjs"), "--app", resolve(values.app), "--out", privateDir,
    "--interface", values.interface, "--revision", values.revision, "--seconds", String(seconds), "--net-log"];
  const reports = [];
  for (let n = 1; n <= pairs; n += 1) {
    const blank = join(privateDir, `blank-${n}.json`);
    const site = join(privateDir, `site-${n}.json`);
    await run(process.execPath, capture, blank);
    await run(process.execPath, [...capture, "--url", url.href], site);
    reports.push(blank, site);
    console.log(`Completed pair ${n} of ${pairs}`);
  }

  await run(process.execPath, [join(tools, "extract-public-netlog.mjs"), join(privateDir, "portable-netlog"), ...reports]);
  await run("python3", [join(tools, "prepare-ledger-input.py"), staging, "--primary", privateDir]);
  const records = join(staging, "runs.jsonl");
  await run(process.execPath, [join(tools, "build-ledger-records.mjs"), join(staging, "captures.jsonl")], records);
  await run(process.execPath, [join(tools, "compare-matched-ledger.mjs"), records], join(staging, "pair-accounting.json"));
  const share = join(series, "share");
  renameSync(staging, share);
  console.log(`Shareable evidence ${share}`);
}

main().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
