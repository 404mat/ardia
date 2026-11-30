import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { buildSuggestions } from "@ardia/core";
import { readDocument, removeDocument, saveDocument } from "../../platform/documents.ts";
import { useBrowser } from "../browser/store.ts";
import { setConsentPeriod } from "../telemetry/consentPeriod.ts";
import { takeInlineCompletionCounts } from "../telemetry/inlineCompletionCounts.ts";
import { knownHosts } from "./knownHosts.ts";
import { openFromBar } from "./openFromBar.ts";
import {
  dropTypedLoad,
  clearTypedRedirects,
  forgetTypedRedirectsProfile,
  LANDING_SETTLE_MS,
  noteTypedLoad,
  noteTypedRedirectCommit,
  noteTypedRedirectFavicon,
  removeTypedRedirects,
  resetTypedRedirectsForTests,
  startTypedRedirects,
  TYPED_INTENT_MS,
  TYPED_REDIRECTS_DOCUMENT,
  typedRedirectsOf,
  typedRedirectWatchSize,
} from "./typedRedirects.ts";
import { isHttpUrl, MAX_REDIRECT_PROFILES, MAX_REDIRECT_TITLE_CHARS, MAX_REDIRECT_URL_BYTES, MAX_REDIRECTS_PER_PROFILE, parseTypedRedirects, readTypedRedirects, recordTypedRedirectVisit, serializeTypedRedirects, utf8Bytes, writableTypedRedirects } from "./typedRedirectsStore.ts";

const S = () => useBrowser.getState();
const GMAIL = "https://gmail.com/";
const INBOX = "https://mail.google.com/mail/u/0/#inbox";
const GMAIL_ICON = "https://ssl.gstatic.com/ui/v1/icons/mail/rfr/gmail.ico";

const blankTab = (id, profileId = "default") => ({ id, windowId: "w1", profileId, url: "", title: "", favicon: null, pinned: false, loading: false, page: { kind: "loaded", nav: { url: "", seq: 1 } } });

beforeEach(() => {
  removeDocument(TYPED_REDIRECTS_DOCUMENT);
  resetTypedRedirectsForTests();
  setConsentPeriod(false, null);
  takeInlineCompletionCounts();
  useBrowser.setState({
    windows: { w1: { id: "w1", kind: "normal", profileId: "default", activeTabId: "t1", tabIds: ["t1", "hn"], sidebarOpen: true, sidebarWidth: 240 } },
    windowOrder: ["w1"],
    profiles: { default: { id: "default", name: "Default", color: "blue", engineProfile: "" } },
    profileOrder: ["default"],
    tabs: {
      t1: blankTab("t1"),
      priv: blankTab("priv", "incognito:1"),
      hn: { ...blankTab("hn"), url: "https://news.ycombinator.com/", title: "Hacker News", favicon: "https://news.ycombinator.com/favicon.ico", page: { kind: "loaded", nav: { url: "https://news.ycombinator.com/", seq: 1 } } },
    },
    history: {},
    settings: { ...S().settings, commandBarHistory: true },
  });
});

let seq = 10;
const typedLoad = (tabId, url, start = {}) => {
  useBrowser.setState((st) => ({ tabs: { ...st.tabs, [tabId]: { ...st.tabs[tabId], page: { kind: "loaded", nav: { url, seq: ++seq } } } } }));
  noteTypedLoad(tabId, url, start);
};
const rows = () => typedRedirectsOf(S(), "default").map((r) => [r.url, r.targetUrl, r.title, r.favicon]);
const commit = (tabId, committedUrl, committedAt, title = "", now = committedAt) => noteTypedRedirectCommit(tabId, { url: committedUrl, title, committedUrl, committedAt }, now);

