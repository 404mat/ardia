import { AccessibilityInfo, Platform } from "react-native";
import { getAnimatedStyle } from "react-native-reanimated";
import { act, type ReactTestInstance } from "react-test-renderer";
import { DownloadIndicator } from "../components/browsing/DownloadIndicator";
import { downloadAccent, downloadBars, downloadIndicatorLayout, downloadOutcomeInk } from "../components/browsing/downloadIndicatorTokens";
import { DEFAULT_PROFILE_COLOR, PROFILE_PRESETS, ProfileLookContext, spaceAccentFor } from "../components/ui";
import { presetLook } from "../lib/profileLook";
import { LibraryView } from "../components/library/LibraryView";
import { ToastHost } from "../components/toasts/ToastHost";
import { downloads } from "../platform/downloads";
import { pages } from "../platform/pages";
import * as browse from "../state/browse/store";
import { useDownloadOutcomes } from "../state/downloads/outcomes";
import { forgetRunningDownloads, useRunningDownloads } from "../state/downloads/running";
import { DOWNLOAD_CHECK_MS, DOWNLOAD_HIT_TARGET, DOWNLOAD_INDICATOR_DELAY_MS, KEPT_FAILED_DOWNLOADS } from "../state/downloads/runningRules";
import * as library from "../state/library/store";
import { closeLibrary, openLibraryFromDeck, useLibrary } from "../state/library/store";
import { startPageUi } from "../state/page/actions";
import { cancelDownload, forgetPageDownloads, retryDownload } from "../state/page/pageDownloads";
import { closePrivateTabs, openNewTab, useTabs } from "../state/tabs/store";
import { useToasts } from "../state/toasts/store";
import { renderSurface, textOf, unmount, withTabs } from "../../test/render/harness";

const telemetry = require("../state/telemetry/telemetry") as typeof import("../state/telemetry/telemetry");

const mockMotion = { reduced: false };

jest.mock("../state/app/systemLook", () => ({ ...jest.requireActual("../state/app/systemLook"), useReduceMotion: () => mockMotion.reduced }));

type Listener = (event: { name: string; [key: string]: unknown }) => void;
type Root = ReturnType<typeof renderSurface>;

const pageListeners: Listener[] = [];
const downloadListeners: Listener[] = [];

jest.spyOn(pages, "addListener").mockImplementation((listener: unknown) => {
  pageListeners.push(listener as Listener);
  return { remove: () => undefined } as never;
});
jest.spyOn(pages, "close").mockImplementation(async () => undefined as never);
jest.spyOn(pages, "endPrivateSession").mockImplementation(async () => undefined);
jest.spyOn(downloads, "addListener").mockImplementation((listener: unknown) => {
  downloadListeners.push(listener as Listener);
  return { remove: () => undefined } as never;
});

let cancel: jest.SpyInstance;
let retried: jest.SpyInstance;
let announced: jest.SpyInstance;
let toastsShown: jest.Mock;
let stopWatchingToasts: () => void;

beforeEach(() => {
  jest.useFakeTimers();
  mockMotion.reduced = false;
  withTabs(1);
  browse.startBrowser();
  startPageUi();
  forgetPageDownloads();
  forgetRunningDownloads();
  useToasts.setState({ toast: null });
  useLibrary.setState({ open: false, section: "history", alone: false, path: [], files: [], filesLoaded: true });
  jest.spyOn(library, "loadDownloads").mockImplementation(async () => undefined);
  jest.spyOn(downloads, "active").mockImplementation(async () => []);
  jest.spyOn(telemetry, "countUsage").mockImplementation(() => undefined).mockClear();
  cancel = jest.spyOn(downloads, "cancel").mockImplementation(() => Promise.resolve());
  cancel.mockClear();
  retried = jest.spyOn(pages, "download").mockImplementation(() => Promise.resolve());
  retried.mockClear();
  announced = jest.spyOn(AccessibilityInfo, "announceForAccessibility").mockImplementation(() => undefined);
  announced.mockClear();
  jest.spyOn(downloads, "installsPackages").mockImplementation(() => false);
  toastsShown = jest.fn();
  stopWatchingToasts = useToasts.subscribe((state) => state.toast && toastsShown(state.toast.title));
});

