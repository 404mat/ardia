export type ExitClearMoment = "leaving" | "launch";

export type LeavingSignal = "appState" | "hostHidden";

export const leavingSignal = (platform: string): LeavingSignal => (platform === "android" ? "hostHidden" : "appState");

export type ExitClearSteps = {
  enabled: () => boolean;
  sessionMarked: () => boolean;
  markSession: (marked: boolean) => void;
  mustWait: () => boolean;
  clearTabsAndHistory: () => void;
  clearWebsiteData: () => Promise<void>;
  cleared: (moment: ExitClearMoment) => void;
};

export type ExitClear = {
  launched: () => Promise<boolean>;
  becameActive: () => void;
  left: () => Promise<boolean>;
  turnedOn: () => void;
  turnedOff: () => void;
};

export function exitClear(steps: ExitClearSteps): ExitClear {
  let sessions = 0;

  async function clear(moment: ExitClearMoment): Promise<boolean> {
    const session = sessions;
    try {
      steps.clearTabsAndHistory();
      await steps.clearWebsiteData();
    } catch {
      return false;
    }
    steps.cleared(moment);
    if (moment === "leaving" && session === sessions) steps.markSession(false);
    return true;
  }

  const markIfUnmarked = () => {
    if (!steps.sessionMarked()) steps.markSession(true);
  };

  return {
    async launched() {
      if (!steps.enabled()) return false;
      if (!steps.sessionMarked()) {
        steps.markSession(true);
        return false;
      }
      return clear("launch");
    },
    becameActive() {
      sessions += 1;
      if (steps.enabled()) markIfUnmarked();
    },
    async left() {
      if (!steps.enabled() || steps.mustWait()) return false;
      return clear("leaving");
    },
    turnedOn: markIfUnmarked,
    turnedOff() {
      if (steps.sessionMarked()) steps.markSession(false);
    },
  };
}

export type MediaOnLeaving = { state: "playing" | "paused"; hasVideo: boolean };

export function mediaKeepsPageAlive(media: readonly MediaOnLeaving[], keepsPlaying: boolean, autoPictureInPicture: boolean): boolean {
  return media.some((item) => item.state === "playing" && (keepsPlaying || (autoPictureInPicture && item.hasVideo)));
}

const PICKER_ANSWERS: ReadonlySet<string> = new Set(["pickFiles", "takePhoto", "recordVideo"]);

export const answerLeavesForPage = (request: { kind: string }, answer: { type: string }) =>
  PICKER_ANSWERS.has(answer.type) || (request.kind === "permission" && answer.type === "accept");
