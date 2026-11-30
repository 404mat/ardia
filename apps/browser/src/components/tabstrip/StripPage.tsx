import { memo, useContext, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { Animated, type NativeScrollEvent, type NativeSyntheticEvent, type ScrollView, StyleSheet, View } from "react-native";
import { PageProfileContext, useSettings, useWindowId } from "../../state/browser/hooks";
import { tabDragging, useTabDrag } from "../../state/drag/tabDrag";
import { useShownTabIdFor, useStripEntries, useStripTitleNeeds } from "../../state/tabs/topStrip";
import { setMeasuredWidth, useMeasuredWidths } from "../../state/windows/measuredWidths";
import { dismissStripHoverIn, stripPageOffstage } from "../../state/tabs/stripHover";
import { onTabPressEnd, tabPressHeld } from "../../state/sidebar/heldTabPress";
import { noteTabStripRevealAfterPress, noteTabStripRevealHeldForScroll, noteTabStripScrolled } from "../../state/telemetry/tabStripCounts";
import { Offstage } from "../ui/useHover";
import { usePageStyle } from "../../state/windows/profilePager";
import { ThemeScope } from "../window/ThemeScope";
import { TintInk } from "../ui/TintInk";
import { DockContext, FloatingStrip } from "./context";
import { IncomingGap, useIncomingTab } from "./IncomingTab";
import { chipKey, folderKey, nameKey, type Strip } from "./model";
import { NewTabButton } from "./NewTabButton";
import { PinnedDock } from "./PinnedDock";
import { SplitChip } from "./SplitChip";
import { EVEN_LIMITS, foldedSleepers, heldWideTab, keyedWidths, layoutDock, layoutStrip, newTabPinned, revealOffset, tabsOf, type DragGeometry, type Stretch } from "./stripGroups";
import { snapStops, type FoldCache, type SlotSpan } from "./stripModes";
import { useStripModeView } from "./useStripModeView";
import { heldAfterClose, liveFolds, pageFit, withHeldFolds, type Hold, type LastLayout } from "./stripPageFit";
import { compactStrip, useStripCounts } from "./useStripCounts";
import { StripEdgePlaying, StripTabCount } from "./StripOverflow";
import { useSameSiteTitles, useStripMode, useStripPlaying, useStripSleepers } from "../../state/tabs/stripSignals";
import { groupChipWidth } from "./stripToggle";
import { StripGroup } from "./StripGroup";
import { DraggableChip } from "./TabChip";
import { EdgeFadeMask } from "../ui/EdgeFadeMask";
import { useStripDevRegistry } from "./stripDevRegistry";
import { shownHolds, StripScrollContext, type StripScroll } from "./stripScroll";
import { StripMotionContext, useStripMotion } from "./stripMotion";
import { StripGhosts } from "./StripGhosts";
import { commandScroll, endSettling, userTookOver, FIRST_REVEAL, firstOverflowReveal, observeScroll, returnHome, revealStillWanted, scrollIntentAt, selectionReveal } from "./stripRevealGate";
import { COMPACT_CHIP, GROUP_TITLE_MAX, GROUP_TITLE_TIGHT, EDGE_FADE, EDGE_FADE_FLOOR, EDGE_FADE_ONSET, FLARE, GAP, ITEM_HEIGHT, NEW_TAB_ROOM, STRIP_COUNT_BOX, STRIP_SCROLL_ID } from "./tokens";

const USER_SCROLL_QUIET_MS = 200;
const OWN_SCROLL_MS = 250;
const OWN_ANIMATED_SCROLL_MS = 600;
const stripEnd = ({ slots, lefts }: DragGeometry) => (slots.length ? lefts.at(-1)! + slots.at(-1)!.width : 0);

export const StripPage = memo(function StripPage({ profileId, slot, pageWidth, current, resting }: { profileId: string; slot: number; pageWidth: number; current: boolean; resting: boolean }) {
  const windowId = useWindowId();
  const showTabMenuButton = useSettings((s) => s.showTabMenuButton);
  const newTabRoom = showTabMenuButton ? NEW_TAB_ROOM : ITEM_HEIGHT;
  const flare = useContext(FloatingStrip) ? 0 : FLARE;
  const pageStyle = usePageStyle(windowId, slot, pageWidth + flare * 2);
  const entries = useStripEntries(windowId, profileId);
  const activeId = useShownTabIdFor(windowId, profileId);
  const mode = useStripMode(windowId);
  const even = mode !== "classic";
  const genius = mode === "genius";
  const sleepers = useStripSleepers(genius, windowId, profileId);
  const playing = useStripPlaying(genius, windowId, profileId);
  useSameSiteTitles(genius, windowId, profileId);
  const classicNeeds = useStripTitleNeeds(windowId, profileId);
  const shownNeeds = useRef(classicNeeds);
  const groupIds = entries.flatMap((e) => (e.kind === "group" ? [e.id] : []));
  const chipFrames = useMeasuredWidths(groupIds.map(chipKey));
  const folderIds = entries.flatMap((e) => (e.kind === "group" ? e.members.flatMap((m) => (m.kind === "folder" ? [m.id] : [])) : []));
  const folderWidths = useMeasuredWidths(folderIds.map(folderKey));
  const frameOf = keyedWidths(groupIds, chipFrames);
  const nameWidths = useMeasuredWidths(groupIds.map(nameKey));
  const nameOf = keyedWidths(groupIds, nameWidths);
  const chipsAt = (tight: boolean) => (groupId: string) => groupChipWidth(frameOf(groupId), nameOf(groupId), tight ? GROUP_TITLE_TIGHT : GROUP_TITLE_MAX);
  const folderChip = keyedWidths(folderIds, folderWidths);
  const dockEntry = entries.find((e) => e.kind === "dock");
  const dock = useMemo(() => layoutDock(dockEntry), [dockEntry]);
  const pointerIn = useRef(false);
  const stripKey = `${windowId}|${profileId}`;
  const held = useRef<Hold | null>(null);
  const last = useRef<LastLayout>(null);
  const fold = useRef<FoldCache | null>(null);
  const closedTo = useRef("");
  const [releases, release] = useReducer((n: number) => n + 1, 0);
  const stripIds = entries.flatMap((e) => (e.kind === "dock" ? [] : e.kind === "group" ? e.members.flatMap(tabsOf) : tabsOf(e)));
  const count = stripIds.length;
  const tightNames = useRef(false);
  const measuresAt = (tight: boolean, needs: (tabId: string) => boolean) => ({ groupChip: chipsAt(tight), folderChip, needsTitle: needs, newTabRoom });
  const closedWhileIn = pointerIn.current && !!last.current && count < last.current.count;
  const folds = liveFolds({ genius, even, holding: !!held.current, closedWhileIn, cache: fold.current, entries, stripIds, pageWidth, activeId, heldFolded: held.current?.folded, fold: () => foldedSleepers(entries, activeId, pageWidth, measuresAt(tightNames.current, () => true), dock, sleepers) });
  const { folded } = folds;
  fold.current = folds.cache;
  const liveNeeds = folds.needs ?? classicNeeds;
  const heldClose = closedWhileIn && !!held.current;
  if (closedWhileIn && last.current) {
    held.current = heldAfterClose(held.current, last.current, entries, shownNeeds.current);
    closedTo.current = activeId;
  }
  if (held.current && last.current && count > last.current.count) held.current.tailEdge = undefined;
  if (held.current) held.current = withHeldFolds(held.current, closedWhileIn && last.current ? last.current.ids : null, stripIds, closedTo.current === activeId ? "" : activeId);
  const needsTitle = held.current?.needsTitle ?? liveNeeds;
  shownNeeds.current = needsTitle;
  const holding = held.current ? heldWideTab(entries, held.current.wide) : null;
  const wideId = holding?.tabId ?? activeId;
  const { measures, fit, tight } = pageFit({ entries, activeId, wideId, pageWidth, dock, newTabRoom, even, held: held.current?.fit, tight: tightNames.current, measuresAt: (t) => measuresAt(t, needsTitle) });
  tightNames.current = tight;
  const chipOf = measures.groupChip;
  const layoutWith = (stretch: Stretch | null) => layoutStrip(entries, activeId, pageWidth, measures, dock, held.current?.widths, wideId, fit.selectedMin, fit.titledMin, fit.compactMin, stretch, even ? EVEN_LIMITS : undefined);
  const unstretched = layoutWith(null);
  const toTail = held.current?.tailEdge === undefined ? 0 : Math.max(0, held.current.tailEdge - stripEnd(unstretched.top));
  const tail = toTail > 0 ? entries.filter((e) => e.kind !== "dock").at(-1) : undefined;
  const stretch = tail?.kind === "tab" ? { tabId: tail.id, by: toTail } : null;
  const { chip, selected, widths, tabWidth, top, memberWidth, spanOf: spanInStrip, tabsEnd, tabsShrink } = stretch ? layoutWith(stretch) : unstretched;
  const animateWidths = !held.current && !!last.current && last.current.count === count && last.current.pageWidth === pageWidth;
  last.current = { count, pageWidth, widths, fit, folded: held.current?.folded ?? folded, ids: stripIds, end: stripEnd(top), lastSlot: top.slots.at(-1)?.tabIds[0], wide: { tabId: wideId, slot: Math.max(0, top.slots.findIndex((s) => s.tabIds.includes(wideId))) } };
  const spare = held.current ? Math.max(0, held.current.end - stripEnd(top)) : 0;
  const pinned = newTabPinned(chip, tabsEnd + spare, pageWidth, tabsShrink, newTabRoom);
  const counted = even && pinned;
  const countRoom = counted ? STRIP_COUNT_BOX + GAP : 0;
  const dockRoom = dock ? -dock.left : 0;
  const slotSpans = (): SlotSpan[] => top.slots.map((slot, i) => ({ tabIds: slot.tabIds, left: flare + dockRoom + top.lefts[i]!, width: slot.width }));
  const modeView = useStripModeView({
    windowId, profileId, even, genius, counted, current, activeId, folded: folded.size, playing, spans: () => slotSpans(), snapLefts: () => snapStops(slotSpans(), (tabId) => latestSpan.current(tabId)).map((left) => left - flare), spanOf: (tabId) => latestSpan.current(tabId),
    scroll: () => ({ x: scrolled.current, clip: clipShown.current, viewport: viewport.current, content: content.current }), scrollTo: (x) => scrollStrip(x, true), blocked: () => stripDrag() || !!held.current, flare,
  });
  const { hidden, edges } = modeView;
  const tabCount = counted ? <StripTabCount windowId={windowId} hidden={hidden.left + hidden.right} left={hidden.left} right={hidden.right} /> : null;
  const newTab = <NewTabButton windowId={windowId} geometry={top} pinned={pinned} showTabMenuButton={showTabMenuButton} count={tabCount} />;
  const leave = () => {
    pointerIn.current = false;
    if (!held.current) return;
    held.current = null;
    release();
  };
  const slotOf = (id: string) => top.slots.findIndex((slot) => slot.tabIds[0] === id);
  const grow = useRef(new Animated.Value(0)).current;
  const strip = useRef<Strip>(null!);
  strip.current = { top, chip, grow, dock, slotOf, animateWidths };
  const incoming = useIncomingTab(windowId, current, top);
  const scroll = useRef<ScrollView>(null);
  const scrolled = useRef(0);
  const viewport = useRef(pageWidth + flare * 2);
  const content = useRef(0);
  const motion = useStripMotion({ entries, top, dock, flare, end: pinned ? null : stripEnd(top) + GAP, viewport: viewport.current, offset: () => scrolled.current, windowId, enabled: current && !resting });
  const intent = useRef(scrollIntentAt(0));
  const offsetNow = useRef(0);
  const userScrolls = useRef(0);
  const userScrollAt = useRef(-Infinity);
  const userScrolling = () => performance.now() - userScrollAt.current < USER_SCROLL_QUIET_MS;
  const scrollStrip = (x: number, animated: boolean) => {
    intent.current = commandScroll(offsetNow.current, x, animated, performance.now() + (animated ? OWN_ANIMATED_SCROLL_MS : OWN_SCROLL_MS));
    scrolled.current = x;
    scroll.current?.scrollTo({ x, animated });
    modeView.ownScroll();
  };
  const keepInRange = () => {
    const end = Math.max(0, content.current - viewport.current);
    if (scrolled.current > end + 0.5 && !userScrolling()) scrollStrip(end, false);
  };
  const clipShown = useRef(0);
  const clipLeft = useRef(new Animated.Value(0)).current;
  const [clipBack] = useState(() => Animated.multiply(clipLeft, -1));
  const onStage = useRef(current);
  onStage.current = current;
  const [shownHeld, setShownHeld] = useState(false);
  const stripDragging = useRef(false);
  const stripDrag = () => tabDragging() || stripDragging.current;
  const dragHeld = (held: boolean) => {
    stripDragging.current = held;
    setShownHeld(held);
    if (!held) void (latestFirstReveal.current(), release());
  };
  const [holdShown] = useState(() => shownHolds((held) => dragHeld(held)));
  const [scroller] = useState<StripScroll>(() => ({
    active: () => onStage.current,
    offset: () => scrolled.current,
    max: () => Math.max(0, content.current - viewport.current),
    scrollTo: (x) => scrollStrip(x, false),
    holdShown,
    measure: (done) => scroll.current?.getNativeScrollRef()?.measureInWindow((x, _y, width) => done(x + clipShown.current, width - clipShown.current)),
  }));
  useStripDevRegistry(stripKey, current, {
    tabIds: () => entries.flatMap((e) => (e.kind === "dock" ? e.ids : e.kind === "group" ? e.members.flatMap(tabsOf) : tabsOf(e))),
    span: (tabId) => latestSpan.current(tabId),
    scrolled,
    viewport,
    content,
    clipShown,
    scroller,
  });
  const latestScroll = useRef((_: NativeSyntheticEvent<NativeScrollEvent>) => {});
  latestScroll.current = (e) => {
    const now = performance.now();
    const { contentOffset, contentSize, layoutMeasurement } = e.nativeEvent;
    const x = contentOffset.x;
    if (Math.abs(x - offsetNow.current) >= 1) dismissStripHoverIn(windowId);
    const step = observeScroll(intent.current, x, offsetNow.current, contentSize.width - layoutMeasurement.width, now);
    intent.current = step.intent;
    if (step.user) {
      userScrollAt.current = now;
      userScrolls.current++;
      const took = userTookOver(firstReveal.current, activeId);
      firstReveal.current = took.first;
      revealed.current = took.revealed;
      noteTabStripScrolled(stripKey, now);
      modeView.userScrolled();
    }
    offsetNow.current = x;
    scrolled.current = x;
    const clip = scrolled.current < 0.5 ? 0 : flare;
    if (clip !== clipShown.current) {
      clipShown.current = clip;
      clipLeft.setValue(clip);
    }
    modeView.refresh();
  };
  const [onScroll] = useState(() => (e: NativeSyntheticEvent<NativeScrollEvent>) => latestScroll.current(e));
  const spanOf = (tabId: string): [number, number] | null => {
    const span = spanInStrip(tabId);
    return span && [flare + span[0], span[1]];
  };
  const latestSpan = useRef(spanOf);
  latestSpan.current = spanOf;
  const revealed = useRef(activeId);
  const latestActive = useRef(activeId);
  latestActive.current = activeId;
  const firstReveal = useRef(FIRST_REVEAL);
  const measuring = chipFrames.includes(undefined) || nameWidths.includes(undefined) || folderWidths.includes(undefined);
  const reveal = (tabId: string, animated: boolean) => {
    const span = latestSpan.current(tabId);
    const x = span && revealOffset(span[0] - flare, span[1], scrolled.current, viewport.current - flare, EDGE_FADE + GAP);
    if (x !== null) scrollStrip(x, animated);
  };
  const latestReveal = useRef(() => {});
  latestReveal.current = () => {
    if (!current || !activeId || stripDrag()) return;
    if (userScrolling()) noteTabStripRevealHeldForScroll();
    else reveal(activeId, false);
  };
  const firstAfterPress = useRef<(() => void) | null>(null);
  const revealOnFirstOverflow = () => {
    const pressHeld = tabPressHeld(windowId);
    if (pressHeld && !firstAfterPress.current) {
      const stop = onTabPressEnd(windowId, () => {
        firstAfterPress.current = null;
        latestFirstReveal.current();
      });
      firstAfterPress.current = stop;
    }
    const step = firstOverflowReveal(firstReveal.current, {
      current,
      activeId,
      dragging: stripDrag(),
      pressHeld,
      overflows: content.current > viewport.current + 0.5,
      measuring,
      userScrollAt: userScrollAt.current,
      now: performance.now(),
    });
    firstReveal.current = step.state;
    if (step.reveal) latestReveal.current();
  };
  const latestFirstReveal = useRef(revealOnFirstOverflow);
  latestFirstReveal.current = revealOnFirstOverflow;
  useEffect(() => () => firstAfterPress.current?.(), []);
  useEffect(
    () =>
      useTabDrag.subscribe((now, before) => {
        if (now.phase !== "idle" && before.phase === "idle") firstReveal.current = endSettling(firstReveal.current);
        if (now.phase === "idle" && before.phase !== "idle") latestFirstReveal.current();
      }),
    [],
  );
  useEffect(revealOnFirstOverflow, [current]);
  useEffect(() => {
    const step = selectionReveal(revealed.current, activeId, !!held.current && closedTo.current === activeId, current, tabDragging(), stripDragging.current);
    if (step === "drop") revealed.current = activeId;
    const home = returnHome(step, pointerIn.current, () => modeView.returnScroll(activeId));
    if (step !== "run") return;
    if (home !== null) return void ((revealed.current = activeId), scrollStrip(home, true));
    let frame = 0;
    let quiet: ReturnType<typeof setTimeout> | undefined;
    const pending = { tabId: activeId, scrolls: userScrolls.current };
    const now = () => {
      if (!revealStillWanted(pending, { tabId: latestActive.current, scrolls: userScrolls.current, current: onStage.current, dragging: stripDrag() })) {
        if (onStage.current && latestActive.current === activeId && !stripDragging.current) revealed.current = activeId;
        return;
      }
      if (!userScrolling()) {
        revealed.current = activeId;
        return reveal(activeId, true);
      }
      noteTabStripRevealHeldForScroll();
      quiet = setTimeout(now, USER_SCROLL_QUIET_MS);
    };
    const later = () => void (frame = requestAnimationFrame(now));
    let unsubscribe = () => {};
    if (tabPressHeld(windowId)) {
      noteTabStripRevealAfterPress();
      unsubscribe = onTabPressEnd(windowId, () => {
        if (tabDragging()) revealed.current = activeId;
        else later();
      });
    } else later();
    return () => {
      unsubscribe();
      cancelAnimationFrame(frame);
      clearTimeout(quiet);
    };
  }, [activeId, current, releases]);
  useEffect(() => {
    if (!current) stripPageOffstage(windowId, profileId);
  }, [current, windowId, profileId]);
  const chipsMeasured = `${chipFrames.join()}|${nameWidths.join()}|${folderWidths.join()}`;
  useStripCounts({ windowId, current, chipsMeasured, compact: !even && compactStrip(current, chip, tabsShrink), readable: current && fit.compactMin > COMPACT_CHIP, pinned, count, heldClose, stretched: !!stretch, entries, needsTitle });
  let slotIndex = 0;
  const gap = (i: number) => (incoming.active ? <IncomingGap key={`gap${i}`} open={incoming.at === i} width={chip} origin={i === 0 ? incoming.origin : undefined} /> : null);

  return (
    <Animated.View
      pointerEvents={current ? "box-none" : "none"}
      onMouseEnter={() => void (pointerIn.current = current)}
      onMouseLeave={leave}
      style={{ position: "absolute", left: 0, top: 0, bottom: 0, width: pageWidth + flare * 2, display: resting ? "none" : "flex", ...pageStyle }}
    >
      <PageProfileContext.Provider value={profileId}>
        <ThemeScope page>
          <TintInk>
            <DockContext.Provider value={strip}>
              <StripScrollContext.Provider value={scroller}>
              <StripMotionContext.Provider value={motion}>
              <Offstage.Provider value={!current}>
                <Animated.View pointerEvents="box-none" style={{ flex: 1, marginLeft: clipLeft, marginRight: pinned ? flare + newTabRoom + countRoom : 0, overflow: "hidden" }}>
                  <EdgeFadeMask pointerEvents="box-none" fadeWidth={EDGE_FADE} floor={EDGE_FADE_FLOOR} onset={EDGE_FADE_ONSET} style={StyleSheet.absoluteFill}>
                  <Animated.View pointerEvents="box-none" style={{ position: "absolute", top: 0, bottom: 0, left: clipBack, right: 0 }}>
                    <Animated.ScrollView
                      ref={scroll}
                      horizontal
                      testID={STRIP_SCROLL_ID}
                      disableScrollViewPanResponder
                      removeClippedSubviews={!shownHeld}
                      showsHorizontalScrollIndicator={false}
                      scrollEventThrottle={16}
                      onLayout={(e) => {
                        const narrower = e.nativeEvent.layout.width < viewport.current - 0.5;
                        viewport.current = e.nativeEvent.layout.width;
                        keepInRange();
                        if (narrower) latestReveal.current();
                        modeView.refresh();
                      }}
                      onContentSizeChange={(width) => {
                        content.current = width;
                        keepInRange();
                        revealOnFirstOverflow();
                        modeView.refresh();
                      }}
                      onScroll={onScroll}
                      style={{ flex: 1 }}
                      contentContainerStyle={{ alignItems: "flex-start", gap: GAP, paddingLeft: flare, paddingRight: pinned ? Math.max(flare, GAP) : flare }}
                    >
                      <StripGhosts />
                      {entries.flatMap((e) => {
                        if (e.kind === "dock") return <PinnedDock key="dock" tabIds={e.ids} />;
                        const slot = slotIndex;
                        const before = gap(slotIndex++);
                        if (e.kind === "group")
                          return [
                            before,
                            <StripGroup
                              key={e.id}
                              entry={e}
                              geometry={top}
                              from={slot}
                              chip={selected}
                              tabWidth={tabWidth}
                              activeId={activeId}
                              chipWidth={chipOf(e.id)}
                              onChipFrame={(width) => setMeasuredWidth(chipKey(e.id), width)}
                              memberWidth={memberWidth}
                              folderMeasured={(groupId) => folderChip(groupId) !== undefined}
                              tightName={tightNames.current}
                              clipMembers={!shownHeld}
                            />,
                          ];
                        if (e.kind === "split")
                          return [before, <SplitChip key={e.id} tabIds={e.tabIds} width={top.slots[slot]!.width} paneWidths={e.tabIds.map(tabWidth)} group={null} />];
                        return [before, <DraggableChip key={e.id} tabId={e.id} width={top.slots[slot]!.width} group={null} />];
                      })}
                      {gap(top.slots.length)}
                      {pinned ? null : newTab}
                      {spare ? <View style={{ width: spare, marginLeft: -GAP }} /> : null}
                    </Animated.ScrollView>
                  </Animated.View>
                  </EdgeFadeMask>
                </Animated.View>
                {pinned ? <View pointerEvents="box-none" style={{ position: "absolute", top: 0, right: flare }}>{newTab}</View> : null}
                {edges.left ? <StripEdgePlaying tabId={edges.left} side="left" style={{ left: clipLeft }} /> : null}
                {edges.right ? <StripEdgePlaying tabId={edges.right} side="right" style={{ right: pinned ? flare + newTabRoom + countRoom : flare }} /> : null}
              </Offstage.Provider>
              </StripMotionContext.Provider>
              </StripScrollContext.Provider>
            </DockContext.Provider>
          </TintInk>
        </ThemeScope>
      </PageProfileContext.Provider>
    </Animated.View>
  );
});