afterEach(() => {
  stopWatchingToasts();
  act(() => closeLibrary());
  act(() => forgetPageDownloads());
  act(() => forgetRunningDownloads());
  act(() => useTabs.setState({ incognito: false }));
  act(() => jest.runOnlyPendingTimers());
  jest.useRealTimers();
});

const page = (fields: Record<string, unknown>) =>
  act(() => pageListeners.forEach((listener) => listener({ name: "page.download", pageId: "t0", downloadId: "17", url: "https://files.example/otter.pdf", fileName: "otter.pdf", mimeType: "application/pdf", contentLength: 1_234_567, isPrivate: false, ...fields })));
const progress = (rows: { id: string; fraction: number | null; total?: number | null }[]) =>
  act(() => downloadListeners.forEach((listener) => listener({ name: "downloads.progress", downloads: rows.map(({ id, fraction, total = 1000 }) => ({ id, fileName: `${id}.pdf`, bytes: Math.round((fraction ?? 0) * (total ?? 0)), total, fraction, isQueued: false })) })));
const finished = (fields: Record<string, unknown>) => act(() => downloadListeners.forEach((listener) => listener({ name: "downloads.finished", id: "17", fileName: "otter.pdf", uri: "content://downloads/17", failure: null, ...fields })));
const notice = (name: string, id: string) => act(() => downloadListeners.forEach((listener) => listener({ name, id })));
const wait = (ms: number) => act(() => jest.advanceTimersByTime(ms));
const settle = () =>
  act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
const counted = () => (telemetry.countUsage as unknown as jest.Mock).mock.calls.map(([field]) => field as string);
const OUTCOME_COUNTS = /^downloads_(saved|failed|refused)$/;
const counts = () => counted().filter((field) => /download/.test(field) && !OUTCOME_COUNTS.test(field));
const outcomeCounts = () => counted().filter((field) => OUTCOME_COUNTS.test(field));

const slot = () => renderSurface(<DownloadIndicator testID="slot" />);
const lookOf = (key: string) => presetLook(PROFILE_PRESETS.find((preset) => preset.key === key)!);
const accentOf = (key: string) => {
  const space = spaceAccentFor(lookOf(key), false);
  return downloadAccent({ fill: space.spaceAccent, ink: space.spaceAccentInk, on: space.onSpaceAccent }, downloadBars.light);
};
const slotOf = (root: Root) => root.root.findAll((node: ReactTestInstance) => node.props.testID === "slot" && typeof node.type === "string");
const pressSlot = (root: Root) => act(() => root.root.findAll((node) => node.props.testID === "slot" && typeof node.props.onPress === "function")[0]!.props.onPress());
const has = (root: Root, testID: string) => root.root.findAll((node: ReactTestInstance) => node.props.testID === testID && typeof node.type === "string").length > 0;

test("nothing pops up for a download: not when it starts, finishes, fails or is refused", () => {
  const host = renderSurface(<ToastHost />);
  page({});
  wait(DOWNLOAD_INDICATOR_DELAY_MS);
  progress([{ id: "17", fraction: 0.5 }]);
  finished({});
  page({ downloadId: "18", fileName: "b.zip" });
  finished({ id: "18", fileName: "b.zip", failure: "server", uri: null });
  page({ downloadId: null, fileName: "seal.zip", failure: "unsupported" });
  for (let index = 0; index < 3; index++) finished({ id: `p${index}`, fileName: `private-${index}.zip`, failure: "privateSessionEnded", uri: null });
  wait(1000);
  expect(toastsShown).not.toHaveBeenCalled();
  expect(useToasts.getState().toast).toBeNull();
  unmount(host);
});

test("the ring's arc and the check take the space's accent, and the warning stays amber", () => {
  const root = renderSurface(
    <ProfileLookContext.Provider value={lookOf("blue")}>
      <DownloadIndicator testID="slot" />
    </ProfileLookContext.Provider>,
  );
  const blue = accentOf("blue");
  page({});
  wait(DOWNLOAD_INDICATOR_DELAY_MS);
  expect(root.root.findAll((node) => node.props.testID === "downloadRingArc")[0]!.props.stroke).toBe(blue.arc);
  finished({});
  const tick = root.root.findAll((node) => node.props.testID === "downloadCheckFill")[0]!;
  expect(tick.props.fill).toBe(blue.checkFill);
  expect(blue.checkFill).not.toBe(accentOf("green").checkFill);
  wait(DOWNLOAD_CHECK_MS);
  page({ downloadId: null, failure: "server" });
  expect(root.root.findAll((node) => node.props.testID === "downloadWarningFill")[0]!.props.fill).toBe(downloadOutcomeInk.warning.light.fill);
  unmount(root);
});

