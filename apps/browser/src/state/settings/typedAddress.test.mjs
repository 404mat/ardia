import assert from "node:assert/strict";
import { test } from "node:test";
const { DEFAULT_SETTINGS, resolveTyped } = await import("./settings.ts");
const { addressTarget } = await import("./typedAddress.ts");

function logged(run) {
  const lines = [];
  const original = console.info;
  console.info = (...args) => lines.push(args.join(" "));
  try {
    run();
  } finally {
    console.info = original;
  }
  return lines;
}

const typing = (input) => logged(() => resolveTyped(DEFAULT_SETTINGS, input));

test("typing chrome://settings writes one info line with the scheme, the host and the page it opens", () => {
  assert.deepEqual(typing("chrome://settings"), ["[address] internal scheme=chrome host=settings target=engine"]);
});

test("the line carries the host and where it went, never the path or the query", () => {
  assert.deepEqual(typing("chrome://settings/privacy?term=hunter2#frag"), ["[address] internal scheme=chrome host=settings target=engine"]);
  assert.deepEqual(typing("view-source:chrome://settings/passwords?x=1"), ["[address] internal scheme=view-source:chrome host=settings target=engine"]);
  assert.deepEqual(typing("chrome://history/some/path?q=secret"), ["[address] internal scheme=chrome host=history target=app"]);
  assert.deepEqual(typing("chrome://flags/#enable-thing"), ["[address] internal scheme=chrome host=flags target=engine"]);
});

test("the scheme and host are lowercased and the typed text is trimmed first", () => {
  assert.deepEqual(typing("  CHROME://Settings  "), ["[address] internal scheme=chrome host=settings target=engine"]);
});

test("a host that isn't a plain page name is logged as other, without the text typed", () => {
  const lines = [...typing("chrome://my secret notes/path"), ...typing("chrome://hunter2@example.com/x"), ...typing("chrome://")];
  assert.deepEqual(lines, Array(3).fill("[address] internal scheme=chrome host=other target=engine"));
  for (const line of lines) assert.doesNotMatch(line, /secret|notes|hunter2|example|path/);
});

test("nothing is written for web addresses, searches, app pages or text that only mentions chrome://", () => {
  for (const input of ["https://example.com/chrome://settings", "chrome settings", "see chrome://settings", "ardia://settings/privacy", "ardia://history", "example.com", "", "javascript:alert(1)"])
    assert.deepEqual(typing(input), [], input);
});

test("what the address resolves to is unchanged by the line", () => {
  assert.equal(resolveTyped(DEFAULT_SETTINGS, "chrome://settings/privacy"), "chrome://settings/privacy");
  assert.equal(resolveTyped(DEFAULT_SETTINGS, "chrome://history"), "ardia://history");
  assert.equal(resolveTyped(DEFAULT_SETTINGS, "chrome://flags"), "ardia://flags");
});

test("the target tells a Chromium page from an Ardia page and from a search", () => {
  assert.equal(addressTarget("chrome://settings"), "engine");
  assert.equal(addressTarget("view-source:chrome://settings/privacy"), "engine");
  assert.equal(addressTarget("ardia://flags"), "engine");
  assert.equal(addressTarget("view-source:ardia://gpu"), "engine");
  assert.equal(addressTarget("ardia://settings/privacy"), "app");
  assert.equal(addressTarget("ardia://history"), "app");
  assert.equal(addressTarget("ardia://newtab"), "app");
  assert.equal(addressTarget("https://duckduckgo.com/?q=chrome%3A%2F%2Fsettings"), "search");
});
