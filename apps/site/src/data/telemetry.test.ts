import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import {
  AUTO_EVENTS,
  isGzip,
  pickReplayChunks,
  REPLAY_BODY_LIMIT_MB,
  REPLAY_MAX_CHUNK_BYTES,
  REPLAY_OBJECT,
  REPLAY_SEQ_DIGITS,
  REPLAY_SESSION,
  replayUploadPath,
  SITE_EVENTS,
} from "./telemetry.ts";
import * as dashboardReplays from "../../../dashboard/src/server/replay-object.ts";

const site = new URL("../../", import.meta.url);
const sources = execFileSync("git", ["ls-files", "src"], { cwd: site, encoding: "utf8" })
  .split("\n")
  .filter((file) => /\.(astro|ts)$/.test(file) && !file.endsWith(".test.ts") && existsSync(new URL(file, site)))
  .map((file) => readFileSync(new URL(file, site), "utf8"))
  .join("\n");
const sent = new Set([...sources.matchAll(/data-track="(\w+)"|capture\(\s*"(\$?\w+)"/g)].map((m) => m[1] ?? m[2]));

test("every event the site sends is in the vocabulary", () => {
  const known = new Set<string>([...SITE_EVENTS, ...AUTO_EVENTS]);
  assert.deepEqual([...sent].filter((event) => !known.has(event)), []);
});

test("every site event in the vocabulary is still sent somewhere", () => {
  assert.deepEqual(SITE_EVENTS.filter((event) => !sent.has(event)), []);
});

test("nginx takes the replay uploads the recorder makes", () => {
  const nginx = readFileSync(new URL("../../infra/site/nginx.conf", site), "utf8");
  const location = nginx.match(/location ~ "(\^\/otel\/replay\/\(\?<replay_session>(.+?)\)\/\(\?<replay_seq>0\|\[1-9\]\[0-9\]\{0,(\d+)\}\)[^"]*)" \{(.*?)\n  \}/s);
  assert.ok(location, "the replay location in infra/site/nginx.conf");
  const [, pattern, session, digits, body] = location;
  assert.equal(`^${session}$`, REPLAY_SESSION.source);
  assert.equal(Number(digits) + 1, REPLAY_SEQ_DIGITS);
  assert.match(body, new RegExp(`client_max_body_size ${REPLAY_BODY_LIMIT_MB}m;`));
  assert.ok(REPLAY_MAX_CHUNK_BYTES < REPLAY_BODY_LIMIT_MB * 1_000_000);
  const route = new RegExp(pattern);
  const sid = "0b3c2f4e-1a2b-4c3d-8e9f-0123456789ab";
  const lastSeq = 10 ** REPLAY_SEQ_DIGITS - 1;
  for (const seq of [0, 1, 42, lastSeq]) {
    for (const gzipped of [false, true]) {
      const path = replayUploadPath(sid, seq, gzipped);
      assert.ok(route.test(path), path);
      assert.equal(route.exec(path)?.groups?.replay_seq, String(seq));
    }
  }
  for (const seq of ["00", "01", "007", String(lastSeq + 1), "-1"]) assert.ok(!route.test(`/otel/replay/${sid}/${seq}.json`), seq);
  assert.ok(!route.test(`/otel/replay/${sid}/1.json.gzz`));
  assert.match(body, /proxy_pass http:\/\/\$objects:8888\/buckets\/replays\/\$replay_day\/\$replay_session\/\$replay_seq;/);
  assert.match(body, /if \(\$replay_body = missing\) \{ return 411; \}/);
  assert.match(body, /if \(\$replay_body = empty\) \{ return 400; \}/);
  assert.ok(body.indexOf("$replay_body") < body.indexOf("auth_request"), "empty bodies are refused before the slot check");
  const guard = nginx.match(/map "\$request_method:\$content_length" \$replay_body \{(.*?)\n\}/s);
  assert.ok(guard, "the replay body map");
  const rules = [...guard[1].matchAll(/"~(.+?)" (\w+);/g)].map(([, source, value]) => ({ re: new RegExp(source), value }));
  const classify = (key: string) => rules.find((rule) => rule.re.test(key))?.value ?? "sized";
  assert.equal(classify("POST:"), "missing");
  assert.equal(classify("PUT:"), "missing");
  assert.equal(classify("POST:0"), "empty");
  assert.equal(classify("PUT:000"), "empty");
  assert.equal(classify("POST:1"), "sized");
  assert.equal(classify("PUT:1900000"), "sized");
  assert.equal(classify("PUT:10"), "sized");
  assert.equal(classify("GET:"), "sized");
});

test("the site's replay reader and the dashboard's pick the same chunk for every seq", () => {
  const names = ["0", "0.json", "0.json.gz", "1.json", "1", "2.json.gz", "3", "12", "03", "x"];
  const stored = ["2026-11-28", "2026-11-29"].flatMap((day) => names.map((name) => ({ day, name })));
  const shuffled = [...stored].sort((a, b) => (a.name + a.day).localeCompare(b.name + b.day));
  for (const input of [stored, [...stored].reverse(), shuffled, stored.slice(7), stored.filter((o) => o.day === "2026-11-29")]) {
    assert.deepEqual(pickReplayChunks(input), dashboardReplays.pickReplayChunks(input));
  }
  assert.deepEqual(
    pickReplayChunks(stored).map((c) => `${c.seq}:${c.day}/${c.name}`),
    ["0:2026-11-28/0.json.gz", "1:2026-11-28/1.json", "2:2026-11-28/2.json.gz", "3:2026-11-28/3", "12:2026-11-28/12"],
  );
  assert.equal(dashboardReplays.REPLAY_OBJECT.source, REPLAY_OBJECT.source);
  assert.equal(dashboardReplays.REPLAY_LIST_PAGE, 1000);
});

test("stored replay objects are read back whatever name they were stored under", () => {
  for (const name of ["0", "999", "3.json", "3.json.gz"]) assert.ok(REPLAY_OBJECT.test(name), name);
  for (const name of ["03", "3.gz", "x.json"]) assert.ok(!REPLAY_OBJECT.test(name), name);
  assert.ok(isGzip(new Uint8Array([0x1f, 0x8b, 8])));
  assert.ok(!isGzip(new TextEncoder().encode("{}")));
});