test("the last download to finish turns the ring into a check that fades about 1.5 s later, and says so once", () => {
  const root = slot();
  page({});
  wait(DOWNLOAD_INDICATOR_DELAY_MS);
  expect(has(root, "downloadRing")).toBe(true);
  finished({});
  expect(has(root, "downloadRing")).toBe(false);
  expect(has(root, "downloadCheck")).toBe(true);
  expect(slotOf(root)[0]!.props).toMatchObject({ accessibilityRole: "button", accessibilityLabel: "Download finished", accessibilityLiveRegion: "polite" });
  expect(root.root.findAll((node) => node.props.testID === "downloadCheckFill")[0]!.props.fill).toBe(accentOf(DEFAULT_PROFILE_COLOR).checkFill);
  expect(root.root.findAll((node) => node.props.testID === "downloadCheckFill")[0]!.props.r).toBeLessThanOrEqual(downloadIndicatorLayout.bar.ring / 2 - downloadIndicatorLayout.glyphInset);
  wait(DOWNLOAD_CHECK_MS - 1);
  expect(has(root, "downloadCheck")).toBe(true);
  wait(1);
  expect(slotOf(root)).toHaveLength(0);
  expect(announced.mock.calls).toEqual(Platform.OS === "ios" ? [["Download finished"]] : []);
  unmount(root);
});

test("with several running, only the last one's finish shows the check", () => {
  const root = slot();
  page({});
  page({ downloadId: "18", fileName: "b.zip", url: "https://files.example/b.zip" });
  wait(DOWNLOAD_INDICATOR_DELAY_MS);
  finished({});
  expect(has(root, "downloadCheck")).toBe(false);
  expect(slotOf(root)[0]!.props.accessibilityLabel).toBe("Downloads, 1 in progress, 0%");
  finished({ id: "18", fileName: "b.zip" });
  expect(has(root, "downloadCheck")).toBe(true);
  unmount(root);
});

test("a failure while another download runs keeps the ring's progress, then the warning takes the slot and stays", () => {
  const root = slot();
  page({});
  page({ downloadId: "18", fileName: "b.zip", url: "https://files.example/b.zip", contentLength: 1000 });
  wait(DOWNLOAD_INDICATOR_DELAY_MS);
  progress([
    { id: "17", fraction: 0.2 },
    { id: "18", fraction: 0.6 },
  ]);
  finished({ failure: "server", uri: null });
  progress([{ id: "18", fraction: 0.6 }]);
  expect(has(root, "downloadRing")).toBe(true);
  expect(slotOf(root)[0]!.props.accessibilityLabel).toBe("Downloads, 1 in progress, 60%");
  expect(announced).not.toHaveBeenCalled();
  finished({ id: "18", fileName: "b.zip" });
  expect(has(root, "downloadCheck")).toBe(false);
  expect(has(root, "downloadWarning")).toBe(true);
  expect(slotOf(root)[0]!.props.accessibilityLabel).toBe("1 download failed");
  wait(60_000);
  expect(has(root, "downloadWarning")).toBe(true);
  expect(announced.mock.calls).toEqual(Platform.OS === "ios" ? [["1 download failed"]] : []);
  unmount(root);
});

test("two failures are counted in the label as downloads, and the warning is a rounded square, not the check's circle", () => {
  const root = slot();
  page({});
  finished({ failure: "network", uri: null });
  page({ downloadId: "18", fileName: "b.zip" });
  finished({ id: "18", fileName: "b.zip", failure: "noSpace", uri: null });
  expect(slotOf(root)[0]!.props.accessibilityLabel).toBe("2 downloads failed");
  const fill = root.root.findAll((node) => node.props.testID === "downloadWarningFill")[0]!.props;
  expect(fill.rx).toBeGreaterThan(0);
  expect(fill.fill).toBe(downloadOutcomeInk.warning.light.fill);
  expect(has(root, "downloadCheck")).toBe(false);
  unmount(root);
});

