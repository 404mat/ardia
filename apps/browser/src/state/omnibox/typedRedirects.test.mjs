import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { buildSuggestions } from "@ardia/core";
import { removeDocument } from "../../platform/documents.ts";
import { useBrowser } from "../browser/store.ts";
import {
  clearTypedRedirects,
  forgetTypedRedirectsProfile,
  recordTypedRedirect,
  removeTypedRedirects,
  resetTypedRedirectsForTests,
  startTypedRedirects,
  TYPED_REDIRECTS_DOCUMENT,
  typedRedirectsOf,
} from "./typedRedirects.ts";

const S = () => useBrowser.getState();

function resetStore() {
  removeDocument(TYPED_REDIRECTS_DOCUMENT);
  resetTypedRedirectsForTests();
  useBrowser.setState({
    windows: { w1: { id: "w1", kind: "normal", profileId: "default", activeTabId: "t1", tabIds: ["t1"], sidebarOpen: true, sidebarWidth: 240 } },
    windowOrder: ["w1"],
    profiles: { default: { id: "default", name: "Default", color: "blue", engineProfile: "" } },
    profileOrder: ["default"],
    tabs: {
      t1: { id: "t1", windowId: "w1", profileId: "default", url: "", title: "", favicon: null, pinned: false, loading: false, page: { kind: "empty" } },
      priv: { id: "priv", windowId: "w1", profileId: "incognito:1", url: "", title: "", favicon: null, pinned: false, loading: false, page: { kind: "empty" } },
    },
    history: {},
    settings: { ...S().settings, commandBarHistory: true },
  });
}

beforeEach(resetStore);

test("typed redirect records alias, settles title/favicon, and drives buildSuggestions", () => {
  let clock = 1_000_000;
  const stop = startTypedRedirects(() => clock);
  try {
    recordTypedRedirect("t1", "https://gmail.com", clock);
    useBrowser.setState((s) => ({
      tabs: { ...s.tabs, t1: { ...s.tabs.t1, url: "https://gmail.com/" } },
    }));
    assert.deepEqual(typedRedirectsOf(S(), "default"), []);

    clock += 500;
    useBrowser.setState((s) => ({
      tabs: { ...s.tabs, t1: { ...s.tabs.t1, url: "https://mail.google.com/mail/u/0/#inbox", title: "", favicon: null } },
    }));
    let rows = typedRedirectsOf(S(), "default");
    assert.equal(rows.length, 1);
    assert.equal(rows[0].url, "https://gmail.com/");
    assert.equal(rows[0].targetUrl, "https://mail.google.com/mail/u/0/#inbox");
    assert.equal(rows[0].visits, 1);

    clock += 500;
    useBrowser.setState((s) => ({
      tabs: { ...s.tabs, t1: { ...s.tabs.t1, title: "Inbox - Gmail", favicon: "https://ssl.gstatic.com/ui/v1/icons/mail/rfr/gmail.ico" } },
    }));
    rows = typedRedirectsOf(S(), "default");
    assert.equal(rows[0].title, "Inbox - Gmail");
    assert.equal(rows[0].favicon, "https://ssl.gstatic.com/ui/v1/icons/mail/rfr/gmail.ico");
    assert.equal(rows[0].visits, 1);

    const partial = buildSuggestions("gma", { tabs: [], history: rows }, { now: clock });
    assert.equal(partial.completion, "il.com");
    assert.equal(partial.items[0]?.kind, "page");
    assert.equal(partial.items[0]?.url, "https://gmail.com/");
    assert.equal(partial.items[0]?.title, "Inbox - Gmail");

    const full = buildSuggestions("gmail.com", { tabs: [], history: rows }, { now: clock });
    assert.equal(full.items[0]?.kind, "page");
    assert.equal(full.items[0]?.url, "https://gmail.com/");
    assert.equal(full.items[0]?.title, "Inbox - Gmail");
    assert.equal(full.items[0]?.visited, true);

    resetTypedRedirectsForTests();
    const reloaded = typedRedirectsOf(S(), "default");
    assert.equal(reloaded.length, 1);
    assert.equal(reloaded[0].url, "https://gmail.com/");
    assert.equal(reloaded[0].title, "Inbox - Gmail");
  } finally {
    stop();
  }
});

test("ignores same-host redirects, incognito, and commandBarHistory=false", () => {
  let clock = 2_000_000;
  const stop = startTypedRedirects(() => clock);
  try {
    recordTypedRedirect("t1", "https://example.com", clock);
    useBrowser.setState((s) => ({
      tabs: { ...s.tabs, t1: { ...s.tabs.t1, url: "https://www.example.com/home" } },
    }));
    assert.deepEqual(typedRedirectsOf(S(), "default"), []);

    recordTypedRedirect("priv", "https://gmail.com", clock);
    useBrowser.setState((s) => ({
      tabs: { ...s.tabs, priv: { ...s.tabs.priv, url: "https://mail.google.com/mail/u/0/#inbox" } },
    }));
    assert.deepEqual(typedRedirectsOf(S(), "default"), []);

    useBrowser.setState((s) => ({ settings: { ...s.settings, commandBarHistory: false } }));
    recordTypedRedirect("t1", "https://gmail.com", clock);
    useBrowser.setState((s) => ({
      tabs: { ...s.tabs, t1: { ...s.tabs.t1, url: "https://mail.google.com/mail/u/0/#inbox" } },
    }));
    useBrowser.setState((s) => ({ settings: { ...s.settings, commandBarHistory: true } }));
    assert.deepEqual(typedRedirectsOf(S(), "default"), []);
  } finally {
    stop();
  }
});

test("removeHistory, clearHistory, and profile cleanup prune typed redirects", () => {
  let clock = 3_000_000;
  const stop = startTypedRedirects(() => clock);
  try {
    recordTypedRedirect("t1", "https://gmail.com", clock);
    useBrowser.setState((s) => ({
      tabs: { ...s.tabs, t1: { ...s.tabs.t1, url: "https://mail.google.com/mail/u/0/#inbox", title: "Gmail" } },
    }));
    clock += 10_000;
    recordTypedRedirect("t1", "https://fb.com", clock);
    useBrowser.setState((s) => ({
      tabs: { ...s.tabs, t1: { ...s.tabs.t1, url: "https://www.facebook.com/", title: "Facebook" } },
    }));
    assert.equal(typedRedirectsOf(S(), "default").length, 2);

    removeTypedRedirects("", ["https://mail.google.com/mail/u/0/#inbox"]);
    assert.deepEqual(
      typedRedirectsOf(S(), "default").map((r) => r.url),
      ["https://fb.com/"],
    );

    clearTypedRedirects("", clock - 1, clock + 1);
    assert.deepEqual(typedRedirectsOf(S(), "default"), []);

    recordTypedRedirect("t1", "https://docs.new", clock);
    useBrowser.setState((s) => ({
      tabs: { ...s.tabs, t1: { ...s.tabs.t1, url: "https://docs.google.com/document/d/1", title: "Untitled" } },
    }));
    assert.equal(typedRedirectsOf(S(), "default").length, 1);
    forgetTypedRedirectsProfile("");
    assert.deepEqual(typedRedirectsOf(S(), "default"), []);
  } finally {
    stop();
  }
});
