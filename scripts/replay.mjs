#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { REPLAY_LIST_MAX_PAGES, REPLAY_LIST_PAGE, REPLAY_SESSION, isGzip, pickReplayChunks } from "../apps/site/src/data/telemetry.ts";
import { clickhouse, telemetryEnv } from "./telemetry-env.mjs";

const PLAYER_VERSION = "2.1.6";
const PLAYER_FILES = { js: "dist/rrweb-player.umd.min.cjs", css: "dist/style.min.css" };

const args = process.argv.slice(2);
if (args[0] === "--list") {
  const days = Math.max(1, Number(args[1] ?? 2) || 2);
  const rows = await clickhouse(
    `SELECT session_id, toString(start), duration_s, chunks, pages, clicks, device_type, os, browser, country, first_url
     FROM telemetry.replay_sessions WHERE day >= today() - ${days} ORDER BY start DESC LIMIT 200`,
  );
  console.log(["session", "start (UTC)", "secs", "chunks", "pages", "clicks", "device", "os", "browser", "country", "first page"].join("\t"));
  for (const row of rows) console.log(row.join("\t"));
  process.exit(0);
}

const session = (args.find((a) => !a.startsWith("--")) ?? "").toLowerCase();
if (!REPLAY_SESSION.test(session)) {
  console.error("usage: node scripts/replay.mjs <session-id> [--open]   |   node scripts/replay.mjs --list [days]");
  process.exit(2);
}

const env = telemetryEnv();
const auth = { Authorization: `Bearer ${env.REPLAYS_TOKEN}` };

const [[first, last] = []] = await clickhouse(
  `SELECT toString(min(toDate(timestamp))), toString(max(toDate(timestamp))) FROM telemetry.events WHERE session_id = '${session}'`,
);
const days = new Set();
const start = new Date(`${first && first !== "1970-01-01" ? first : new Date().toISOString().slice(0, 10)}T00:00:00Z`);
const end = new Date(`${last && last !== "1970-01-01" ? last : start.toISOString().slice(0, 10)}T00:00:00Z`);
for (let d = new Date(start); d <= new Date(end.getTime() + 86400000); d = new Date(d.getTime() + 86400000)) {
  days.add(d.toISOString().slice(0, 10));
}

const stored = [];
for (const day of days) {
  let after = "";
  for (let page = 0; page < REPLAY_LIST_MAX_PAGES; page++) {
    const query = `?limit=${REPLAY_LIST_PAGE}${after ? `&lastFileName=${encodeURIComponent(after)}` : ""}`;
    const res = await fetch(`${env.REPLAYS_URL}${day}/${session}/${query}`, { headers: { ...auth, Accept: "application/json" } });
    if (res.status === 404) break;
    if (!res.ok) throw new Error(`replays: ${res.status} ${await res.text()}`);
    const listing = await res.json();
    const names = (listing.Entries ?? []).map((entry) => entry.FullPath.split("/").pop());
    for (const name of names) stored.push({ day, name });
    if (!listing.ShouldDisplayLoadMore || !names.length) break;
    after = names.at(-1);
  }
}

const chunks = [];
for (const { seq, day, name } of pickReplayChunks(stored)) {
  const file = await fetch(`${env.REPLAYS_URL}${day}/${session}/${name}`, { headers: auth });
  if (!file.ok) throw new Error(`replays: ${file.status} for ${name}`);
  const bytes = Buffer.from(await file.arrayBuffer());
  const body = JSON.parse((isGzip(bytes) ? gunzipSync(bytes) : bytes).toString("utf8"));
  chunks.push({ seq, events: body.events ?? [] });
}
if (chunks.length === 0) {
  console.error(`No replay chunks for ${session} (looked in ${[...days].join(", ")}). Replays are kept 30 days.`);
  process.exit(1);
}
const events = chunks.flatMap((c) => c.events).sort((a, b) => a.timestamp - b.timestamp);

const cache = join(homedir(), ".cache/ardia/rrweb-player", PLAYER_VERSION);
mkdirSync(cache, { recursive: true });
const asset = async (path) => {
  const file = join(cache, path.replaceAll("/", "_"));
  if (!existsSync(file)) {
    const res = await fetch(`https://cdn.jsdelivr.net/npm/rrweb-player@${PLAYER_VERSION}/${path}`);
    if (!res.ok) throw new Error(`rrweb-player: ${res.status} for ${path}`);
    writeFileSync(file, Buffer.from(await res.arrayBuffer()));
  }
  return readFileSync(file, "utf8");
};
const [js, css] = await Promise.all([asset(PLAYER_FILES.js), asset(PLAYER_FILES.css)]);

const safe = (s) => s.replaceAll("</script", "<\\/script");
const html = `<!doctype html><html><head><meta charset="utf-8"><title>Replay ${session}</title>
<style>${css}</style><style>body{margin:0;padding:16px;background:#1b1a18;color:#eee;font:13px system-ui}p{margin:0 0 12px}</style></head>
<body><p>Session ${session} · ${chunks.length} chunk(s) · ${events.length} events</p><div id="player"></div>
<script>${safe(js)}</script>
<script>
const events = ${safe(JSON.stringify(events))};
const width = Math.min(window.innerWidth - 32, 1280);
const Player = rrwebPlayer.Player ?? rrwebPlayer.default ?? rrwebPlayer;
new Player({ target: document.getElementById("player"), props: { events, width, height: Math.round(width * 0.6), autoPlay: false } });
</script></body></html>`;
const out = join(tmpdir(), `ardia-replay-${session}.html`);
writeFileSync(out, html);
console.log(out);
if (args.includes("--open")) execFileSync("open", [out]);
