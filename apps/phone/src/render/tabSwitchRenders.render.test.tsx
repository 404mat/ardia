import { act } from "react-test-renderer";
import { Surfaces } from "../App";
import { DesignProvider, tabsMotion } from "../components/ui";
import type { Design } from "../lib/design";
import { neighbourAt } from "../lib/pagerPhysics";
import { pages } from "../platform/pages";
import * as system from "../platform/system";
import * as perf from "../state/app/interactionPerf";
import { pageStateChanged, swipeOrder, switchToNeighbour, useBrowse } from "../state/browse/store";
import type { PageState } from "../state/pages/store";
import { dismissSearch } from "../state/search/store";
import { setPreference } from "../state/settings/store";
import { currentTabs } from "../state/tabs/store";
import { renderSurface, unmount, withTabs } from "../../test/render/harness";

const DESIGNS: Design[] = ["redesigned", "original"];
const FRAME_MS = 16;
const SLIDE_FRAMES = Math.ceil(tabsMotion.deckStandby / FRAME_MS) - 1;

let renders: { component: string; frame: number }[] = [];
let frame = -1;

beforeEach(() => {
  jest.useFakeTimers();
  withTabs(9);
  dismissSearch();
  setPreference("tabSwipeHintShown", true);
  useBrowse.setState({ surface: "browsing", sheet: null, deckEntrance: null, frozenOrder: null, opening: null, leaving: null });
  jest.spyOn(perf, "countRender").mockImplementation((component: string) => {
    renders.push({ component, frame });
  });
  jest.spyOn(system, "prefetchImage").mockImplementation(async () => true);
  jest.spyOn(pages, "close").mockImplementation(async () => undefined);
});

afterEach(() => {
  act(() => jest.runOnlyPendingTimers());
  jest.useRealTimers();
  jest.restoreAllMocks();
});

const count = (component: string, before = Infinity) => renders.filter((render) => render.component === component && render.frame < before).length;

const loaded = (url: string, title: string) => ({ url, title, isLive: true, isLoading: false, progress: 1, failure: null, canGoBack: false, canGoForward: false }) as unknown as PageState;

function switchOnce(design: Design) {
  const root = renderSurface(
    <DesignProvider design={design}>
      <Surfaces />
    </DesignProvider>,
    { flushTimers: false },
  );
  act(() => jest.advanceTimersByTime(tabsMotion.deckStandby + 50));
  const from = currentTabs().selectedId!;
  const to = neighbourAt(swipeOrder(), from, -1) ?? neighbourAt(swipeOrder(), from, 1)!;
  renders = [];
  frame = -1;
  act(() => switchToNeighbour(to, true));
  act(() => pageStateChanged(to, loaded(`https://arrived.example/${to}`, "Arrived")));
  for (frame = 0; frame < 56; frame++) act(() => jest.advanceTimersByTime(FRAME_MS));
  return root;
}

for (const design of DESIGNS) {
  test(`in the ${design} design, a tab switch renders the page once for the arriving tab and once for its new title, and the hidden deck not at all while the page slides`, () => {
    const root = switchOnce(design);
    expect(count("BrowsingScreen")).toBeLessThanOrEqual(3);
    expect(count("TabDeck", SLIDE_FRAMES)).toBe(0);
    expect(count("DeckCard", SLIDE_FRAMES)).toBe(0);
    unmount(root);
  });

  test(`in the ${design} design, the hidden deck catches up with a tab switch in at most two renders, once the page is quiet`, () => {
    const root = switchOnce(design);
    expect(count("TabDeck")).toBeLessThanOrEqual(2);
    expect(count("DeckCard")).toBeLessThanOrEqual(2);
    unmount(root);
  });
}
