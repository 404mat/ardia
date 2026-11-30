import { inputIdleSeconds, scrollSmoothness } from "../../platform/performance";
import { useBrowser } from "../browser/store";
import { useLifecycle } from "../tabs/sleepingTabs";
import { consentToken, onConsentPeriodChange, stillValid, type ConsentToken } from "./choice";

export const SCROLL_SAMPLE_MS = 60_000;
const ACTIVE_WITHIN_SECONDS = (SCROLL_SAMPLE_MS / 1000) * 2;
const MINUTE_MS = 60_000;

type Tally = { spans: number; janky: number };
type Tagged = { batterySaverOn: Tally; batterySaverOff: Tally; autohideOn: Tally; autohideOff: Tally };

const tally = (): Tally => ({ spans: 0, janky: 0 });
const none = (): Tagged => ({ batterySaverOn: tally(), batterySaverOff: tally(), autohideOn: tally(), autohideOff: tally() });

let pending = none();
let batterySaverMs = 0;
let lastTickAt = 0;
let discardNext = false;

onConsentPeriodChange(() => {
  discardNext = true;
  pending = none();
  batterySaverMs = 0;
  lastTickAt = 0;
});

const count = (value: unknown) => (typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.floor(value) : 0);

function add(into: Tally, spans: number, janky: number) {
  into.spans += spans;
  into.janky += janky;
}

export async function sampleScrollSmoothness(consent: ConsentToken | null) {
  if (!stillValid(consent)) return;
  try {
    const reply = await scrollSmoothness();
    if (!stillValid(consent)) return;
    if (discardNext) return void (discardNext = false);
    const spans = count(reply?.sequences);
    const janky = Math.min(spans, count(reply?.janky));
    if (!spans) return;
    const batterySaver = useLifecycle.getState().batterySaver;
    const autohide = useBrowser.getState().settings.hideToolbarWhileScrolling === true;
    add(batterySaver ? pending.batterySaverOn : pending.batterySaverOff, spans, janky);
    add(autohide ? pending.autohideOn : pending.autohideOff, spans, janky);
  } catch {}
}

export function sampleBatterySaverTime(consent: ConsentToken | null, now = Date.now()) {
  const since = lastTickAt;
  lastTickAt = now;
  if (!since || !stillValid(consent) || !useLifecycle.getState().batterySaver) return;
  batterySaverMs += Math.max(0, Math.min(now - since, 2 * SCROLL_SAMPLE_MS));
}

export function takeScrollSmoothnessCounts() {
  const taken = pending;
  pending = none();
  const minutes = Math.floor(batterySaverMs / MINUTE_MS);
  batterySaverMs -= minutes * MINUTE_MS;
  const fields: Record<string, number> = {};
  const put = (name: string, value: number) => void (value && (fields[name] = value));
  put("scroll_spans", taken.batterySaverOn.spans + taken.batterySaverOff.spans);
  put("scroll_spans_janky", taken.batterySaverOn.janky + taken.batterySaverOff.janky);
  for (const [suffix, t] of [["battery_saver_on", taken.batterySaverOn], ["battery_saver_off", taken.batterySaverOff], ["autohide_on", taken.autohideOn], ["autohide_off", taken.autohideOff]] as const) {
    put(`scroll_spans_${suffix}`, t.spans);
    put(`scroll_spans_janky_${suffix}`, t.janky);
  }
  put("battery_saver_minutes", minutes);
  return fields;
}

function userActive() {
  try {
    return (inputIdleSeconds() ?? 0) < ACTIVE_WITHIN_SECONDS;
  } catch {
    return true;
  }
}

function sampleEveryMinute(atStart = false) {
  const consent = consentToken();
  sampleBatterySaverTime(consent);
  if (atStart || userActive()) void sampleScrollSmoothness(consent);
}

export function startScrollSmoothness() {
  discardNext = true;
  sampleEveryMinute(true);
  setInterval(() => sampleEveryMinute(), SCROLL_SAMPLE_MS);
}