test("tapping the warning opens Downloads alone, clears it, and counts the tap", () => {
  const root = slot();
  page({});
  finished({ failure: "server", uri: null });
  pressSlot(root);
  expect(useLibrary.getState()).toMatchObject({ open: true, section: "downloads", alone: true });
  expect(slotOf(root)).toHaveLength(0);
  expect(counts()).toEqual(["download_warning_opened"]);
  expect(useDownloadOutcomes.getState().failed).toHaveLength(1);
  unmount(root);
});

test("opening Downloads any other way clears the warning too, and a failure while Downloads is open never raises one", () => {
  const root = slot();
  page({});
  finished({ failure: "server", uri: null });
  expect(has(root, "downloadWarning")).toBe(true);
  act(() => openLibraryFromDeck("downloads"));
  expect(slotOf(root)).toHaveLength(0);
  page({ downloadId: "18", fileName: "b.zip" });
  finished({ id: "18", fileName: "b.zip", failure: "server", uri: null });
  expect(slotOf(root)).toHaveLength(0);
  act(() => closeLibrary());
  expect(slotOf(root)).toHaveLength(0);
  expect(counts()).not.toContain("download_warning_opened");
  unmount(root);
});

test("Retry in Downloads downloads the same link again under the file's own name and clears the warning", async () => {
  const root = slot();
  page({});
  wait(DOWNLOAD_INDICATOR_DELAY_MS);
  finished({ failure: "server", uri: null });
  expect(has(root, "downloadWarning")).toBe(true);
  act(() => retryDownload("17"));
  await settle();
  expect(retried).toHaveBeenCalledWith("t0", "https://files.example/otter.pdf", "otter.pdf");
  expect(slotOf(root)).toHaveLength(0);
  expect(useDownloadOutcomes.getState().failed).toEqual([]);
  page({ downloadId: "18", fileName: "otter" });
  expect(useRunningDownloads.getState().running.map((row) => row.fileName)).toEqual(["otter.pdf"]);
  finished({ id: "18", fileName: "otter", failure: "server", uri: null });
  expect(useDownloadOutcomes.getState().failed.map((entry) => entry.fileName)).toEqual(["otter.pdf"]);
  expect(counts()).toEqual(["downloads_retried"]);
  unmount(root);
});

test("Retry in a failed download's Android notification runs the same retry, once, and clears the warning", async () => {
  const root = slot();
  page({});
  finished({ failure: "server", uri: null });
  notice("downloads.retryRequested", "17");
  await settle();
  expect(retried).toHaveBeenCalledWith("t0", "https://files.example/otter.pdf", "otter.pdf");
  expect(slotOf(root)).toHaveLength(0);
  notice("downloads.retryRequested", "17");
  await settle();
  expect(retried).toHaveBeenCalledTimes(1);
  unmount(root);
});

test("a failure retrying can't help, or a private one, offers no Retry and ignores a retry request", async () => {
  page({ downloadId: "18" });
  finished({ id: "18", failure: "noSpace", uri: null });
  page({ downloadId: "19", isPrivate: true });
  finished({ id: "19", failure: "network", uri: null });
  expect(useDownloadOutcomes.getState().failed.map((entry) => [entry.id, entry.reason, entry.retries])).toEqual([
    ["19", "Check your connection and try again.", false],
    ["18", "Your phone is out of space.", false],
  ]);
  notice("downloads.retryRequested", "19");
  await settle();
  expect(retried).not.toHaveBeenCalled();
  expect(useDownloadOutcomes.getState().failed).toHaveLength(2);
});

test("an Incognito failure's warning goes when the private session ends, and nothing about it is counted", () => {
  act(() => void openNewTab({ url: "https://private.example/", origin: "link", isPrivate: true }));
  act(() => useTabs.setState({ incognito: true }));
  expect(useTabs.getState().privates).toHaveLength(1);
  const pageId = useTabs.getState().privates[0]!.id;
  const root = slot();
  page({ pageId, isPrivate: true });
  finished({ failure: "network", uri: null });
  expect(has(root, "downloadWarning")).toBe(true);
  pressSlot(root);
  act(() => closeLibrary());
  page({ pageId, downloadId: "18", fileName: "b.zip", isPrivate: true });
  finished({ id: "18", fileName: "b.zip", failure: "network", uri: null });
  expect(has(root, "downloadWarning")).toBe(true);
  act(() => closePrivateTabs());
  expect(slotOf(root)).toHaveLength(0);
  expect(useDownloadOutcomes.getState().failed).toEqual([]);
  expect(counted().filter((field) => /download/.test(field))).toEqual([]);
  unmount(root);
});