test("a typed address that lands on another site is remembered with the landing page's title and icon", () => {
  setConsentPeriod(true, "epoch-1");
  typedLoad("t1", "https://gmail.com", { at: 1_000 });
  commit("t1", INBOX, 1_200, "mail.google.com/mail/u/0/#inbox");
  assert.deepEqual(rows(), [[GMAIL, INBOX, "", null]]);
  noteTypedRedirectCommit("t1", { url: INBOX, title: "Inbox - Gmail", committedUrl: INBOX, committedAt: 1_200 }, 1_500);
  noteTypedRedirectFavicon("t1", GMAIL_ICON, 1_550);
  assert.equal(rows()[0][3], null, "an icon while the tab still shows another site is not the landing's");
  useBrowser.setState((st) => ({ tabs: { ...st.tabs, t1: { ...st.tabs.t1, url: INBOX } } }));
  noteTypedRedirectFavicon("t1", GMAIL_ICON, 1_600);
  assert.deepEqual(rows(), [[GMAIL, INBOX, "Inbox - Gmail", GMAIL_ICON]]);
  const [row] = typedRedirectsOf(S(), "default");
  assert.deepEqual([row.visits, row.lastVisit], [1, 1_200]);
  assert.equal(takeInlineCompletionCounts().command_bar_typed_redirects_recorded, 1);

  const partial = buildSuggestions("gma", { tabs: [], history: typedRedirectsOf(S(), "default") }, { now: 2_000 });
  assert.equal(partial.completion, "il.com");
  assert.deepEqual([partial.items[0]?.kind, partial.items[0]?.url, partial.items[0]?.title], ["page", GMAIL, "Inbox - Gmail"]);
  assert.ok(knownHosts(S(), "default").includes("gmail.com"));

  resetTypedRedirectsForTests();
  assert.deepEqual(rows(), [[GMAIL, INBOX, "Inbox - Gmail", GMAIL_ICON]], "the row is read back from the document");
});

test("typing an address from a page on another site never records that page", () => {
  const stop = startTypedRedirects();
  try {
    openFromBar("https://example.com", "hn", "current");
    assert.equal(S().tabs.hn.url, "https://news.ycombinator.com/", "the tab still shows the old page while the typed load starts");
    commit("hn", "https://news.ycombinator.com/", 1, "Hacker News", Date.now());
    commit("hn", "https://example.com/", Date.now() + 5, "Example Domain");
    assert.deepEqual(rows(), []);
  } finally {
    stop();
  }
});

test("a search, and then a result on another site, records nothing", () => {
  openFromBar("https://www.google.com/search?q=my+private+query", "t1", "current");
  const at = Date.now() + 5;
  commit("t1", "https://en.wikipedia.org/wiki/Query", at, "Query - Wikipedia");
  assert.deepEqual(rows(), []);
  assert.equal(typedRedirectWatchSize(), 0, "an address with a query never starts a watch");
});

test("the typed load's first page settles it, so a link to another site afterwards records nothing", () => {
  typedLoad("t1", "https://example.com", { at: 1_000 });
  commit("t1", "https://example.com/", 1_100, "Example");
  commit("t1", "https://iana.org/domains", 1_300, "IANA");
  assert.deepEqual(rows(), []);
  assert.equal(typedRedirectWatchSize(), 0);
});

test("the landing page's title and icon are taken only until the next page and for 10 seconds", () => {
  typedLoad("t1", "https://gmail.com", { at: 1_000 });
  commit("t1", INBOX, 1_100);
  commit("t1", "https://accounts.google.com/", 1_400, "Sign in");
  noteTypedRedirectFavicon("t1", "https://accounts.google.com/icon.ico", 1_500);
  assert.deepEqual(rows(), [[GMAIL, INBOX, "", null]]);

  typedLoad("t1", "https://fb.com", { at: 2_000 });
  commit("t1", "https://www.facebook.com/", 2_100);
  noteTypedRedirectFavicon("t1", "https://www.facebook.com/favicon.ico", 2_100 + LANDING_SETTLE_MS + 1);
  noteTypedRedirectFavicon("t1", "data:image/png;base64,AA", 2_200);
  assert.equal(typedRedirectsOf(S(), "default").find((r) => r.url === "https://fb.com/")?.favicon, null);
});

test("a commit older than the typed load, or after the 20 second window, records nothing", () => {
  typedLoad("t1", "https://gmail.com", { at: 1_000 });
  commit("t1", INBOX, 900);
  commit("t1", INBOX, 1_000 + TYPED_INTENT_MS + 1, "", 1_000 + TYPED_INTENT_MS + 1);
  assert.deepEqual(rows(), []);
});

