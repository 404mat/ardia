import assert from "node:assert/strict";
import { test } from "node:test";
const { useBrowser } = await import("../browser/store.ts");
const { webviews, webviewRef } = await import("../../platform/webviews.ts");
const media = await import("./media.ts");
const artwork = await import("./artwork.ts");
const { notePageCommit } = await import("../engines/pageDocuments.ts");

const S = () => useBrowser.getState();
const ART = "https://cdn.example/cover.png";
const report = (overrides = {}) => ({
  title: "Song", artist: "Band", album: "", artwork: ART, playbackState: "playing", position: 1, duration: 200,
  playbackRate: 1, timestamp: Date.now(), hasVideo: false, actions: ["play", "pause"], controllable: true, ...overrides,
});
const flush = () => new Promise((resolve) => setImmediate(resolve));

function playingTab(url = "https://music.example/album") {
  S().hydrate({});
  const w = S().createWindow({ url: "https://front.example/" });
  const tab = S().newTab(w, { url, background: true });
  const calls = [];
  const pending = [];
  const handle = {
    fetchMediaArtwork: (src, pixels) => {
      calls.push([src, pixels]);
      return new Promise((resolve) => pending.push(resolve));
    },
    downloadImage: () => {
      throw new Error("artwork must not use the generic image download");
    },
  };
  const bind = webviewRef(tab);
  bind(handle);
  media.setNowPlaying(tab, report());
  return { tab, calls, pending, bind, handle };
}

test("a fetched artwork is cached for the tab's document and media artwork", async () => {
  const { tab, calls, pending } = playingTab();
  artwork.requestArtwork(tab, ART);
  artwork.requestArtwork(tab, ART);
  assert.deepEqual(calls, [[ART, 256]]);
  pending[0]({ uri: "data:image/png;base64,AAAA", width: 1, height: 1 });
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), "data:image/png;base64,AAAA");
  artwork.requestArtwork(tab, ART);
  assert.equal(calls.length, 1);
});

test("a completion that arrives after the tab navigated is dropped", async () => {
  const { tab, pending } = playingTab();
  artwork.requestArtwork(tab, ART);
  S().updateTab(tab, { url: "https://music.example/other" });
  pending[0]({ uri: "data:image/png;base64,LATE", width: 1, height: 1 });
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), null);
});

test("a same-document fragment change keeps the request", async () => {
  const { tab, pending } = playingTab();
  artwork.requestArtwork(tab, ART);
  S().updateTab(tab, { url: "https://music.example/album#track-2" });
  pending[0]({ uri: "data:image/png;base64,KEEP", width: 1, height: 1 });
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), "data:image/png;base64,KEEP");
});

test("a completion that arrives after the tab's view was rebound is dropped", async () => {
  const { tab, pending, bind, handle } = playingTab();
  artwork.requestArtwork(tab, ART);
  bind(null);
  webviewRef(tab)({ ...handle });
  pending[0]({ uri: "data:image/png;base64,LATE", width: 1, height: 1 });
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), null);
});

test("a completion that arrives after the media artwork changed is dropped", async () => {
  const { tab, pending } = playingTab();
  artwork.requestArtwork(tab, ART);
  media.setNowPlaying(tab, report({ artwork: "https://cdn.example/next.png" }));
  pending[0]({ uri: "data:image/png;base64,LATE", width: 1, height: 1 });
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), null);
});

test("navigating away forgets the old document's cached artwork", async () => {
  const { tab, pending, calls } = playingTab();
  artwork.requestArtwork(tab, ART);
  pending[0]({ uri: "data:image/png;base64,AAAA", width: 1, height: 1 });
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), "data:image/png;base64,AAAA");
  S().updateTab(tab, { url: "https://music.example/other" });
  assert.equal(artwork.artworkFor(tab, ART), null);
  artwork.requestArtwork(tab, ART);
  assert.equal(calls.length, 2);
});

test("a same-URL reload drops the cached artwork and fetches it for the new document", async () => {
  const { tab, pending, calls } = playingTab();
  notePageCommit(tab, 1000);
  artwork.requestArtwork(tab, ART);
  pending[0]({ uri: "data:image/png;base64,OLD", width: 1, height: 1 });
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), "data:image/png;base64,OLD");
  notePageCommit(tab, 2000);
  assert.equal(artwork.artworkFor(tab, ART), null);
  artwork.requestArtwork(tab, ART);
  assert.equal(calls.length, 2);
  pending[1]({ uri: "data:image/png;base64,NEW", width: 1, height: 1 });
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), "data:image/png;base64,NEW");
});

