(() => {
  const playbackIds = new WeakMap();
  let playbacks = 0;
  const playbackOf = (element) => {
    if (!element) return 0;
    if (!playbackIds.has(element)) { playbacks = playbacks >= 2147483646 ? 1 : playbacks + 1; playbackIds.set(element, playbacks); }
    return playbackIds.get(element);
  };
  let systemPause = null;
  let systemPlay = null;
  let completedSystemPlay = null;
  const wallNow = Date.now.bind(Date);
  const CONTROL_LIMIT_MS = 3000;
  const SYSTEM_PAUSE_MS = 600000;
  const cancelledPlays = new WeakMap();
  let systemObserver = null;
  const observeSystem = () => {
    if (!systemObserver) systemObserver = new MutationObserver(() => {
      if (systemPause && !validSystemPause(pick())) { lastSent = ""; report(); }
    if (systemPlay && (!attached(systemPlay.element) || systemPlay.element.ownerDocument !== document)) cancelSystemPlay();
    });
    systemObserver.observe(document, { subtree: true, childList: true });
  };
  const stopObservingSystem = () => { if (!systemPause && !systemPlay && !completedSystemPlay && systemObserver && typeof systemObserver.disconnect === "function") systemObserver.disconnect(); };
  const clearSystemPause = () => { systemPause = null; stopObservingSystem(); };
  const cancelSystemPlay = () => {
    const run = systemPlay || completedSystemPlay;
    if (!run) return;
    systemPlay = null;
    completedSystemPlay = null;
    cancelledPlays.set(run.element, run);
    stopObservingSystem();
    clearTimeout(run.timer);
    if (playbackOf(run.element) === run.playback && run.element.currentSrc === run.source) {
      try { originalPause.call(run.element); } catch (_) {}
    }
    run.finish(false);
  };
  const validSystemPause = (element) => {
    const pause = systemPause;
    if (!pause) return false;
    if (!keepsPlaying || element !== pause.element || element.ownerDocument !== document || !attached(element) || !isPaused(element) || isEnded(element) || element.error || playbackOf(element) !== pause.playback || element.currentSrc !== pause.source || wallNow() >= pause.until || hereNow() >= pause.hereUntil) clearSystemPause();
    return systemPause !== null;
  };

  const command = (element, name, stamp, request, deadline) => {
    switch (name) {
      case "confirmSystem":
        if (completedSystemPlay && completedSystemPlay.request === request && completedSystemPlay.playback === generationOf(stamp)) {
          clearTimeout(completedSystemPlay.timer);
          completedSystemPlay = null;
          stopObservingSystem();
          return true;
        }
        return false;
      case "cancelSystem":
        if (systemPause && systemPause.request === request) clearSystemPause();
        if ((systemPlay && systemPlay.request === request) || (completedSystemPlay && completedSystemPlay.request === request)) cancelSystemPlay();
        lastSent = "";
        report();
        return true;
      case "systemPause": {
        clearSystemPause();
        cancelSystemPlay();
        leaving = null;
        if (!keepsPlaying || !element || generationOf(stamp) !== playbackOf(element) || !isPlaying(element) || !generationOf(request) || !Number.isFinite(deadline) || wallNow() >= deadline) { lastSent = ""; report(); return false; }
        askedPause.set(element, Date.now());
        if (departed) departed.elements.delete(element);
        const playback = playbackOf(element);
        try { originalPause.call(element); } catch (_) { return false; }
        if (pick() !== element || !isPaused(element) || isEnded(element) || playbackOf(element) !== playback) return false;
        systemPause = { element, playback, request, source: element.currentSrc, until: wallNow() + SYSTEM_PAUSE_MS, hereUntil: hereNow() + SYSTEM_PAUSE_MS };
        const pause = systemPause;
        observeSystem();
        setTimeout(() => { if (systemPause !== pause) return; clearSystemPause(); lastSent = ""; report(); }, SYSTEM_PAUSE_MS);
        holdWhy = "";
        lastSent = "";
        report();
        return true;
      }
      case "systemPlay": {
        const pause = systemPause;
        if (!validSystemPause(element) || generationOf(stamp) !== pause.playback || !generationOf(request) || !Number.isFinite(deadline) || wallNow() >= deadline) { clearSystemPause(); lastSent = ""; report(); return false; }
        clearSystemPause();
        cancelSystemPlay();
        unclaim(element);
        leaving = null;
        const run = { element, playback: pause.playback, request, source: element.currentSrc, timer: null, finish: null };
        const answer = new Promise((finish) => { run.finish = finish; });
        systemPlay = run;
        observeSystem();
        const expires = Math.min(CONTROL_LIMIT_MS, Math.max(0, deadline - wallNow()));
        run.timer = setTimeout(() => { if (systemPlay === run || completedSystemPlay === run) cancelSystemPlay(); }, expires);
        const settled = (accepted) => {
          if (systemPlay !== run) {
            if (playbackOf(element) === run.playback && element.currentSrc === run.source) { try { originalPause.call(element); } catch (_) {} }
            return;
          }
          const valid = accepted && wallNow() < deadline && pick() === element && element.currentSrc === run.source && isPlaying(element) && !element.error;
          if (!valid) { cancelSystemPlay(); lastSent = ""; report(); return; }
          systemPlay = null;
          completedSystemPlay = run;
          lastSent = "";
          report();
          run.finish(true);
        };
        let playing;
        try { playing = originalPlay.call(element); } catch (_) { settled(false); return answer; }
        if (playing && typeof playing.then === "function") playing.then(() => settled(true), () => settled(false));
        else settled(true);
        return answer;
      }
    }
    return false;
  };
  const changed = (element, kind) => {
    if (systemPause && systemPause.element === element && kind !== "pause" && kind !== "resize" && kind !== "timeupdate") clearSystemPause();
    const cancelled = cancelledPlays.get(element);
    if (kind === "play" && cancelled && playbackOf(element) === cancelled.playback && element.currentSrc === cancelled.source) { try { originalPause.call(element); } catch (_) {} return false; }
    if (kind === "emptied") cancelledPlays.delete(element);
    if (kind === "play" && !recovering.has(element) && !(systemPlay && systemPlay.element === element)) playbackIds.delete(element);
    if (systemPlay && systemPlay.element === element && ["ended", "emptied", "error", "pause"].includes(kind)) cancelSystemPlay();
    return true;
  };
  const interrupted = (element, playing) => {
    if (playing) cancelledPlays.delete(element);
    if (systemPause && systemPause.element === element) { clearSystemPause(); lastSent = ""; schedule(); }
    if ((systemPlay || completedSystemPlay) && (systemPlay || completedSystemPlay).element === element) cancelSystemPlay();
  };
  function settleHold(element) {
    const why = !held || isPlaying(element) ? "" : element && !isEnded(element) ? "paused" : "ended";
    if (why === holdWhy) return;
    holdWhy = why;
    holdVersion += 1;
    if (!why) return;
    const version = holdVersion;
    setTimeout(() => {
      if (version !== holdVersion || isPlaying(pick())) return;
      release();
    }, why === "paused" ? (systemPause ? 600000 : PAUSED_HOLD_MS) : ENDED_HOLD_MS);
  }

  return { reset: () => { clearSystemPause(); cancelSystemPlay(); }, emptied: (element) => playbackIds.delete(element), settleHold, command, changed, interrupted, clearPause: clearSystemPause, cancel: cancelSystemPlay, valid: validSystemPause, playbackOf, otherPlayback: (element, stamp) => generationOf(stamp) > 0 && generationOf(stamp) !== playbackOf(element), get pause() { return systemPause; }, handles: (name) => ["confirmSystem", "cancelSystem", "systemPause", "systemPlay"].includes(name) };
})()
