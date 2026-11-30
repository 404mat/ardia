import { act } from "react-test-renderer";
import { pages } from "../platform/pages";
import * as browse from "../state/browse/store";
import { currentTabs, useTabs } from "../state/tabs/store";
import { withTabs } from "../../test/render/harness";

beforeEach(() => {
  jest.useFakeTimers();
  withTabs(3);
  jest.spyOn(pages, "close").mockImplementation(async () => undefined as never);
  browse.useBrowse.setState({ surface: "browsing", sheet: null, deckEntrance: null, frozenOrder: null, opening: null });
});

afterEach(() => {
  act(() => jest.runOnlyPendingTimers());
  jest.useRealTimers();
  jest.restoreAllMocks();
});

const selectedLastActive = () => {
  const data = currentTabs();
  return data.open.find((tab) => tab.id === data.selectedId)!.lastActive;
};

test("coming back leaves the tabs alone for the first frames, then marks the shown tab active", () => {
  act(() => browse.appWillResignActive());
  const leftAt = selectedLastActive();
  const openBefore = useTabs.getState().open;
  jest.setSystemTime(Date.now() + 60_000);
  act(() => browse.appBecameActive());
  act(() => jest.advanceTimersByTime(100));
  expect(useTabs.getState().open).toBe(openBefore);
  act(() => jest.advanceTimersByTime(2_000));
  expect(selectedLastActive()).toBeGreaterThan(leftAt);
});

test("leaving again before the bookkeeping runs cancels it", () => {
  act(() => browse.appWillResignActive());
  act(() => browse.appBecameActive());
  act(() => browse.appWillResignActive());
  const openAfterLeaving = useTabs.getState().open;
  act(() => jest.advanceTimersByTime(2_000));
  expect(useTabs.getState().open).toBe(openAfterLeaving);
});
