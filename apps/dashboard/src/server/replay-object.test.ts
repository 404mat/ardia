import assert from "node:assert/strict";
import { test } from "node:test";
import { gzipSync } from "node:zlib";
import { isGzip, pickReplayChunks, REPLAY_OBJECT } from "./replay-object.ts";

test("replay objects are read under their canonical name and both legacy names", () => {
  for (const name of ["0", "7", "999", "0.json", "12.json.gz"]) assert.ok(REPLAY_OBJECT.test(name), name);
  for (const name of ["00", "07.json", "-1", "1.gz", "1.json.gzz", "a.json", ""]) assert.ok(!REPLAY_OBJECT.test(name), name);
  assert.equal(REPLAY_OBJECT.exec("42.json.gz")?.[1], "42");
});

test("a chunk is gunzipped by its bytes, not its name", () => {
  assert.ok(isGzip(gzipSync(Buffer.from('{"events":[]}'))));
  assert.ok(!isGzip(Buffer.from('{"events":[]}')));
  assert.ok(!isGzip(Buffer.from([0x1f])));
  assert.ok(!isGzip(Buffer.alloc(0)));
});

test("each seq reads its oldest stored object: earliest day, then legacy .json.gz, .json, then canonical", () => {
  const stored = [
    { day: "2026-11-29", name: "5" },
    { day: "2026-11-29", name: "5.json" },
    { day: "2026-11-29", name: "5.json.gz" },
    { day: "2026-11-29", name: "6" },
    { day: "2026-11-29", name: "6.json" },
    { day: "2026-11-30", name: "7.json.gz" },
    { day: "2026-11-29", name: "7" },
    { day: "2026-11-29", name: "10" },
    { day: "2026-11-29", name: "2" },
    { day: "2026-11-29", name: "02.json" },
    { day: "2026-11-29", name: "notes.txt" },
  ];
  const expected = [
    { seq: 2, day: "2026-11-29", name: "2" },
    { seq: 5, day: "2026-11-29", name: "5.json.gz" },
    { seq: 6, day: "2026-11-29", name: "6.json" },
    { seq: 7, day: "2026-11-29", name: "7" },
    { seq: 10, day: "2026-11-29", name: "10" },
  ];
  assert.deepEqual(pickReplayChunks(stored), expected);
  assert.deepEqual(pickReplayChunks([...stored].reverse()), expected);
  for (let shift = 1; shift < stored.length; shift++) {
    assert.deepEqual(pickReplayChunks([...stored.slice(shift), ...stored.slice(0, shift)]), expected, `rotation ${shift}`);
  }
  assert.deepEqual(pickReplayChunks([]), []);
});