test("without a commit time (Windows, or Linux with reports off), a change of committed address settles the typed load", () => {
  const report = (tabId, committedUrl, title = "", now = 5_000) => noteTypedRedirectCommit(tabId, { url: committedUrl, title, committedUrl, committedAt: undefined }, now);
  typedLoad("hn", "https://gmail.com", { shownBefore: "https://news.ycombinator.com/", at: 1_000 });
  report("hn", "https://news.ycombinator.com/", "Hacker News", 1_050);
  report("hn", "https://news.ycombinator.com/item?id=1", "A story", 1_060);
  assert.deepEqual(rows(), [], "the old page moving within its own site settles nothing worth saving");
  typedLoad("hn", "https://gmail.com", { shownBefore: "https://news.ycombinator.com/", at: 2_000 });
  report("hn", INBOX, "Inbox - Gmail", 2_100);
  assert.deepEqual(rows(), [[GMAIL, INBOX, "Inbox - Gmail", null]]);
  report("hn", "https://iana.org/", "IANA", 2_200);
  assert.deepEqual(rows(), [[GMAIL, INBOX, "Inbox - Gmail", null]], "the next page ends the landing");
  typedLoad("t1", "https://example.com", { at: 3_000 });
  report("t1", "https://example.com/", "Example", 3_100);
  report("t1", "https://iana.org/", "IANA", 3_200);
  assert.equal(rows().length, 1);
  typedLoad("hn", "https://news.ycombinator.com/", { shownBefore: "https://news.ycombinator.com/", at: 4_000 });
  assert.equal(typedRedirectWatchSize(), 0, "typing the page already shown starts no watch");
});

test("without a committed address (the Mac with commit reports off), the reported address of the new document is the landing", () => {
  typedLoad("t1", "https://gmail.com", { at: 1_000 });
  noteTypedRedirectCommit("t1", { url: INBOX, title: "", committedUrl: undefined, committedAt: 1_200 }, 1_200);
  noteTypedRedirectCommit("t1", { url: INBOX, title: "Inbox - Gmail", committedUrl: undefined, committedAt: 1_200 }, 1_400);
  assert.deepEqual(rows(), [[GMAIL, INBOX, "Inbox - Gmail", null]]);
});

test("same-site redirects, Private windows and history suggestions off record nothing", () => {
  typedLoad("t1", "https://example.com", { at: 1_000 });
  commit("t1", "https://www.example.com/home", 1_100);
  typedLoad("priv", "https://gmail.com", { at: 1_000 });
  commit("priv", INBOX, 1_100);
  useBrowser.setState((s) => ({ settings: { ...s.settings, commandBarHistory: false } }));
  typedLoad("t1", "https://gmail.com", { at: 2_000 });
  commit("t1", INBOX, 2_100);
  useBrowser.setState((s) => ({ settings: { ...s.settings, commandBarHistory: true } }));
  typedLoad("t1", "https://gmail.com", { at: 3_000 });
  useBrowser.setState((s) => ({ settings: { ...s.settings, commandBarHistory: false } }));
  commit("t1", INBOX, 3_100);
  useBrowser.setState((s) => ({ settings: { ...s.settings, commandBarHistory: true } }));
  assert.deepEqual(rows(), []);
});

test("closing the tab drops its watch", () => {
  const stop = startTypedRedirects();
  try {
    typedLoad("t1", "https://gmail.com");
    assert.equal(typedRedirectWatchSize(), 1);
    useBrowser.setState((s) => {
      const { t1: _gone, ...tabs } = s.tabs;
      return { tabs };
    });
    assert.equal(typedRedirectWatchSize(), 0);
  } finally {
    stop();
  }
});

test("opening a remembered address from the command bar is counted once it loads, and the visit adds to its row", () => {
  recordTypedRedirectVisit("", { url: GMAIL, targetUrl: INBOX, title: "Inbox", favicon: null, at: 1 });
  setConsentPeriod(true, "epoch-1");
  typedLoad("t1", "https://gmail.com", { at: 1_000 });
  commit("t1", INBOX, 1_100);
  typedLoad("t1", "https://example.com", { at: 2_000 });
  commit("t1", "https://example.com/", 2_100);
  const counts = takeInlineCompletionCounts();
  assert.deepEqual([counts.command_bar_typed_redirects_chosen, counts.command_bar_typed_redirects_recorded], [1, 1]);
  assert.equal(typedRedirectsOf(S(), "default")[0].visits, 2);
});

