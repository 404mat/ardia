import { act } from "react-test-renderer";
import type { PageMediaEvent } from "@ardia/phone-native";
import { MiniPlayer } from "../components/media/MiniPlayer";
import { pages } from "../platform/pages";
import { useBrowse, type Surface } from "../state/browse/store";
import { takeMediaEvent, useMedia } from "../state/media/store";
import { selectTabById, useTabs } from "../state/tabs/store";
import { renderSurface, unmount, withTabs } from "../../test/render/harness";

const playing = (pageId: string): PageMediaEvent => ({
  name: "pages.media",
  pageId,
  state: "playing",
  isPrivate: false,
  hasVideo: true,
  title: "Silent clip",
  artist: "",
  artworkUrl: null,
  duration: 60,
  position: 1,
  rate: 1,
  at: 1_000,
  startedAt: 500,
  canPrevious: false,
  canNext: false,
  canPictureInPicture: true,
  inPictureInPicture: false,
});

const card = (root: ReturnType<typeof renderSurface>) => root.root.findAll((node) => typeof node.type === "string" && node.props.testID === "miniPlayer")[0];

const touchable = (root: ReturnType<typeof renderSurface>) => card(root)?.props.pointerEvents === "box-none";

let offersMedia: jest.SpyInstance;

beforeEach(() => {
  jest.useFakeTimers();
  offersMedia = jest.spyOn(pages, "reportsMedia").mockImplementation(() => true);
  useMedia.setState({ shelf: {}, pending: {}, dismissed: {}, counted: {} });
  withTabs(2);
});

afterEach(() => {
  act(() => jest.runOnlyPendingTimers());
  offersMedia.mockRestore();
  jest.useRealTimers();
});

describe("the mini player and the video's own tab", () => {
  for (const surface of ["browsing", "deck", "start"] as Surface[]) {
    test(`on the ${surface} surface it stays away while the video's tab is the selected one, and comes up once another tab is`, () => {
      const videoTab = useTabs.getState().selectedId!;
      const otherTab = useTabs.getState().open.find((tab) => tab.id !== videoTab)!.id;
      useBrowse.setState({ surface, sheet: null });
      act(() => takeMediaEvent(playing(videoTab)));
      const root = renderSurface(<MiniPlayer />);
      expect(touchable(root)).toBe(false);
      expect(useMedia.getState().counted).toEqual({});
      act(() => selectTabById(otherTab));
      act(() => jest.runOnlyPendingTimers());
      expect(touchable(root)).toBe(true);
      expect(useMedia.getState().counted).toEqual({ [videoTab]: 500 });
      unmount(root);
    });
  }
});
