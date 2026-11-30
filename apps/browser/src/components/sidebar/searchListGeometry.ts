import { sidebarLineHeight, space } from "../ui/tokens";

export const SEARCH_ROW = 36;
export const SEARCH_MAX_ROWS = 10;
export const SEARCH_SECTION_TOP = space.s;
export const SEARCH_LABEL_PAD = space.xs;

export const sectionHeading = () => SEARCH_SECTION_TOP + SEARCH_LABEL_PAD * 2 + sidebarLineHeight.caption;

export function listOffsetOf(sectionSizes: readonly number[], row: number): number {
  const heading = sectionHeading();
  let top = 0;
  let before = row;
  for (const size of sectionSizes) {
    if (!size) continue;
    top += heading;
    if (before < size) {
      top += before * SEARCH_ROW;
      break;
    }
    top += size * SEARCH_ROW;
    before -= size;
  }
  return Math.max(0, top - (SEARCH_MAX_ROWS - 2) * SEARCH_ROW);
}
