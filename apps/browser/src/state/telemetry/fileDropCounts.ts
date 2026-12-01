import { onAppEvent } from "../../platform/app";
import { onPageDropTypesChanged } from "../../platform/performance";
import { counted } from "./client";
import { nativeConsent } from "./nativeConsent";

const FIELDS = {
  no_page: "file_drops_refused_no_page",
  page_registered: "file_drops_refused_page_registered",
  page_stripped_visible_off: "file_drops_refused_page_stripped_visible_off",
  page_stripped_reveal_gap: "file_drops_refused_page_stripped_reveal_gap",
  page_stripped_other: "file_drops_refused_page_stripped_other",
} as const;

type Page = keyof typeof FIELDS;

const counts: Record<Page, number> = {
  no_page: 0,
  page_registered: 0,
  page_stripped_visible_off: 0,
  page_stripped_reveal_gap: 0,
  page_stripped_other: 0,
};
let unknownPage = 0;

const kindOf = (page: unknown): Page | null => (typeof page === "string" && Object.hasOwn(FIELDS, page) ? (page as Page) : null);

onAppEvent((e) => {
  if (e.type !== "fileDropRefused") return;
  const page = kindOf(e.page);
  counted(nativeConsent(e), () => void (page ? counts[page]++ : unknownPage++));
});

const transitions = { unregistered: 0, reregistered: 0, other: 0 };

onPageDropTypesChanged((e) =>
  counted(nativeConsent(e), () => {
    const change: unknown = e.change;
    if (change === "unregistered" || change === "reregistered") transitions[change]++;
    else transitions.other++;
  }),
);

export function takeFileDropCounts() {
  const taken = {
    file_drops_refused_no_page: counts.no_page,
    file_drops_refused_page_registered: counts.page_registered,
    file_drops_refused_page_stripped_visible_off: counts.page_stripped_visible_off,
    file_drops_refused_page_stripped_reveal_gap: counts.page_stripped_reveal_gap,
    file_drops_refused_page_stripped_other: counts.page_stripped_other,
    file_drops_refused_other: unknownPage,
    page_drop_types_unregistered: transitions.unregistered,
    page_drop_types_reregistered: transitions.reregistered,
    page_drop_types_other: transitions.other,
  };
  counts.no_page = counts.page_registered = counts.page_stripped_visible_off = counts.page_stripped_reveal_gap = counts.page_stripped_other = unknownPage = 0;
  transitions.unregistered = transitions.reregistered = transitions.other = 0;
  return taken;
}
