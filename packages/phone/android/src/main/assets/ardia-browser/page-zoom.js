(baked) => {
  if (window.__ardiaPageZoom) return;
  const DESKTOP_LAYOUT_WIDTH = 980;
  const host = location.hostname.toLowerCase().replace(/\.$/, "").replace(/^www\./, "");
  const declared = new WeakMap();
  const written = new WeakMap();
  let zoom = baked && baked.host === host ? baked.zoom : 1;
  let own = null;

  const isViewport = (node) => node.nodeType === 1 && node.tagName === "META" && (node.getAttribute("name") || "").toLowerCase() === "viewport";
  const deviceWidth = () => {
    const width = Number(window.screen && window.screen.width);
    return width > 0 && isFinite(width) ? width : 0;
  };
  const scaled = (content) => {
    if (zoom === 1) return content;
    let width = null;
    const parts = [];
    for (const part of content.split(/[,;]/)) {
      const index = part.indexOf("=");
      const key = (index < 0 ? part : part.slice(0, index)).trim().toLowerCase();
      const value = index < 0 ? "" : part.slice(index + 1).trim();
      if (!key) continue;
      if (key === "width") { width = value; continue; }
      if (key === "initial-scale" || key === "minimum-scale") continue;
      if (key === "maximum-scale") {
        const number = parseFloat(value);
        if (isFinite(number) && number > 0) parts.push(key + "=" + (number * zoom).toFixed(4));
        continue;
      }
      parts.push(key + (index < 0 ? "" : "=" + value));
    }
    const number = width === null || width.toLowerCase() === "device-width" ? deviceWidth() : parseFloat(width);
    if (!(number > 0) || !isFinite(number)) return content;
    return ["width=" + Math.max(1, Math.round(number / zoom))].concat(parts).join(", ");
  };
  const pin = (meta) => {
    const content = meta.getAttribute("content") || "";
    if (written.get(meta) !== content) declared.set(meta, content);
    const wanted = scaled(declared.get(meta));
    written.set(meta, wanted);
    if (content !== wanted) meta.setAttribute("content", wanted);
  };
  const apply = () => {
    if (window.__ardiaDesktopViewport) return;
    const metas = Array.from(document.getElementsByTagName("meta")).filter((meta) => meta !== own && isViewport(meta));
    for (const meta of metas) pin(meta);
    if (metas.length || zoom === 1 || !document.head) {
      if (own) own.remove();
      own = null;
      return;
    }
    if (!own) {
      own = document.createElement("meta");
      own.setAttribute("name", "viewport");
    }
    own.setAttribute("content", "width=" + Math.round(DESKTOP_LAYOUT_WIDTH / zoom));
    if (own.parentNode !== document.head) document.head.prepend(own);
  };
  window.__ardiaPageZoom = (next) => {
    if (typeof next !== "number" || !isFinite(next) || next < 0.25 || next > 5) return;
    zoom = next;
    apply();
  };
  new MutationObserver((records) => {
    for (const record of records) {
      if (record.type === "attributes") {
        if (record.target !== own && isViewport(record.target)) apply();
        continue;
      }
      for (const node of record.addedNodes) {
        if (node !== own && (isViewport(node) || node === document.head)) { apply(); return; }
      }
    }
  }).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ["content", "name"] });
  apply();
}
