import assert from "node:assert/strict";
import { test } from "node:test";
const { useBrowser } = await import("../browser/store.ts");
const { passwordsAdapter } = await import("./adapters.ts");

useBrowser.getState().hydrate({ profiles: { default: { id: "default", name: "Personal", color: "plum", icon: null, createdAt: 0 } }, profileOrder: ["default"] });

const ORIGIN = "https://bank.example";
const KEY = `pws:${ORIGIN}\nada`;
const SCOPE = "p:scope";

function engine({ consented = true } = {}) {
  const logins = new Map();
  const calls = [];
  const state = { consented, calls, logins, onWrite: null };
  const list = () => [...logins.values()].map((l) => ({ origin: l.origin, username: l.username, sealed: l.sealed, created: l.created }));
  state.put = (sealed, created = 7) => logins.set(KEY, { origin: ORIGIN, username: "ada", sealed, created });
  state.passwords = {
    consented: async (profile, scope) => (calls.push(["consented", profile, scope]), state.consented),
    read: async (profile, scope) => (calls.push(["read", profile, scope]), state.consented ? list() : null),
    save: async (profile, origin, username, sealed, replaced, created, scope) => {
      calls.push(["save", profile, origin, username, sealed, replaced, created, scope]);
      state.onWrite?.();
      const have = logins.get(KEY);
      if ((have?.sealed ?? "") !== replaced || (have && have.created !== created)) return "conflict";
      logins.set(KEY, { origin, username, sealed, created: have?.created ?? 9 });
      return "saved";
    },
    remove: async (profile, origin, username, replaced, created, scope) => {
      calls.push(["remove", profile, origin, username, replaced, created, scope]);
      state.onWrite?.();
      const have = logins.get(KEY);
      if (!have) return "saved";
      if (have.sealed !== replaced || have.created !== created) return "conflict";
      logins.delete(KEY);
      return "saved";
    },
  };
  return state;
}

const records = (held = () => false) => {
  const landed = [];
  const deferred = [];
  return { landedKeys: landed, deferredKeys: deferred, held, known: () => true, now: 0, horizon: 0, joined: true, landed: (k) => landed.push(k), defer: (k) => deferred.push(k) };
};

const remote = (sealed) => new Map([[KEY, { o: ORIGIN, u: "ada", s: sealed }]]);

test("an update names the password and creation time it replaces, under the sync scope", async () => {
  const native = engine();
  native.put("sealed-old");
  const adapter = passwordsAdapter("default", native.passwords)(true, SCOPE);
  const rec = records();
  assert.equal(await adapter.apply(remote("sealed-new"), new Set([KEY]), () => ({ o: ORIGIN, u: "ada", s: "sealed-old" }), rec), true);
  assert.deepEqual(native.calls.find((c) => c[0] === "save"), ["save", "", ORIGIN, "ada", "sealed-new", "sealed-old", 7, SCOPE]);
  assert.deepEqual(rec.landedKeys, [KEY]);
  assert.equal(native.logins.get(KEY).sealed, "sealed-new");
});

test("a conflict keeps the edit made here, isn't a failure, and doesn't hold the cycle for the settle wait", async () => {
  const native = engine();
  native.put("sealed-old");
  native.onWrite = () => native.put("sealed-edited-here", 7);
  const adapter = passwordsAdapter("default", native.passwords)(true, SCOPE);
  const rec = records();
  const started = Date.now();
  assert.equal(await adapter.apply(remote("sealed-new"), new Set([KEY]), () => ({ o: ORIGIN, u: "ada", s: "sealed-old" }), rec), true);
  assert.ok(Date.now() - started < 2000, "a conflicted login is left out of the wait for writes to land");
  assert.deepEqual(rec.landedKeys, [], "the remote change is not counted as landed");
  assert.equal(native.logins.get(KEY).sealed, "sealed-edited-here", "the edit made here stays");
  const extracted = await passwordsAdapter("default", native.passwords)(true, SCOPE).extract();
  assert.equal(extracted.values.get(KEY).s, "sealed-edited-here", "and is what this device offers next");
});

test("a deletion from another device goes through the conditional delete, never an unconditional one", async () => {
  const native = engine();
  native.put("sealed-old");
  const adapter = passwordsAdapter("default", native.passwords)(true, SCOPE);
  const rec = records();
  assert.equal(await adapter.apply(new Map(), new Set([KEY]), () => ({ o: ORIGIN, u: "ada", s: "sealed-old" }), rec), true);
  assert.deepEqual(native.calls.find((c) => c[0] === "remove"), ["remove", "", ORIGIN, "ada", "sealed-old", 7, SCOPE]);
  assert.equal(native.logins.has(KEY), false);
  assert.deepEqual(rec.landedKeys, [KEY]);
});

test("a deletion that meets an edit made here keeps the edit", async () => {
  const native = engine();
  native.put("sealed-old");
  native.onWrite = () => native.put("sealed-edited-here", 7);
  const adapter = passwordsAdapter("default", native.passwords)(true, SCOPE);
  const rec = records();
  assert.equal(await adapter.apply(new Map(), new Set([KEY]), () => ({ o: ORIGIN, u: "ada", s: "sealed-old" }), rec), true);
  assert.equal(native.logins.get(KEY).sealed, "sealed-edited-here");
  assert.deepEqual(rec.landedKeys, []);
});

test("without a delete that compares, a sync deletion fails instead of deleting", async () => {
  const native = engine();
  native.put("sealed-old");
  const { remove: _remove, ...withoutRemove } = native.passwords;
  const adapter = passwordsAdapter("default", withoutRemove)(true, SCOPE);
  const rec = records();
  assert.equal(await adapter.apply(new Map(), new Set([KEY]), () => ({ o: ORIGIN, u: "ada", s: "sealed-old" }), rec), false);
  assert.equal(native.logins.get(KEY).sealed, "sealed-old");
});

test("storage failures still fail the apply, apart from conflicts", async () => {
  const native = engine();
  native.put("sealed-old");
  native.passwords.save = async () => "failed";
  const adapter = passwordsAdapter("default", native.passwords)(true, SCOPE);
  assert.equal(await adapter.apply(remote("sealed-new"), new Set([KEY]), () => ({ o: ORIGIN, u: "ada", s: "sealed-old" }), records()), false);
});

test("without native password-sync consent nothing is read, written or deleted, and the changes wait", async () => {
  const native = engine({ consented: false });
  native.put("sealed-old");
  const adapter = passwordsAdapter("default", native.passwords)(true, SCOPE);
  assert.equal(await adapter.extract(), null);
  const rec = records();
  assert.equal(await adapter.apply(new Map(), new Set([KEY]), () => ({ o: ORIGIN, u: "ada", s: "sealed-old" }), rec), true);
  assert.deepEqual(rec.deferredKeys, [KEY], "the deletion waits for consent instead of being dropped");
  assert.deepEqual(native.calls.filter((c) => c[0] !== "consented"), [], "the native store is never touched");
  assert.equal(native.logins.get(KEY).sealed, "sealed-old");
  native.consented = true;
  const later = records();
  assert.equal(await adapter.apply(new Map(), new Set([KEY]), () => ({ o: ORIGIN, u: "ada", s: "sealed-old" }), later), true);
  assert.equal(native.logins.has(KEY), false, "once allowed, the waiting deletion lands");
});
