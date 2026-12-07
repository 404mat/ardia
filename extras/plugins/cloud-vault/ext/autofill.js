(() => {
  if (window.top !== window || globalThis.__cloudVaultAutofill) return;
  Object.defineProperty(globalThis, "__cloudVaultAutofill", { value: true });

  const valueSetter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
  const DOCUMENT_TOKEN = crypto.randomUUID().replace(/-/g, "");
  const ORIGIN = location.origin;
  const USER_TYPES = new Set(["text", "email", "tel", ""]);
  let host = null;
  let root = null;
  let anchor = null;
  let captured = false;
  let offerTarget = null;

  const ask = (message) => chrome.runtime.sendMessage({ ...message, document: DOCUMENT_TOKEN }).catch(() => ({ ok: false }));

  const samePage = (answer, target) =>
    answer.document === DOCUMENT_TOKEN && location.origin === ORIGIN && document.visibilityState === "visible" && document.hasFocus() && (!target || target.isConnected);

  const visible = (input) => {
    const box = input.getBoundingClientRect();
    const style = getComputedStyle(input);
    const shown = typeof input.checkVisibility !== "function" || input.checkVisibility({ opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true });
    return shown && box.width > 1 && box.height > 1 && style.visibility !== "hidden" && style.display !== "none" && Number(style.opacity) > 0.1 && !input.disabled && !input.readOnly;
  };

  const passwordsIn = (scope) => [...scope.querySelectorAll("input[type=password]")].filter(visible);

  const usernameFor = (password) => {
    const scope = password.form || document;
    const inputs = [...scope.querySelectorAll("input")].filter((input) => visible(input));
    const at = inputs.indexOf(password);
    for (let index = at - 1; index >= 0; index--) {
      const input = inputs[index];
      if (USER_TYPES.has(input.type) && input.autocomplete !== "one-time-code") return input;
    }
    return null;
  };

  const codeField = () => [...document.querySelectorAll('input[autocomplete="one-time-code"]')].find(visible) || null;

  const setValue = (input, value) => {
    if (!input || typeof value !== "string") return;
    input.focus();
    valueSetter.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
  };

  const fill = (answer, target) => {
    if (!answer || answer.ok !== true || !samePage(answer, target)) return;
    const password = target && target.type === "password" ? target : passwordsIn(document)[0];
    if (password) {
      setValue(usernameFor(password), answer.username);
      setValue(password, answer.password);
    } else if (target) {
      setValue(target, answer.username);
    }
    if (answer.totp) setValue(codeField(), answer.totp);
    hide();
  };

  const hide = () => {
    if (host) host.remove();
    host = null;
    root = null;
  };

  const button = (label, onPick) => {
    const item = document.createElement("button");
    item.type = "button";
    item.textContent = label;
    item.addEventListener("click", (event) => {
      if (!event.isTrusted) return;
      event.preventDefault();
      event.stopPropagation();
      onPick();
    });
    return item;
  };

  const show = (input) => {
    hide();
    anchor = input;
    host = document.createElement("cloud-vault-key");
    root = host.attachShadow({ mode: "closed" });
    const box = input.getBoundingClientRect();
    const style = document.createElement("style");
    style.textContent =
      ":host{all:initial}div{position:fixed;z-index:2147483647;display:flex;flex-direction:column;gap:2px;padding:4px;border-radius:8px;background:Canvas;color:CanvasText;box-shadow:0 4px 16px rgba(0,0,0,.25);font:12px system-ui}button{all:unset;cursor:pointer;padding:4px 8px;border-radius:6px}button:hover{background:Highlight;color:HighlightText}";
    const panel = document.createElement("div");
    panel.style.left = `${Math.max(0, box.right - 28)}px`;
    panel.style.top = `${box.top + 2}px`;
    panel.append(
      button("🔑", async () => {
        const answer = await ask({ type: "query" });
        panel.textContent = "";
        if (!answer || answer.ok !== true || answer.candidates.length === 0) {
          panel.append(button(answer && answer.reason ? answer.reason : "No saved logins for this site", hide));
          return;
        }
        for (const candidate of answer.candidates.slice(0, 8)) {
          panel.append(button(candidate.username || candidate.title, async () => fill(await ask({ type: "fill", itemId: candidate.id }), anchor)));
        }
      }),
    );
    root.append(style, panel);
    document.documentElement.append(host);
  };

  document.addEventListener(
    "focusin",
    (event) => {
      const input = event.target;
      if (!(input instanceof HTMLInputElement) || !event.isTrusted) return;
      if (input.type === "password" || (USER_TYPES.has(input.type) && passwordsIn(input.form || document).length > 0)) show(input);
    },
    true,
  );

  document.addEventListener(
    "mousedown",
    (event) => {
      if (host && event.target !== host && event.target !== anchor) hide();
    },
    true,
  );

  const capture = (form) => {
    if (captured) return;
    const password = passwordsIn(form || document).find((input) => input.value);
    if (!password) return;
    captured = true;
    const username = usernameFor(password);
    ask({ type: "capture", username: username ? username.value : "", password: password.value });
  };

  document.addEventListener(
    "submit",
    (event) => {
      if (event.isTrusted && event.target instanceof HTMLFormElement) capture(event.target);
    },
    true,
  );

  document.addEventListener(
    "click",
    (event) => {
      const target = event.target instanceof Element ? event.target.closest('button,input[type="submit"]') : null;
      if (event.isTrusted && target && (target.type === "submit" || target.closest("form"))) capture(target.closest("form"));
    },
    true,
  );

  chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
    if (sender.id !== chrome.runtime.id || !message) return;
    if (message.type === "identify") {
      offerTarget = document.activeElement instanceof HTMLInputElement ? document.activeElement : null;
      sendResponse({ document: DOCUMENT_TOKEN, origin: location.origin });
      return;
    }
    if (message.type !== "fill" || message.expectOrigin !== location.origin) return;
    const target = offerTarget;
    offerTarget = null;
    if (target && document.activeElement !== target) return;
    fill({ ok: true, document: message.document, username: message.username, password: message.password, totp: message.totp }, target);
  });
})();
