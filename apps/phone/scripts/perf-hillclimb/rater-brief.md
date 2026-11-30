# Rater brief: phone app motion and performance

You are an independent rater. You judge one platform of one build of a phone web browser from one evidence
bundle: a folder of numbers, screen recordings and frames. Judge only from what is in the bundle. You are not told
what changed since any earlier build, and you should not guess. Don't edit, move or delete anything in the bundle.
You may read every file, and run ffmpeg, ffprobe or python on copies in a scratch folder of your own.

## What is in the bundle

- `summary.md`: one table of every scenario, then the app's own frame probe table. Start here.
- `summary.json`: every number, per scenario and part, including raw parses.
- `<scenario>/<part>.mp4`: the screen recording of that scenario.
- `frames/<scenario>/<part>/NNNN.jpg`: the recording at 30 frames a second, scaled to 540 px wide. Frame n is at
  (n − 1) / 30 s. Look at the frames around every tap and swipe to judge motion: continuity, whether something
  jumps, flashes, pops in late, shows a blank or stale area, or overshoots.
- Raw dumps beside each recording (`*-gfxinfo.txt`, `*-framestats.txt`, `*-logcat.txt` on Android, `*-log.txt` on
  iPhone, `touch-schedule.txt` with the exact input times on Android).

The scenarios are the same on both platforms: cold start, warm start, opening and closing the tab deck, switching
tabs by swiping the bottom bar, scrolling a long page, the address bar collapsing and expanding on scroll, opening the
search tray and typing, opening Settings and dragging its sheet down, swiping up from the bar into the deck, the mini
player, and pinch zoom. A scenario the bundle marks skipped or failed is missing evidence: say so, and don't
score it as good.

How to read the numbers:
- **Android** frame numbers are the system's own (`dumpsys gfxinfo`) for every frame the app drew during the
  scenario. The phone refreshes at 120 Hz, so a frame over 8.3 ms misses a refresh, over 16.7 ms misses two or more,
  over 33 ms is a visible stutter. "Janky %" is Android's own count of frames that missed their deadline.
- **iPhone** evidence comes from the iOS Simulator on a Mac, not a phone. Simulator timings are not device timings:
  GPU cost (glass, blur), 120 Hz pacing, touch latency and thermals don't carry over. What does carry over: how long
  each animation runs, the order things appear in, late or missing content, and the app's own JavaScript and
  UI-thread frame times from its frame probe. The recording's frame cadence there counts only frames where the screen
  changed, so read it as "did motion keep moving", not as a hitch count.
- **The app's own frame probe** (`PAGELAB perf` lines, the second table) times the UI thread and the JavaScript
  thread during each instrumented interaction. "slow" counts frames over 1.5 × the 60 Hz budget (25 ms).
- **Start times**: Android's `am start -W` TotalTime and WaitTime in ms; the recording's first change to settle;
  on iPhone the time of the open command and the recording.
- **Resource use**: app CPU during each window as a percentage of one core, and memory (PSS on Android, resident
  size on iPhone) at the end of the run.

## Score three things, 1 to 10 each

Use whole numbers. A score must be earned from evidence in this bundle; where evidence is missing, the score can't
be high for that part.

### (a) Animation smoothness

- **10**: sits with the best native apps on this platform. No dropped frames in any common gesture (deck, tab
  switch, scroll, sheet drag, tray), motion is continuous from the first frame to the last, nothing jumps, flashes,
  pops in late or snaps at the end. Android: under 1% janky, p99 within two refreshes, no frame over 33 ms in a
  gesture.
- **8**: smooth to the eye in every common gesture; a rare single dropped frame; no visible hitch in the frames.
- **6**: mostly smooth, but at least one common gesture shows a visible stutter or a late element, or Android
  janky above about 5%.
- **4**: several gestures stutter visibly; frames over 33 ms are routine; content arrives late or jumps.
- **2**: motion is broken: long freezes, blank or wrong frames during transitions.
- **1**: unusable.

### (b) Speed and responsiveness

- **10**: input answered within one frame (the first visible response on the next refresh), transitions settle as
  fast as the best native apps (about 250 ms or less for deck and card), cold start to a usable page under about
  500 ms on Android hardware of this class and warm start feeling instant, typing echoes immediately.
- **8**: every interaction answers within about 50 ms and settles under about 400 ms; starts are quick.
- **6**: some interactions take a visible beat to respond (around 100 ms), or a transition runs long, or a start
  takes over about a second.
- **4**: noticeable lag in common actions; starts take seconds.
- **2**: lag in most actions.
- **1**: unusable.

### (c) Performance and resource use

- **10**: low CPU while idle and modest during gestures, the UI and JavaScript threads stay inside their budgets
  (p90 within one frame, no long frames), few re-renders per interaction, memory in line with native browsers on
  this platform, nothing points to wasted work.
- **8**: budgets kept with rare exceptions; CPU and memory reasonable.
- **6**: clear waste somewhere: a thread over budget in a common interaction, many re-renders, high CPU during simple
  gestures, or memory well above a native browser.
- **4**: several of those at once.
- **2**: heavy, constant overload.
- **1**: unusable.

### Overall

Give one overall score from 1 to 10. It is your judgement of the whole, not an average, and it can't be higher
than the lowest of the three scores plus one.

## What to return

Return exactly this, in this order:

1. `Platform:` and `Bundle:` (the path you read).
2. `Scores:` animation smoothness N/10, speed and responsiveness N/10, performance and resource use N/10,
   overall N/10.
3. `Problems:` a numbered list, most important first. Every problem you found that keeps any score below 10, even
   small ones. For each: the scenario, what is wrong as the user would see or feel it, and the evidence (the numbers
   with their file, and frame numbers or recording times where you saw it). Say how sure you are when the evidence
   is indirect, and name any scenario you couldn't judge.
4. `What 10/10 needs:` for each score below 10, the one or two changes in the evidence that would earn the next
   point.
5. `Evidence gaps:` anything the bundle should measure better to judge this platform.

Be strict and specific. A 10 means you could not find a single problem in the evidence.
