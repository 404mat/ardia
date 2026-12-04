() => {
  const name = "__ardiaCaptureGeometryV1";
  const state = globalThis[name] || (globalThis[name] = { identities: new WeakMap(), next: 0 });
  const identity = (object) => {
    if (!state.identities.has(object)) state.identities.set(object, ++state.next);
    return state.identities.get(object);
  };
  const values = [];
  let count = 0;
  const visit = (root, depth) => {
    if (depth > 4) return false;
    const page = root.nodeType === 9 ? root : root.ownerDocument;
    if (!page || !page.defaultView) return false;
    if (root === page) {
      const view = page.defaultView;
      const visual = view.visualViewport;
      values.push(identity(page), view.innerWidth, view.innerHeight, view.devicePixelRatio,
        view.scrollX, view.scrollY, visual ? visual.width : view.innerWidth,
        visual ? visual.height : view.innerHeight, visual ? visual.scale : 1,
        visual ? visual.offsetLeft : 0, visual ? visual.offsetTop : 0);
    }
    const walker = page.createTreeWalker(root, 1);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (++count > 4096) return false;
      const rect = node.getBoundingClientRect();
      values.push(identity(node), rect.x, rect.y, rect.width, rect.height,
        node.scrollLeft, node.scrollTop, node.clientWidth, node.clientHeight,
        node.scrollWidth, node.scrollHeight);
      if (node.shadowRoot && !visit(node.shadowRoot, depth + 1)) return false;
      if (node.tagName === "IFRAME") {
        let inside = null;
        try { inside = node.contentDocument; } catch (e) {}
        if (inside && !visit(inside, depth + 1)) return false;
      }
    }
    return true;
  };
  if (!visit(document, 0) || !values.every(Number.isFinite)) return null;
  const encoded = JSON.stringify(values);
  return encoded.length <= 524288 ? encoded : null;
}
