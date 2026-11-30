export type CardChrome = { kind: "none" } | { kind: "pane" | "window"; autoHide: boolean; hidden: boolean };

type PaneBar =
  | { kind: "none" }
  | { kind: "toolbar" }
  | { kind: "backdrop" }
  | { kind: "spacer" }
  | { kind: "autoHide"; bar: "pane" | "window" | "backdrop" | null };

export function cardChrome(o: { addressInSidebar: boolean; small: boolean; minimal: boolean; split: boolean; fullscreen: boolean; hideWhileScrolling: boolean; hideToolbar: boolean }): CardChrome {
  if (o.addressInSidebar || o.small || o.minimal) return { kind: "none" };
  return { kind: o.split || o.fullscreen ? "pane" : "window", autoHide: o.hideWhileScrolling || o.hideToolbar, hidden: o.hideToolbar };
}

export function paneBar(chrome: CardChrome, pane: { visible: boolean; fullscreen: boolean; lingering: boolean }): PaneBar {
  if (chrome.kind === "none" || pane.fullscreen) return { kind: "none" };
  if (chrome.autoHide) {
    if (!pane.visible) return { kind: "autoHide", bar: null };
    if (chrome.kind === "pane") return { kind: "autoHide", bar: "pane" };
    return { kind: "autoHide", bar: pane.lingering ? "backdrop" : "window" };
  }
  if (!pane.visible) return { kind: "spacer" };
  return { kind: chrome.kind === "pane" ? "toolbar" : "backdrop" };
}

export const developerBarShown = (chrome: CardChrome, pane: { developerMode: boolean; small: boolean; fullscreen: boolean }): boolean =>
  pane.developerMode && chrome.kind === "none" && !pane.small && !pane.fullscreen;

export function frozenPageTop(chrome: CardChrome, bars: { toolbar: number; developerBar: number; bookmarksBar: number }): number {
  const hides = chrome.kind !== "none" && chrome.autoHide;
  return (chrome.kind !== "none" && !hides ? bars.toolbar : bars.developerBar) + (hides ? 0 : bars.bookmarksBar);
}