test("removing a page drops rows typed or landed on it, by page", () => {
  recordTypedRedirectVisit("", { url: GMAIL, targetUrl: INBOX, title: "", favicon: null, at: 1 });
  recordTypedRedirectVisit("", { url: "https://fb.com/", targetUrl: "https://www.facebook.com/", title: "", favicon: null, at: 2 });
  removeTypedRedirects("", ["https://mail.google.com/mail/u/0/"]);
  assert.deepEqual(rows().map((r) => r[0]), ["https://fb.com/"]);
  removeTypedRedirects("", ["https://fb.com"]);
  assert.deepEqual(rows(), []);
});

test("clearing a range keeps visits outside it, and a deleted profile loses its rows", () => {
  recordTypedRedirectVisit("", { url: GMAIL, targetUrl: INBOX, title: "", favicon: null, at: 100 });
  recordTypedRedirectVisit("", { url: "https://fb.com/", targetUrl: "https://www.facebook.com/", title: "", favicon: null, at: 200 });
  clearTypedRedirects("", 150, 250);
  assert.deepEqual(rows().map((r) => r[0]), [GMAIL]);
  forgetTypedRedirectsProfile("");
  assert.deepEqual(rows(), []);
  assert.deepEqual(JSON.parse(readDocument(TYPED_REDIRECTS_DOCUMENT)), { version: 1, profiles: {} });
});

test("each profile keeps its newest 500, and the profile count is capped", () => {
  for (let n = 0; n < MAX_REDIRECTS_PER_PROFILE + 25; n++) recordTypedRedirectVisit("", { url: `https://site${n}.test/`, targetUrl: "https://landing.test/", title: "", favicon: null, at: n + 1 });
  const kept = typedRedirectsOf(S(), "default");
  assert.equal(kept.length, MAX_REDIRECTS_PER_PROFILE);
  assert.equal(kept[0].url, `https://site${MAX_REDIRECTS_PER_PROFILE + 24}.test/`);
  assert.ok(kept.every((r) => r.lastVisit > 25));
  for (let n = 1; n < MAX_REDIRECT_PROFILES; n++) recordTypedRedirectVisit(`Profile ${n}`, { url: GMAIL, targetUrl: INBOX, title: "", favicon: null, at: 1 });
  assert.equal(recordTypedRedirectVisit("Another", { url: GMAIL, targetUrl: INBOX, title: "", favicon: null, at: 1 }), false);
});

test("the GPUI app's document reads as written and round-trips", () => {
  const written = '{"version":1,"profiles":{"":[{"url":"https://gmail.com/","targetUrl":"https://mail.google.com/mail/u/0/#inbox","title":"Inbox - Gmail","favicon":"https://ssl.gstatic.com/gmail.ico","visits":3,"lastVisit":1795000000000.5}],"Profile 1":[]}}';
  saveDocument(TYPED_REDIRECTS_DOCUMENT, written);
  resetTypedRedirectsForTests();
  assert.deepEqual(typedRedirectsOf(S(), "default"), [{ url: GMAIL, targetUrl: INBOX, title: "Inbox - Gmail", favicon: "https://ssl.gstatic.com/gmail.ico", visits: 3, lastVisit: 1795000000000 }]);
  assert.equal(parseTypedRedirects(written).has("Profile 1"), false);
});

