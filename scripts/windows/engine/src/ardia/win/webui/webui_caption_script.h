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
  let sampling = false;
  let requests = 0;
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
    if (button.closest("[inert]")) return false;
    if (typeof button.checkVisibility === "function") {
      return button.checkVisibility({ opacityProperty: true, visibilityProperty: true });
    }
    return getComputedStyle(button).visibility !== "hidden";
  };
  const shownButton = () => {
    for (const button of document.querySelectorAll(selector)) {
      const box = button.getBoundingClientRect();
      if (visible(button, box)) return { button, box };
    }
    return { button: document.querySelector(selector), box: null };
  };
  const sizes = typeof ResizeObserver === "function" ? new ResizeObserver(() => schedule()) : null;
  const report = () => {
    pending = false;
    const { button, box } = shownButton();
    if (sizes && button !== observed) {
      if (observed) sizes.unobserve(observed);
      if (button) sizes.observe(button);
      observed = button;
    }
    applyState(button);
    const rect = box ? { x: box.x, y: box.y, width: box.width, height: box.height } : null;
    const json = JSON.stringify(rect);
    if (json === last) return;
    last = json;
    const request = ++requests;
    host.invoke("ArdiaShell.setMaximizeButton", { rect }).catch(() => {
      if (request === requests) last = "";
    });
  };
  const moving = () => {
    if (typeof document.getAnimations !== "function") return false;
    const candidates = [...document.querySelectorAll(selector)];
    if (!candidates.length) return false;
    return document.getAnimations().some((animation) => {
      const target = animation.playState === "running" ? animation.effect?.target : null;
      return !!target && candidates.some((button) => target === button || target.contains(button));
    });
  };
  const sample = () => {
    report();
    if (moving()) requestAnimationFrame(sample);
    else sampling = false;
  };
  const follow = () => {
    schedule();
    if (sampling || typeof requestAnimationFrame !== "function" || !moving()) return;
    sampling = true;
    requestAnimationFrame(sample);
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
      applyState(shownButton().button);
    });
  }
  new MutationObserver(schedule).observe(document.documentElement, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ["class", "style", "hidden", "inert", "aria-label", "aria-hidden", "data-ardia-window-control"],
  });
  for (const type of ["transitionrun", "animationstart"]) {
    addEventListener(type, follow, true);
  }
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
