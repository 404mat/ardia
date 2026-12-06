import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

const scripts = readFileSync(new URL("../../../crates/ardia-app/src/content_blocker/scripts.rs", import.meta.url), "utf8");
const data = readFileSync(new URL("../../../crates/ardia-ui/src/settings/data.rs", import.meta.url), "utf8");

const rawString = (name) => {
  const found = new RegExp(`const ${name}: &str = r#"([\\s\\S]*?)"#;`).exec(scripts)?.[1];
  assert.ok(found, `scripts.rs has ${name}`);
  return found;
};

const CHANGED = /pub const USER_FILTERS_CHANGED: &str = "([^"]+)";/.exec(data)?.[1];
const LIMIT = 1 << 20;

function blocker(stored, { selected = true, saveError } = {}) {
  const calls = [];
  const µBlock = {
    userFiltersPath: "user-filters",
    selectedFilterLists: selected ? ["easylist", "user-filters"] : ["easylist"],
    loadUserFilters: async () => ({ content: stored.content }),
    applyFilterListSelection: (details) => calls.push(["select", details]),
    saveUserFilters: async (text) => {
      calls.push(["save", text]);
      if (saveError) return { error: saveError };
      stored.content = text.trim();
      return { content: stored.content };
    },
    loadFilterLists: async () => calls.push(["reload"]),
  };
  return { calls, chrome: { extension: { getBackgroundPage: () => ({ µBlock }) } } };
}

function save(stored, expected, text, options) {
  const { calls, chrome } = blocker(stored, options);
  const body = rawString("SAVE_USER_FILTERS");
  const args = [expected, text, CHANGED, LIMIT].map((arg) => JSON.stringify(arg));
  let at = 0;
  const filled = body.replace(/%@/g, () => args[at++]);
  assert.equal(at, 4);
  const code = `(() => { ${rawString("HIDING_RULES")} return ${filled}; })()`;
  const ran = vm.runInContext(code, vm.createContext({ chrome, Promise, Error, console }), { timeout: 5000 });
  return ran.then(
    (value) => ({ value, calls }),
    (error) => ({ error: error.message, calls }),
  );
}

test("My filters save over exactly what Settings read and reload the engines", async () => {
  assert.ok(CHANGED, "data.rs names the changed message");
  const stored = { content: "news.com##div.ad\n||ads.example^" };
  const edited = "news.com##div.ad\n||ads.example^\ngumtree.com##+js(nostif, /isConnected.*offsetHeight/)";
  const { value, error, calls } = await save(stored, "news.com##div.ad\n||ads.example^\n", edited);
  assert.equal(error, undefined);
  assert.equal(value, null);
  assert.deepEqual(calls.map(([kind]) => kind), ["save", "reload"]);
  assert.equal(stored.content, edited);
});

test("My filters changed since Settings read them are left alone", async () => {
  const stored = { content: "news.com##div.ad\nexample.com##.hidden-meanwhile" };
  const { error, calls } = await save(stored, "news.com##div.ad", "news.com##div.ad\nexample.org##.banner");
  assert.equal(error, CHANGED);
  assert.deepEqual(calls, []);
  assert.equal(stored.content, "news.com##div.ad\nexample.com##.hidden-meanwhile");
});

test("a save turns My filters on when they were off, and reports what uBlock Origin refused", async () => {
  const off = await save({ content: "" }, "", "example.com##.banner", { selected: false });
  assert.equal(JSON.stringify(off.calls[0]), JSON.stringify(["select", { toSelect: ["user-filters"], merge: true }]));
  const refused = await save({ content: "" }, "", "example.com##.banner", { saveError: "disk full" });
  assert.equal(refused.error, "user filters: disk full");
  assert.ok(!refused.calls.some(([kind]) => kind === "reload"));
});

test("text that isn't a string or is too long never reaches uBlock Origin", async () => {
  for (const text of [null, 3, "a".repeat(LIMIT + 1)]) {
    const { error, calls } = await save({ content: "" }, "", text);
    assert.equal(error, "not filter text");
    assert.deepEqual(calls, []);
  }
});

test("the editor's limit matches the one the save script enforces", () => {
  assert.match(data, /pub const USER_FILTERS_LIMIT: usize = 1 << 20;/);
});