test("a failure cached before a same-URL reload is not reused", async () => {
  const { tab, pending, calls } = playingTab();
  notePageCommit(tab, 1000);
  artwork.requestArtwork(tab, ART);
  pending[0](null);
  await flush();
  artwork.requestArtwork(tab, ART);
  assert.equal(calls.length, 1);
  notePageCommit(tab, 2000);
  artwork.requestArtwork(tab, ART);
  assert.equal(calls.length, 2);
});

test("a completion that arrives after a same-URL reload is dropped", async () => {
  const { tab, pending } = playingTab();
  notePageCommit(tab, 1000);
  artwork.requestArtwork(tab, ART);
  notePageCommit(tab, 2000);
  pending[0]({ uri: "data:image/png;base64,LATE", width: 1, height: 1 });
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), null);
});

test("rebinding the view retries a request the old view never answered", async () => {
  const { tab, calls, pending, bind } = playingTab();
  artwork.requestArtwork(tab, ART);
  bind(null);
  const fresh = [];
  const answers = [];
  webviewRef(tab)({
    fetchMediaArtwork: (src, pixels) => {
      fresh.push([src, pixels]);
      return new Promise((resolve) => answers.push(resolve));
    },
  });
  artwork.requestArtwork(tab, ART);
  assert.deepEqual(fresh, [[ART, 256]]);
  pending[0]({ uri: "data:image/png;base64,OLD", width: 1, height: 1 });
  answers[0]({ uri: "data:image/png;base64,NEW", width: 1, height: 1 });
  await flush();
  assert.equal(calls.length, 1);
  assert.equal(artwork.artworkFor(tab, ART), "data:image/png;base64,NEW");
});

test("a failure from the old view is retried on the rebound view, a success is kept", async () => {
  const { tab, pending, bind, handle } = playingTab();
  artwork.requestArtwork(tab, ART);
  pending[0](null);
  await flush();
  bind(null);
  let asked = 0;
  webviewRef(tab)({ ...handle, fetchMediaArtwork: () => ((asked += 1), Promise.resolve({ uri: "data:image/png;base64,NEW", width: 1, height: 1 })) });
  artwork.requestArtwork(tab, ART);
  await flush();
  await flush();
  assert.equal(asked, 1);
  assert.equal(artwork.artworkFor(tab, ART), "data:image/png;base64,NEW");
  const rebound = webviewRef(tab);
  rebound({ ...handle, fetchMediaArtwork: () => ((asked += 1), Promise.resolve(null)) });
  artwork.requestArtwork(tab, ART);
  assert.equal(asked, 1);
  assert.equal(artwork.artworkFor(tab, ART), "data:image/png;base64,NEW");
});

test("a request that times out settles once and a late answer is ignored", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { tab, pending, calls } = playingTab();
  artwork.requestArtwork(tab, ART);
  t.mock.timers.tick(artwork.ARTWORK_TIMEOUT_MS + 1);
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), null);
  pending[0]({ uri: "data:image/png;base64,LATE", width: 1, height: 1 });
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), null);
  artwork.requestArtwork(tab, ART);
  assert.equal(calls.length, 2);
});

test("a failed fetch caches no image and never falls back to the generic download", async () => {
  const { tab, handle } = playingTab();
  handle.fetchMediaArtwork = () => Promise.reject(new Error("refused"));
  artwork.requestArtwork(tab, ART);
  await flush();
  await flush();
  assert.equal(artwork.artworkFor(tab, ART), null);
});

test("a tab without the media artwork path asks for nothing", () => {
  S().hydrate({});
  const w = S().createWindow({ url: "https://front.example/" });
  const tab = S().newTab(w, { url: "https://music.example/", background: true });
  let asked = false;
  webviews.set(tab, { downloadImage: () => ((asked = true), Promise.resolve(null)) });
  media.setNowPlaying(tab, report());
  artwork.requestArtwork(tab, ART);
  assert.equal(asked, false);
});
