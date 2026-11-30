import assert from "node:assert/strict";
import { test } from "node:test";
const { useBrowser } = await import("../browser/store.ts");
const { useSettingsNav } = await import("../settings/settingsWindows.ts");
const { typedNavigationEngine } = await import("../engines/engines.ts");

const S = () => useBrowser.getState();
const tabCount = () => Object.keys(S().tabs).length;

test("ardia://settings and ardia://newtab open what they name instead of loading in a tab, with only the store loaded", () => {
  S().hydrate({});
  const w = S().createWindow({ url: "https://a.example/" });
  const page = Object.keys(S().tabs)[0];
  const before = tabCount();
  assert.equal(S().newTab(w, { url: "ardia://settings/passwords" }), "");
  assert.equal(useSettingsNav.getState().pane, "profiles");
  assert.equal(tabCount(), before, "no tab for a settings address");
  S().navigate(page, "ardia://settings/privacy");
  assert.equal(useSettingsNav.getState().pane, "general");
  assert.equal(S().tabs[page].url, "https://a.example/", "the page stays where it was");
  assert.equal(S().newTab(w, { url: "ardia://newtab" }), "");
  assert.equal(tabCount(), before + 1, "a blank new tab");
  assert.equal(S().newTab(w, { url: "ardia://history" }) !== "", true, "an app page is a tab");
});

test("chrome://settings opens as a Chromium page while the Ardia settings route stays native", () => {
  S().hydrate({});
  const w = S().createWindow({ url: "https://a.example/" });
  const id = S().newTab(w, { url: "chrome://settings" });
  assert.ok(id);
  const tab = S().tabs[id];
  assert.ok(tab);
  assert.equal(tab.url, "chrome://settings");
  assert.equal(typedNavigationEngine(S(), tab, "chrome://settings"), "chromium");
});
