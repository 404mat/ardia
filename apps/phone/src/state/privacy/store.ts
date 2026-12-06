import { Platform } from "react-native";
import { pages } from "../../platform/pages";
import { showStartAfterClearing } from "../browse/store";
import { history } from "../history/store";
import { forgetHiddenHistory } from "../library/store";
import { useMedia } from "../media/store";
import { currentPreferences, setPreference } from "../settings/store";
import { readPreferences, writePreference } from "../store/browserDatabase";
import { browserDatabase } from "../store/database";
import { listenToPages } from "../pages/store";
import { forgetEveryTab } from "../tabs/store";
import { countUsage } from "../telemetry/telemetry";
import { exitClear, leavingSignal, mediaKeepsPageAlive } from "./exitClear";
import { backFromPage, leftForPage } from "./pageTrips";

export const EXIT_CLEAR_SESSION_KEY = "privacy.clearDataOnExitPending";

let marked: boolean | null = null;

const sessionMarked = () => (marked ??= readPreferences(browserDatabase())[EXIT_CLEAR_SESSION_KEY] === "true");

function markSession(next: boolean) {
  writePreference(browserDatabase(), EXIT_CLEAR_SESSION_KEY, next ? "true" : null);
  marked = next;
}

function mediaStaysOn() {
  const { keepsPlaying, autoPictureInPicture } = currentPreferences();
  return mediaKeepsPageAlive(Object.values(useMedia.getState().shelf), keepsPlaying, autoPictureInPicture);
}

const clearer = exitClear({
  enabled: () => currentPreferences().clearsDataOnExit,
  sessionMarked,
  markSession,
  mustWait: () => leftForPage() || mediaStaysOn(),
  clearTabsAndHistory: () => {
    forgetEveryTab();
    history().clear(null);
    forgetHiddenHistory(null);
    showStartAfterClearing();
  },
  clearWebsiteData: async () => {
    await pages.forgetNightShadeVerdicts(null);
    await pages.clearWebsiteData(["cache", "cookiesAndSiteData"], null);
  },
  cleared: (moment) => countUsage(moment === "launch" ? "data_cleared_at_launch" : "data_cleared_on_leaving"),
});

export const clearDataLeftFromLastSession = () => void clearer.launched();

export function exitClearBecameActive() {
  backFromPage();
  clearer.becameActive();
}

const SIGNAL = leavingSignal(Platform.OS);

export function clearDataOnLeaving() {
  if (SIGNAL === "appState") void clearer.left();
}

export function listenForLeaving() {
  if (SIGNAL !== "hostHidden") return;
  listenToPages((event) => {
    if (event.name === "pages.hostHidden") void clearer.left();
  });
}

export function setClearsDataOnExit(on: boolean) {
  setPreference("clearsDataOnExit", on);
  if (on) clearer.turnedOn();
  else clearer.turnedOff();
}