test("hostile rows are refused one by one", () => {
  const long = `https://a.test/${"x".repeat(MAX_REDIRECT_URL_BYTES)}`;
  const text = JSON.stringify({
    profiles: {
      ["__proto__"]: [{ url: GMAIL, targetUrl: INBOX }],
      "": [
        null, 7, "https://gmail.com/", [],
        { url: GMAIL },
        { url: 5, targetUrl: INBOX },
        { url: "javascript:alert(1)", targetUrl: INBOX },
        { url: "https://example.com", targetUrl: "https://www.example.com/" },
        { url: long, targetUrl: INBOX },
        { url: "https://ok.test", targetUrl: INBOX, title: "t".repeat(5000), favicon: 9, visits: -3, lastVisit: "soon" },
        { url: "https://ok.test/", targetUrl: "https://dupe.test/", lastVisit: 99 },
        { url: "https://big.test/", targetUrl: INBOX, visits: 1e300, lastVisit: 1e300 },
      ],
      "Profile 2": { url: GMAIL, targetUrl: INBOX },
    },
  });
  const list = parseTypedRedirects(text);
  assert.equal(list.get("__proto__")?.length, 1);
  assert.equal(Object.getPrototypeOf({}), Object.prototype);
  assert.equal(list.has("Profile 2"), false);
  const shown = list.get("");
  assert.equal(shown.length, 2);
  assert.deepEqual([shown[0].url, shown[0].visits, shown[0].lastVisit], ["https://big.test/", 0xffff_ffff, Number.MAX_SAFE_INTEGER]);
  assert.deepEqual([shown[1].url, shown[1].targetUrl, Array.from(shown[1].title).length, shown[1].favicon, shown[1].visits, shown[1].lastVisit], ["https://ok.test/", INBOX, MAX_REDIRECT_TITLE_CHARS, null, 1, 0]);
  assert.equal(parseTypedRedirects('{"profiles":[1,2]}').size, 0);
  assert.equal(parseTypedRedirects("{}").size, 0);
  assert.equal(parseTypedRedirects("not json").size, 0);
  const profiles = {};
  for (let n = 0; n < MAX_REDIRECT_PROFILES + 10; n++) profiles[`Profile ${n}`] = [{ url: GMAIL, targetUrl: INBOX }];
  assert.equal(parseTypedRedirects(JSON.stringify({ profiles })).size, MAX_REDIRECT_PROFILES);
});

test("a late title or icon never brings back a row that was removed", () => {
  typedLoad("t1", "https://gmail.com", { at: 1_000 });
  commit("t1", INBOX, 1_100);
  removeTypedRedirects("", [GMAIL]);
  useBrowser.setState((st) => ({ tabs: { ...st.tabs, t1: { ...st.tabs.t1, url: INBOX } } }));
  noteTypedRedirectFavicon("t1", GMAIL_ICON, 1_200);
  noteTypedRedirectCommit("t1", { url: INBOX, title: "Inbox - Gmail", committedUrl: INBOX, committedAt: 1_100 }, 1_300);
  assert.deepEqual(rows(), []);
  assert.equal(typedRedirectWatchSize(), 0);
});

test("a typed load that never started, or ended without a page, can't be settled by a later page", () => {
  noteTypedLoad("t1", "https://gmail.com", { navigationBefore: 1, at: 1_000 });
  assert.equal(typedRedirectWatchSize(), 0, "a navigation a plugin held or refused starts no watch");
  useBrowser.setState((st) => ({ tabs: { ...st.tabs, t1: { ...st.tabs.t1, page: { kind: "loaded", nav: { url: "https://plugin.example/", seq: 5 } } } } }));
  noteTypedLoad("t1", "https://gmail.com", { navigationBefore: 1, at: 1_000 });
  assert.equal(typedRedirectWatchSize(), 0, "a navigation a plugin rewrote to another address starts no watch");
  typedLoad("t1", "https://gmail.com", { at: 1_000 });
  noteTypedRedirectCommit("t1", { url: "https://gmail.com/", title: "", committedUrl: "", committedAt: 900, isLoading: true }, 1_050);
  noteTypedRedirectCommit("t1", { url: "https://gmail.com/", title: "", committedUrl: "", committedAt: 900, isLoading: false }, 1_200);
  commit("t1", "https://iana.org/", 1_500, "IANA");
  assert.deepEqual(rows(), []);
});

test("a search engine whose template puts the terms in the path starts no watch", () => {
  useBrowser.setState((st) => ({ settings: { ...st.settings, customSearchEngines: [{ id: "c1", name: "Find", keyword: "find", url: "https://search.example/find/%s" }] } }));
  typedLoad("t1", "https://search.example/find/my%20private%20query", { at: 1_000 });
  assert.equal(typedRedirectWatchSize(), 0);
});

