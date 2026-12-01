import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = readFileSync(new URL("../../../../packages/phone/android/src/main/assets/ardia-browser/page-zoom.js", import.meta.url), "utf8");

type FakeMeta = { nodeType: 1; tagName: string; attributes: Map<string, string>; parentNode: FakeHead | null; getAttribute(name: string): string | null; setAttribute(name: string, value: string): void; remove(): void };
type FakeHead = { children: FakeMeta[]; prepend(meta: FakeMeta): void };

const meta = (content: string | null): FakeMeta => {
  const node: FakeMeta = {
    nodeType: 1,
    tagName: "META",
    attributes: new Map([["name", "viewport"]]),
    parentNode: null,
    getAttribute: (name) => node.attributes.get(name) ?? null,
    setAttribute: (name, value) => void node.attributes.set(name, value),
    remove: () => {
      if (node.parentNode) node.parentNode.children = node.parentNode.children.filter((child) => child !== node);
      node.parentNode = null;
    },
  };
  if (content !== null) node.attributes.set("content", content);
  return node;
};

const page = (hostname: string, metas: FakeMeta[], baked: { host: string | null; zoom: number }) => {
  const head: FakeHead = { children: [], prepend: (node) => void head.children.unshift(Object.assign(node, { parentNode: head })) };
  for (const node of metas) head.children.push(Object.assign(node, { parentNode: head }));
  const window: Record<string, unknown> = { screen: { width: 393 } };
  const document = { head, getElementsByTagName: () => [...head.children], createElement: () => meta(null) };
  class MutationObserver {
    observe() {}
  }
  new Function("window", "document", "location", "MutationObserver", `(${source.trim()})(${JSON.stringify(baked)});`)(window, document, { hostname }, MutationObserver);
  return { head, setZoom: window.__ardiaPageZoom as (zoom: number) => void };
};

test("Android Page Zoom narrows a responsive page's layout viewport and leaves its scale to the overview fit, so content wider than the narrowed width is fitted, not cut off", () => {
  const declared = meta("width=device-width, initial-scale=1.0, user-scalable=yes, minimum-scale=0.25, maximum-scale=5.0");
  page("www.news.example", [declared], { host: "news.example", zoom: 1.5 });
  assert.equal(declared.getAttribute("content"), "width=262, user-scalable=yes, maximum-scale=7.5000");
});

test("a desktop page without a viewport gets one at the desktop width over the zoom, and it is removed at 100%", () => {
  const { head, setZoom } = page("old.example", [], { host: "old.example", zoom: 2 });
  assert.equal(head.children.length, 1);
  assert.equal(head.children[0]!.getAttribute("content"), "width=490");
  setZoom(1);
  assert.equal(head.children.length, 0);
});

test("a live zoom change rewrites from the page's own declaration, and 100% gives it back unchanged", () => {
  const declared = meta("width=device-width,initial-scale=1");
  const { setZoom } = page("news.example", [declared], { host: "news.example", zoom: 1 });
  assert.equal(declared.getAttribute("content"), "width=device-width,initial-scale=1");
  setZoom(2);
  assert.equal(declared.getAttribute("content"), "width=197");
  setZoom(0.5);
  assert.equal(declared.getAttribute("content"), "width=786");
  setZoom(1);
  assert.equal(declared.getAttribute("content"), "width=device-width,initial-scale=1");
});

test("a zoom baked for another host is not applied, and values outside the levels are refused", () => {
  const declared = meta("width=device-width");
  const { setZoom } = page("other.example", [declared], { host: "news.example", zoom: 1.5 });
  assert.equal(declared.getAttribute("content"), "width=device-width");
  for (const wrong of [Number.NaN, Infinity, 0, -1, 100]) setZoom(wrong);
  assert.equal(declared.getAttribute("content"), "width=device-width");
});
