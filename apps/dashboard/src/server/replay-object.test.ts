import assert from "node:assert/strict";
import { test } from "node:test";
import { gzipSync } from "node:zlib";
import { isGzip, REPLAY_OBJECT } from "./replay-object.ts";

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