test("a refused download leaves the warning and a failed row naming why", () => {
  const root = slot();
  page({ downloadId: null, fileName: "report.pdf", failure: "unsupported" });
  expect(has(root, "downloadWarning")).toBe(true);
  expect(useDownloadOutcomes.getState().failed[0]).toMatchObject({ fileName: "report.pdf", reason: "Ardia can’t save this kind of link.", retries: false });
  page({ downloadId: null, fileName: "plain.pdf" });
  expect(useDownloadOutcomes.getState().failed[0]).toMatchObject({ fileName: "plain.pdf", reason: null });
  expect(slotOf(root)[0]!.props.accessibilityLabel).toBe("2 downloads failed");
  unmount(root);
});

test("Downloads alone lists a failed file with its reason and Retry, under the running one, and its Remove drops it", async () => {
  const root = renderSurface(<LibraryView />);
  page({ downloadId: "16", fileName: "running.zip", url: "https://files.example/running.zip" });
  page({});
  finished({ failure: "server", uri: null });
  page({ downloadId: "18", fileName: "full.zip" });
  finished({ id: "18", fileName: "full.zip", failure: "noSpace", uri: null });
  act(() => library.openLibrary("downloads", { alone: true }));
  act(() => useLibrary.setState({ files: [{ name: "done.pdf", uri: "file:///downloads/done.pdf", size: 1_200_000, modified: Date.now(), kind: "pdf" }] }));
  const text = textOf(root);
  expect(text).toContain("In progress");
  expect(text).toContain("Failed");
  expect(text).toContain("The site didn’t send the file.");
  expect(text).toContain("Your phone is out of space.");
  expect(text.indexOf("running.zip")).toBeLessThan(text.indexOf("otter.pdf"));
  expect(text.indexOf("otter.pdf")).toBeLessThan(text.indexOf("done.pdf"));
  const retries = root.root.findAll((node) => node.props.testID === "libraryFailedRetry" && typeof node.props.onPress === "function");
  expect(retries.map((node) => node.props.label)).toEqual(["Retry otter.pdf"]);
  const rows = root.root.findAll((node) => typeof node.type === "string" && typeof node.props.accessibilityLabel === "string" && node.props.accessibilityLabel.startsWith("Couldn’t download"));
  expect(rows.map((node) => node.props.accessibilityLabel)).toEqual(["Couldn’t download full.zip, Your phone is out of space.", "Couldn’t download otter.pdf, The site didn’t send the file."]);
  act(() => rows[0]!.props.onAccessibilityAction({ nativeEvent: { actionName: "remove" } }));
  expect(textOf(root)).not.toContain("full.zip");
  act(() => retries[0]!.props.onPress());
  await settle();
  expect(retried).toHaveBeenCalledWith("t0", "https://files.example/otter.pdf", "otter.pdf");
  expect(textOf(root)).not.toContain("Failed");
  unmount(root);
});

test("a link that fails again replaces its older failed row, and downloading it again clears the row", () => {
  page({ downloadId: null, failure: "server" });
  page({ downloadId: null, failure: "server" });
  expect(useDownloadOutcomes.getState().failed).toHaveLength(1);
  page({ downloadId: null, failure: "server", url: "https://files.example/seal.zip", fileName: "seal.zip" });
  expect(useDownloadOutcomes.getState().failed.map((entry) => entry.fileName)).toEqual(["seal.zip", "otter.pdf"]);
  page({ downloadId: "30" });
  expect(useDownloadOutcomes.getState().failed.map((entry) => entry.fileName)).toEqual(["seal.zip"]);
});

test("the failed list keeps only the latest few for the session", () => {
  for (let index = 0; index < KEPT_FAILED_DOWNLOADS + 5; index++) {
    page({ downloadId: `f${index}`, fileName: `f${index}.zip`, url: `https://files.example/f${index}.zip` });
    finished({ id: `f${index}`, fileName: `f${index}.zip`, failure: "server", uri: null });
  }
  const failed = useDownloadOutcomes.getState().failed;
  expect(failed).toHaveLength(KEPT_FAILED_DOWNLOADS);
  expect(failed[0]!.fileName).toBe(`f${KEPT_FAILED_DOWNLOADS + 4}.zip`);
});

