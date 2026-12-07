import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { Controller, VERIFICATION_SENT, VERIFY_EMAIL } from "../src/controller.ts";
import { submitSignIn } from "../src/editor.ts";
import { FakeServer } from "./fakeServer.ts";
import { backend, clock, fromFetch, memoryClipboard, memorySecrets, memoryStorage } from "./helpers.ts";

const PASSWORD = "correct horse battery staple";
const ROOT = fileURLToPath(new URL("..", import.meta.url));

function sources(): [string, string][] {
  return ["src", "test"].flatMap((dir) =>
    readdirSync(`${ROOT}${dir}`)
      .filter((name) => /\.tsx?$/.test(name))
      .map((name): [string, string] => [`${dir}/${name}`, readFileSync(`${ROOT}${dir}/${name}`, "utf8")]),
  );
}

test("signing in after verifying the email works on the first click, even with the old error still showing", async () => {
  const server = new FakeServer();
  const controller = new Controller({ http: fromFetch(server.fetch), backend, secrets: memorySecrets(), storage: memoryStorage(), clipboard: memoryClipboard(), activeUrl: () => null, now: clock().now });
  await controller.start();
  const form = { server: "https://vault.test", email: "late@example.com" };
  server.unverified.add("late@example.com");
  await submitSignIn(controller, form, PASSWORD, true);
  assert.equal(controller.error, VERIFY_EMAIL);
  await controller.resendVerification(form.email);
  assert.deepEqual(server.resent, ["late@example.com"]);
  assert.equal(controller.view().notice, VERIFICATION_SENT);
  controller.error = VERIFY_EMAIL;
  server.unverified.delete("late@example.com");
  await submitSignIn(controller, form, PASSWORD, false);
  assert.equal(controller.error, null);
  assert.equal(controller.phase, "unlocked");
});

test("a server that can't be saved stops the sign-in before it starts", async () => {
  const server = new FakeServer();
  const controller = new Controller({ http: fromFetch(server.fetch), backend, secrets: memorySecrets(), storage: memoryStorage(), clipboard: memoryClipboard(), activeUrl: () => null, now: clock().now });
  await controller.start();
  let signIns = 0;
  const source = { view: () => controller.view(), configure: (server: string) => controller.configure(server), signUp: async () => void signIns++, signIn: async () => void signIns++ };
  await submitSignIn(source, { server: "http://plain.example", email: "x@example.com" }, PASSWORD, false);
  assert.equal(signIns, 0);
  assert.match(controller.error ?? "", /https/);
});

test("plugin code infers host types instead of casting them", () => {
  const scanned = sources().filter(([path]) => path !== "test/hygiene.test.ts");
  assert.ok(scanned.some(([path]) => path === "src/panel.tsx"));
  for (const [path, text] of scanned) {
    assert.doesNotMatch(text, /as unknown as|as never\b/, path);
    assert.doesNotMatch(text, /type Tab = \{|as Tab\b/, path);
  }
});
