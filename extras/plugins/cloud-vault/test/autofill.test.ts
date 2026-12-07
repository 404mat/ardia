import { test } from "node:test";
import assert from "node:assert/strict";

import { AutofillBroker, checkSender } from "../src/autofill.ts";
import { normalizePayload } from "../src/items.ts";
import type { VaultItem } from "../src/items.ts";
import { CryptoQueue, JOB_TIMEOUT_MS } from "../src/rpc.ts";
import { clock } from "./helpers.ts";

const PAGE = "https://github.com/login";
const DOC = "doc-0123456789abcdef";

function login(id: string, username: string, password: string, urls: string[], totp?: string): VaultItem {
  return { id, kind: "login", version: 1, revision: 1, data: normalizePayload("login", { title: id, username, password, urls, totp }, 1) };
}

function broker(options: { unlocked?: boolean; active?: string | null } = {}) {
  const used: string[] = [];
  const items = [
    login("gh", "octo", "gh-pass", ["https://github.com"], "JBSWY3DPEHPK3PXP"),
    login("gh2", "work", "gh-work", ["https://www.github.com"]),
    login("bank", "me", "bank-pass", ["https://bank.example"]),
  ];
  const time = clock();
  const instance = new AutofillBroker({
    unlocked: () => options.unlocked ?? true,
    activeUrl: () => (options.active === undefined ? PAGE : options.active),
    logins: () => items,
    totp: async () => "123456",
    markUsed: async (id) => {
      used.push(id);
    },
    epoch: () => 0,
    now: time.now,
  });
  return { instance, used, items };
}

const top = (url = PAGE) => ({ url, frameId: 0, tabActive: true, document: DOC });

test("only the top frame of the active https tab may ask", () => {
  assert.deepEqual(checkSender(top(), PAGE), { ok: true, origin: "https://github.com" });
  assert.equal(checkSender({ ...top(), frameId: 3 }, PAGE).ok, false);
  assert.equal(checkSender({ ...top(), tabActive: false }, PAGE).ok, false);
  assert.equal(checkSender(top("http://github.com/login"), "http://github.com/login").ok, false);
  assert.equal(checkSender(top("https://evil.example"), PAGE).ok, false);
  assert.equal(checkSender(top(), null).ok, false);
  assert.equal(checkSender(null, PAGE).ok, false);
  assert.equal(checkSender(top("http://localhost:3000"), "http://localhost:3000/").ok, true);
});

test("a query lists matching logins by name only, never their secrets", () => {
  const { instance } = broker();
  const answer = instance.query(top());
  assert.equal(answer.ok, true);
  assert.deepEqual(answer.ok && answer.candidates.map((candidate) => [candidate.id, candidate.username, candidate.tier]), [
    ["gh", "octo", "exact"],
    ["gh2", "work", "host"],
  ]);
  assert.doesNotMatch(JSON.stringify(answer), /gh-pass|gh-work|JBSW/);
  assert.equal(broker({ unlocked: false }).instance.query(top()).ok, false);
  assert.equal(broker({ active: "https://other.example" }).instance.query(top()).ok, false);
  assert.equal(instance.query({ url: PAGE }).ok, false);
});

test("fill returns the login and its current code only for a login saved for this site", async () => {
  const { instance, used } = broker();
  assert.deepEqual(await instance.fill(top(), "gh"), { ok: true, username: "octo", password: "gh-pass", totp: "123456", document: DOC });
  assert.deepEqual(await instance.fill(top(), "gh2"), { ok: true, username: "work", password: "gh-work", totp: null, document: DOC });
  assert.equal((await instance.fill({ ...top(), document: null }, "gh")).ok, false);
  assert.equal((await instance.fill({ ...top(), document: "short" }, "gh")).ok, false);
  assert.equal((await instance.fill(top(), "bank")).ok, false);
  assert.equal((await instance.fill({ ...top(), frameId: 1 }, "gh")).ok, false);
  assert.deepEqual(used, ["gh", "gh2"]);
});

test("captured logins are offered as new, as updates, or ignored when already saved", () => {
  const { instance } = broker();
  assert.deepEqual(instance.capture(top(), "octo", "gh-pass"), { ok: true, saved: "known" });
  assert.deepEqual(instance.capture(top(), "octo", "rotated"), { ok: true, saved: "update" });
  assert.deepEqual(instance.capture(top(), "newbie", "pw"), { ok: true, saved: "new" });
  assert.equal(instance.capture(top(), "x", "").ok, false);
  assert.equal(instance.captures.length, 2);
  assert.equal(instance.captures.find((capture) => capture.username === "octo")?.updates, "gh");
  for (let n = 0; n < 5; n++) instance.capture(top(), `user${n}`, "pw");
  assert.equal(instance.captures.length, 3);
  const taken = instance.takeCapture("https://github.com", "user4");
  assert.equal(taken?.password, "pw");
  assert.equal(instance.takeCapture("https://github.com", "user4"), null);
  const kept = instance.captures[0];
  instance.clear();
  assert.equal(kept.password, "");
  assert.equal(instance.captures.length, 0);
});

test("crypto jobs wait for the companion, go to one waiting client and settle from that client only", async () => {
  const replies: [number, number, unknown][] = [];
  const time = clock();
  const queue = new CryptoQueue((client, requestId, payload) => replies.push([client, requestId, payload]), time.now);
  const first = queue.call("random", { length: 4 });
  assert.equal(replies.length, 0);
  queue.wait(7, 100);
  assert.deepEqual(replies[0], [7, 100, { id: 1, op: "random", args: { length: 4 } }]);
  queue.result(8, { id: 1, ok: true, result: "forged" });
  queue.result(7, { id: 1, ok: true, result: "AQID" });
  assert.equal(await first, "AQID");
  queue.wait(7, 101);
  const failing = queue.call("open", {});
  queue.result(7, { id: 2, ok: false, error: "the envelope failed authentication" });
  await assert.rejects(failing, /failed authentication/);
  queue.wait(7, 102);
  const dropped = queue.call("seal", {});
  queue.disconnected(7);
  await assert.rejects(dropped, /disconnected/);
  const stale = queue.call("hkdf", {});
  time.advance(JOB_TIMEOUT_MS + 1);
  queue.expire();
  await assert.rejects(stale, /isn't answering/);
  assert.equal(queue.ready, false);
});
