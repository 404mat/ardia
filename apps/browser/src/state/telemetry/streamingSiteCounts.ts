import type { ConsentToken } from "./choice";
import { consentOrNow, countFor } from "./countFor";

let listVisits = 0;
let canalVisits = 0;

export function noteStreamingListVisit(consent?: ConsentToken | null) {
  countFor(consentOrNow(consent), () => void (listVisits += 1));
}

export function noteCanalWebKitVisit(consent?: ConsentToken | null) {
  countFor(consentOrNow(consent), () => void (canalVisits += 1));
}

export function takeStreamingSiteCounts(): { streaming_list_webkit_visits?: number; webkit_canal_visits?: number } {
  const taken = { listVisits, canalVisits };
  listVisits = 0;
  canalVisits = 0;
  return {
    ...(taken.listVisits > 0 ? { streaming_list_webkit_visits: taken.listVisits } : {}),
    ...(taken.canalVisits > 0 ? { webkit_canal_visits: taken.canalVisits } : {}),
  };
}