test("a new landing for the same address doesn't keep the old landing's title and icon", () => {
  recordTypedRedirectVisit("", { url: GMAIL, targetUrl: INBOX, title: "Inbox", favicon: GMAIL_ICON, at: 1 });
  recordTypedRedirectVisit("", { url: GMAIL, targetUrl: "https://accounts.google.com/", title: "", favicon: null, at: 2 });
  assert.deepEqual(rows(), [[GMAIL, "https://accounts.google.com/", "", null]]);
});

test("a newer document version is left alone, and a write stays under the hosts' limit", () => {
  const newer = JSON.stringify({ version: 2, profiles: { "": [{ url: GMAIL, targetUrl: INBOX }] } });
  saveDocument(TYPED_REDIRECTS_DOCUMENT, newer);
  resetTypedRedirectsForTests();
  assert.deepEqual(rows(), []);
  assert.equal(readTypedRedirects(newer).writable, false);
  assert.equal(recordTypedRedirectVisit("", { url: "https://fb.com/", targetUrl: "https://www.facebook.com/", title: "", favicon: null, at: 1 }), false);
  assert.equal(readDocument(TYPED_REDIRECTS_DOCUMENT), newer);
  const big = new Map();
  for (let p = 0; p < 4; p++) big.set(`P${p}`, Array.from({ length: 100 }, (_, n) => ({ url: `https://s${n}.test/`, targetUrl: `https://land.test/${"x".repeat(4000)}`, title: "", favicon: null, visits: 1, lastVisit: p * 1000 + n })));
  const limit = 1024 * 1024;
  assert.ok(utf8Bytes(serializeTypedRedirects(big)) > limit);
  const written = writableTypedRedirects(big, limit);
  assert.ok(utf8Bytes(written) <= limit);
  assert.ok(parseTypedRedirects(written).get("P3").length > 0, "the newest rows are the ones kept");
});

test("only a well-formed http(s) address counts", () => {
  for (const bad of ["https://has space.test/", "https://user@site.test/", "https://", "https://a.test\n/", "javascript:alert(1)", "file:///etc/hosts", "https://a<b>.test/"]) assert.equal(isHttpUrl(bad), false, bad);
  for (const good of ["https://gmail.com/", "http://mail.localhost:18777/x", "https://[::1]:8080/", "https://bücher.de/"]) assert.equal(isHttpUrl(good), true, good);
  assert.equal(utf8Bytes("\ud83d\ude00"), 4);
  assert.equal(utf8Bytes("\ud83dA"), 4);
});

test("an IDN typed address that lands on its own punycode form is not a redirect", () => {
  typedLoad("t1", "https://bücher.de", { at: 1_000 });
  commit("t1", "https://xn--bcher-kva.de/", 1_100);
  assert.deepEqual(rows(), []);
});

test("Back, Forward or Reload during the typed load ends its watch, and a same-document typed load starts none", () => {
  typedLoad("hn", "https://gmail.com", { shownBefore: "https://news.ycombinator.com/", at: 1_000 });
  dropTypedLoad("hn");
  commit("hn", "https://previous.example/", 1_200);
  assert.deepEqual(rows(), []);
  typedLoad("hn", "https://news.ycombinator.com/#comments", { shownBefore: "https://news.ycombinator.com/", at: 2_000 });
  assert.equal(typedRedirectWatchSize(), 0);
});

test("a search template with the terms in the host doesn't turn the feature off", () => {
  useBrowser.setState((st) => ({ settings: { ...st.settings, customSearchEngines: [{ id: "c2", name: "Sub", keyword: "sub", url: "https://%s.example.com/" }] } }));
  typedLoad("t1", "https://gmail.com", { at: 1_000 });
  assert.equal(typedRedirectWatchSize(), 1);
});

test("an oversized document is never written over", () => {
  const huge = JSON.stringify({ version: 2, profiles: {}, pad: "x".repeat(16 * 1024 * 1024) });
  assert.equal(readTypedRedirects(huge).writable, false);
});
