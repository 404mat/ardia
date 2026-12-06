import type { PlayingMedia } from "../media/nowPlaying.ts";
import type { Request, RequestAnswer } from "../page/pagePrompts.ts";

export type ExitClearMoment = "leaving" | "launch";

export type LeavingSignal = "appState" | "hostHidden";

export const leavingSignal = (platform: string): LeavingSignal => (platform === "android" ? "hostHidden" : "appState");

export type ExitClearSteps = {
  enabled: () => boolean;
  sessionMarked: () => boolean;
  markSession: (marked: boolean) => void;
  mustWait: () => boolean;
  clearTabsAndHistory: () => boolean;
  clearWebsiteData: () => Promise<void>;
  cleared: (moment: ExitClearMoment) => void;
};

export type ExitClear = {
  launched: () => Promise<boolean> | null;
  becameActive: () => void;
  left: () => Promise<boolean>;
  turnedOn: () => void;
  turnedOff: () => void;
};

export function exitClear(steps: ExitClearSteps): ExitClear {
  let sessions = 0;
  let launching: Promise<boolean> | null = null;

  function forgetTabsAndHistory() {
    try {
      return steps.clearTabsAndHistory();
    } catch {
      return false;
    }
  }

  async function clear(moment: ExitClearMoment): Promise<boolean> {
    const session = sessions;
    const tabsGone = forgetTabsAndHistory();
    try {
      await steps.clearWebsiteData();
    } catch {
      return false;
    }
    if (!tabsGone) return false;
    steps.cleared(moment);
    if (moment === "leaving" && session === sessions) steps.markSession(false);
    return true;
  }

  const markIfUnmarked = () => {
    if (!steps.sessionMarked()) steps.markSession(true);
  };

  return {
    launched() {
      if (!steps.enabled()) return null;
      if (!steps.sessionMarked()) {
        steps.markSession(true);
        return null;
      }
      const clearing = clear("launch").finally(() => {
        if (launching === clearing) launching = null;
      });
      launching = clearing;
      return clearing;
    },
    becameActive() {
      sessions += 1;
      if (steps.enabled()) markIfUnmarked();
    },
    async left() {
      if (!steps.enabled() || launching || steps.mustWait()) return false;
      return clear("leaving");
    },
    turnedOn: markIfUnmarked,
    turnedOff() {
      if (steps.sessionMarked()) steps.markSession(false);
    },
  };
}

export const LAUNCH_CLEAR_LONGEST_MS = 15_000;

export type LaunchClearOutcome = "cleared" | "failed" | "timedOut";

export function settledOrLongest(clearing: Promise<boolean>, wait: (ms: number) => Promise<void>): Promise<LaunchClearOutcome> {
  return Promise.race([
    clearing.then(
      (cleared): LaunchClearOutcome => (cleared ? "cleared" : "failed"),
      (): LaunchClearOutcome => "failed",
    ),
    wait(LAUNCH_CLEAR_LONGEST_MS).then((): LaunchClearOutcome => "timedOut"),
  ]);
}

export type MediaOnLeaving = Pick<PlayingMedia, "state" | "hasVideo" | "canPictureInPicture" | "inPictureInPicture"> & { fullscreen: boolean };

export type MediaSettingsOnLeaving = { keepsPlaying: boolean; autoPictureInPicture: boolean };

const floatsOnLeaving = (media: MediaOnLeaving, settings: MediaSettingsOnLeaving) => settings.autoPictureInPicture && media.hasVideo && media.fullscreen && media.canPictureInPicture;

export function mediaKeepsPageAlive(media: readonly MediaOnLeaving[], settings: MediaSettingsOnLeaving): boolean {
  return media.some((item) => item.inPictureInPicture || (item.state === "playing" && (settings.keepsPlaying || floatsOnLeaving(item, settings))));
}

const PICKER_ANSWERS: ReadonlySet<RequestAnswer["type"]> = new Set(["pickFiles", "takePhoto", "recordVideo"]);

export const answerLeavesForPage = (request: Pick<Request, "kind">, answer: Pick<RequestAnswer, "type">) =>
  PICKER_ANSWERS.has(answer.type) || (request.kind === "permission" && answer.type === "accept");

export type PageTrips = {
  during: <T>(request: Pick<Request, "kind">, answer: Pick<RequestAnswer, "type">, send: () => Promise<T>) => Promise<T>;
  away: () => boolean;
};

export function pageTrips(): PageTrips {
  let out = 0;
  return {
    async during(request, answer, send) {
      if (!answerLeavesForPage(request, answer)) return send();
      out += 1;
      try {
        return await send();
      } finally {
        out -= 1;
      }
    },
    away: () => out > 0,
  };
}
