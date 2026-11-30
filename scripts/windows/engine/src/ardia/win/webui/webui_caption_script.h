#ifndef ARDIA_WIN_WEBUI_WEBUI_CAPTION_SCRIPT_H_
#define ARDIA_WIN_WEBUI_WEBUI_CAPTION_SCRIPT_H_

namespace ardia_win {

inline constexpr char kWindowsCaptionScript[] = R"ardia_caption((() => {
  "use strict";
  const host = window.__ardiaHost;
  if (!host || window.__ardiaWindowsCaption) return;
  Object.defineProperty(window, "__ardiaWindowsCaption", { value: true });
  const selector = [
    '.ardia-window-controls [role="button"][aria-label="Maximize"]',
    '.ardia-window-controls [role="button"][aria-label="Restore Down"]',
    '[data-ardia-window-control="zoom"]',
  ].join(", ");
  let last = "";
  let ncState = { hovered: false, pressed: false };
  let observed = null;
  let pending = false;
  const setFlag = (button, name, on) => {
    if (on) {
      if (button.getAttribute(name) !== "true") button.setAttribute(name, "true");
    } else if (button.hasAttribute(name)) {
      button.removeAttribute(name);
    }
  };
  const applyState = (button) => {
    if (!button) return;
    setFlag(button, "data-ardia-nc-hover", ncState.hovered);
    setFlag(button, "data-ardia-nc-pressed", ncState.pressed);
  };
  const visible = (button, box) => {
    if (!box || box.width <= 0 || box.height <= 0) return false;
    if (typeof button.checkVisibility === "function") {
      return button.checkVisibility({ opacityProperty: true, visibilityProperty: true });
    }
    return getComputedStyle(button).visibility !== "hidden";
  };
  const sizes = typeof ResizeObserver === "function" ? new ResizeObserver(() => schedule()) : null;
  const report = () => {
    pending = false;
    const button = document.querySelector(selector);
    if (sizes && button !== observed) {
      if (observed) sizes.unobserve(observed);
      if (button) sizes.observe(button);
      observed = button;
    }
    applyState(button);
    const box = button ? button.getBoundingClientRect() : null;
    const rect = visible(button, box) ? { x: box.x, y: box.y, width: box.width, height: box.height } : null;
    const json = JSON.stringify(rect);
    if (json === last) return;
    last = json;
    host.invoke("ArdiaShell.setMaximizeButton", { rect }).catch(() => { last = ""; });
  };
  const schedule = () => {
    if (pending) return;
    pending = true;
    setTimeout(report, 0);
  };
  if (typeof host.onEvent === "function") {
    host.onEvent((module, event, payload) => {
      if (module !== "ArdiaShell" || event !== "maximizeButtonState" || !payload || typeof payload !== "object") return;
      if (payload.windowId && host.bootstrap?.windowId && payload.windowId !== host.bootstrap.windowId) return;
      ncState = { hovered: payload.hovered === true, pressed: payload.pressed === true };
      applyState(document.querySelector(selector));
    });
  }
  new MutationObserver(schedule).observe(document.documentElement, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ["class", "style", "hidden", "aria-label", "aria-hidden", "data-ardia-window-control"],
  });
  for (const type of ["transitionend", "transitioncancel", "animationend", "animationcancel"]) {
    addEventListener(type, schedule, true);
  }
  addEventListener("resize", schedule);
  setInterval(report, 250);
  report();
})();
)ardia_caption";

}

#endif