test("the slot is one control whose touch area meets the platform's minimum though it is drawn at about 20", () => {
  const root = slot();
  page({});
  wait(DOWNLOAD_INDICATOR_DELAY_MS);
  expect(slotOf(root)).toHaveLength(1);
  finished({ failure: "server", uri: null });
  const warning = slotOf(root)[0]!;
  expect(slotOf(root)).toHaveLength(1);
  const slop = warning.props.hitSlop as { top: number; bottom: number; left: number; right: number };
  const minimum = Platform.OS === "ios" ? DOWNLOAD_HIT_TARGET.ios : DOWNLOAD_HIT_TARGET.android;
  expect(downloadIndicatorLayout.bar.ring + slop.top + slop.bottom).toBeGreaterThanOrEqual(minimum);
  expect(downloadIndicatorLayout.bar.ring + slop.left + slop.right).toBeGreaterThanOrEqual(minimum);
  unmount(root);
});

test("the check grows in briefly with no overshoot, and with Reduce Motion it only fades", () => {
  const root = slot();
  page({});
  finished({});
  const scaleOf = () => (getAnimatedStyle(root.root.findAll((node) => node.props.testID === "downloadCheck" && typeof node.type === "string")[0]!).transform as { scale: number }[])[0]!.scale;
  expect(scaleOf()).toBeLessThan(1);
  wait(400);
  expect(scaleOf()).toBe(1);
  unmount(root);
  mockMotion.reduced = true;
  const still = slot();
  page({ downloadId: "18", fileName: "b.zip" });
  finished({ id: "18", fileName: "b.zip" });
  const check = still.root.findAll((node) => node.props.testID === "downloadCheck" && typeof node.type === "string")[0]!;
  expect((getAnimatedStyle(check).transform as { scale: number }[])[0]!.scale).toBe(1);
  unmount(still);
});

test("cancelling a download stops it, takes it off the ring, counts it, and leaves no warning and no check", async () => {
  const root = slot();
  page({});
  wait(DOWNLOAD_INDICATOR_DELAY_MS);
  act(() => cancelDownload("17"));
  await settle();
  expect(cancel).toHaveBeenCalledWith("17");
  finished({ failure: "network", uri: null });
  expect(slotOf(root)).toHaveLength(0);
  expect(counts()).toEqual(["downloads_cancelled"]);
  unmount(root);
});

test("Cancel in a download's Android notification ends it like the Downloads row: the ring lets it go and nothing follows", () => {
  const root = slot();
  page({});
  wait(DOWNLOAD_INDICATOR_DELAY_MS);
  notice("downloads.cancelled", "17");
  expect(useRunningDownloads.getState().running).toEqual([]);
  finished({ failure: "network", uri: null });
  expect(slotOf(root)).toHaveLength(0);
  unmount(root);
});

test("an event with no id still finds its download by file name, so the ring lets it go", () => {
  page({});
  wait(DOWNLOAD_INDICATOR_DELAY_MS);
  finished({ id: undefined });
  expect(useRunningDownloads.getState().running).toEqual([]);
  expect(useDownloadOutcomes.getState().done).not.toBeNull();
});

test("on Android the first download asks once for notifications, the way an app update does, and never again", async () => {
  const asked = jest.spyOn(downloads, "askForDownloadNotifications").mockImplementation(() => Promise.resolve(true));
  asked.mockClear();
  page({});
  page({ downloadId: "18", fileName: "b.zip" });
  await settle();
  expect(asked).toHaveBeenCalledTimes(Platform.OS === "android" ? 1 : 0);
});

test("saved, failed and refused downloads are counted, never a private tab's", () => {
  finished({ id: "1", fileName: "otter.pdf", uri: "content://downloads/1", isPrivate: false });
  finished({ id: "2", fileName: "otter.pdf", failure: "network", uri: null, isPrivate: false });
  page({ downloadId: null, failure: "unsupported" });
  finished({ id: "3", fileName: "secret.pdf", uri: "content://downloads/2", isPrivate: true });
  finished({ id: "4", fileName: "secret.pdf", failure: "network", uri: null });
  page({ downloadId: null, failure: "unsupported", isPrivate: true });
  page({ downloadId: "5", fileName: "tracked.pdf", isPrivate: true });
  finished({ id: "5", fileName: "tracked.pdf", uri: "content://downloads/5" });
  expect(outcomeCounts()).toEqual(["downloads_saved", "downloads_failed", "downloads_refused"]);
});
