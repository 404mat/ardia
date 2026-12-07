import { test } from "node:test";
import assert from "node:assert/strict";

import { Page, settle } from "./page.ts";

const ORIGIN = "https://bank.example";
const CANDIDATES = { ok: true, candidates: [{ id: "bank", title: "Bank", username: "octo" }] };

function twoForms() {
  const page = new Page(ORIGIN);
  const a = page.form();
  const b = page.form();
  const fields = { aUser: page.input(a, "text"), aPass: page.input(a, "password"), bUser: page.input(b, "text"), bPass: page.input(b, "password") };
  return { page, ...fields };
}

async function pickFrom(page: Page): Promise<(answer: unknown) => void> {
  let deliver: (answer: unknown) => void = () => {};
  page.answer = async (message) => (message.type === "query" ? CANDIDATES : new Promise((done) => (deliver = done)));
  page.picker().children[0]!.click();
  await settle();
  page.picker().children[0]!.click();
  await settle();
  return (answer) => deliver(answer);
}

test("a picked login lands only in the form that asked, even when focus moves before the reply", async () => {
  const { page, aUser, aPass, bUser, bPass } = twoForms();
  page.focus(aPass);
  const deliver = await pickFrom(page);
  page.focus(bPass);
  deliver({ ok: true, document: page.token(), username: "octo", password: "secret", totp: null });
  await settle();
  assert.deepEqual([aUser.value, aPass.value, bUser.value, bPass.value], ["", "", "", ""]);
});

test("a picked login fills the form it was picked for when nothing moved", async () => {
  const { page, aUser, aPass, bUser, bPass } = twoForms();
  page.focus(aPass);
  const deliver = await pickFrom(page);
  deliver({ ok: true, document: page.token(), username: "octo", password: "secret", totp: null });
  await settle();
  assert.deepEqual([aUser.value, aPass.value, bUser.value, bPass.value], ["octo", "secret", "", ""]);
});

test("a picked login is dropped when its form left the page before the reply", async () => {
  const { page, aUser, aPass } = twoForms();
  page.focus(aPass);
  const deliver = await pickFrom(page);
  aPass.parent?.remove();
  deliver({ ok: true, document: page.token(), username: "octo", password: "secret", totp: null });
  await settle();
  assert.deepEqual([aUser.value, aPass.value], ["", ""]);
});

test("a command fill only answers its own newest request and never a form focused afterwards", async () => {
  const { page, aUser, aPass, bUser, bPass } = twoForms();
  page.focus(aPass);
  const first = page.send({ type: "identify" }) as { document: string; request: number };
  const second = page.send({ type: "identify" }) as { document: string; request: number };
  const fill = (request: number) => page.send({ type: "fill", document: first.document, expectOrigin: ORIGIN, request, username: "octo", password: "secret", totp: null });
  fill(first.request);
  assert.deepEqual([aUser.value, aPass.value], ["", ""]);
  fill(second.request);
  assert.deepEqual([aUser.value, aPass.value], ["octo", "secret"]);
  aUser.value = "";
  aPass.value = "";
  page.focus(aPass);
  const third = page.send({ type: "identify" }) as { request: number };
  page.focus(bPass);
  fill(third.request);
  assert.deepEqual([aUser.value, aPass.value, bUser.value, bPass.value], ["", "", "", ""]);
});
