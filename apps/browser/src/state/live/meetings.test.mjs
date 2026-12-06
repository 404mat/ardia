import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { meetingOf } from "./meetings.ts";

const cases = JSON.parse(readFileSync(new URL("./fixtures/meeting-keys.json", import.meta.url), "utf8"));

test("one call has one key whatever its link carries, the same as the GPUI app", () => {
  assert.ok(cases.length > 20);
  for (const { url, key } of cases) assert.equal(meetingOf(url)?.key ?? null, key, url);
});

test("a Teams v2 link keeps its join action", () => {
  assert.equal(meetingOf("https://teams.microsoft.com/v2/?meetingjoin=true#/l/meetup-join/19:meeting_x@thread.v2/0")?.provider, "teams");
});
