import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const root = new URL("../", import.meta.url);
const header = readFileSync(new URL("src/ardia/desktop/generated/ac_desktop_capture_scripts.h", root), "utf8");
const script = (name) => header.match(new RegExp(`${name}\\[\\] = R"ardia_capture\\(([\\s\\S]*?)\\)ardia_capture";`))[1];

function element(tagName, x = 100, y = 100, width = 200, height = 160) {
  return {
    tagName, scrollLeft: 0, scrollTop: 0, clientWidth: width, clientHeight: height,
    scrollWidth: width, scrollHeight: height, root: null, parentElement: null, shadowRoot: null,
    getRootNode() { return this.root; },
    getBoundingClientRect() { return { x, y, left: x, top: y, width, height, right: x + width, bottom: y + height }; },
  };
}

function fixture() {
  const image = element("IMG");
  const window = {
    innerWidth: 800, innerHeight: 600, devicePixelRatio: 2, scrollX: 0, scrollY: 0,
    visualViewport: { width: 800, height: 600, scale: 1, offsetLeft: 0, offsetTop: 0 },
  };
  const document = {
    nodeType: 9, defaultView: window, nodes: [image],
    createTreeWalker(root) {
      let next = 0;
      return { nextNode: () => root.nodes[next++] ?? null };
    },
    elementsFromPoint: () => [image],
  };
  image.root = document;
  image.ownerDocument = document;
  const context = vm.createContext({ window, document, getComputedStyle: () => ({
    display: "inline", visibility: "visible", opacity: "1", backgroundImage: "none",
    position: "static", overflowX: "visible", overflowY: "visible",
  }) });
  const geometry = () => vm.runInContext(`(${script("kGeometryScript")})()`, context);
  const query = (expected) => JSON.parse(JSON.stringify(vm.runInContext(
    `(${script("kBlockQueryScript")})(${JSON.stringify(expected)}, 150, 150, 2)`, context)));
  return { image, window, document, context, geometry, query };
}

test("the shipped fixed block query rejects stale capture geometry and bounds inspection", () => {
  execFileSync("python3", [fileURLToPath(new URL("tools/generate_capture_scripts.py", root)), "--check"]);
  const f = fixture();
  const original = f.geometry();
  assert.deepEqual(f.query(original), { blocks: { candidates: [[100, 100, 200, 160]], best: 0 } });
  const style = f.context.getComputedStyle;
  f.context.getComputedStyle = (node) => {
    f.window.scrollY = 1;
    return style(node);
  };
  assert.deepEqual(f.query(original), { stale: true });
  f.context.getComputedStyle = style;
  f.window.scrollY = 0;
  for (const [object, field, value] of [
    [f.window, "scrollY", 100], [f.window, "innerWidth", 700],
    [f.window, "devicePixelRatio", 2.5], [f.window.visualViewport, "scale", 2],
    [f.window.visualViewport, "offsetLeft", 5], [f.image, "scrollTop", 3],
  ]) {
    const previous = object[field];
    object[field] = value;
    assert.deepEqual(f.query(original), { stale: true });
    object[field] = previous;
  }
  const shadow = element("DIV");
  shadow.ownerDocument = f.document;
  f.image.shadowRoot = { ownerDocument: f.document, nodes: [shadow] };
  const withShadow = f.geometry();
  shadow.scrollTop = 1;
  assert.deepEqual(f.query(withShadow), { stale: true });
  f.image.shadowRoot = null;
  const iframe = element("IFRAME");
  iframe.contentDocument = { ...f.document, defaultView: { ...f.window }, nodes: [] };
  f.document.nodes.push(iframe);
  const withFrame = f.geometry();
  iframe.contentDocument.defaultView.scrollY = 1;
  assert.deepEqual(f.query(withFrame), { stale: true });
  iframe.contentDocument = { ...iframe.contentDocument, defaultView: { ...f.window } };
  assert.deepEqual(f.query(withFrame), { stale: true });
  Object.defineProperty(iframe, "contentDocument", { get() { throw new Error("cross origin"); } });
  assert.equal(typeof f.geometry(), "string");
  f.document.nodes = Array.from({ length: 4097 }, () => element("DIV"));
  assert.equal(f.geometry(), null);
});
