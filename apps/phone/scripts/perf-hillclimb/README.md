perf-hillclimb: the measuring stick for the phone app's motion, speed and resource use

  apps/phone/scripts/perf-hillclimb/hillclimb android <label> [--commit SHA] [--apk PATH] [--only a,b]
  apps/phone/scripts/perf-hillclimb/hillclimb android-window <label> <scenario> <part> <seconds> [--fresh]
  apps/phone/scripts/perf-hillclimb/hillclimb ios <label> [--commit SHA] [--app PATH-ON-MAC] [--only a,b]
  apps/phone/scripts/perf-hillclimb/hillclimb bundle <android|ios> <label>
  apps/phone/scripts/perf-hillclimb/hillclimb scenarios

Each run writes one evidence bundle to /tmp/phone-perf/<platform>/<label>/ (PERF_HILLCLIMB_OUT moves the root):
summary.json (every number), summary.md (the table a rater starts from), <scenario>/<part>.mp4 recordings with their
raw dumps, and frames/<scenario>/<part>/NNNN.jpg at 30 fps. rater-brief.md is the brief every rater gets, unchanged
every round, with only the bundle path added. The harness changes no app code and finds nothing by text that a
redesign moves, apart from the coordinates listed under "When the layout moves".

Scenarios (the same names on both platforms):
  cold-start               process killed, app launched onto a page, three times
  warm-start               home screen, then back to the app, three times
  deck-open-close          Tabs opens the deck, the focused card closes it, five times
  tab-switch               sideways swipes on the bottom bar, three each way
  page-scroll              six flings down and three up on a long local page
  url-bar-collapse-expand  slow drags down and up that collapse and expand the bar, four times
  search-tray-type         New Tab opens the tray, a query is typed, the tray closes
  settings-sheet-drag      deck More, Settings, then the sheet dragged down, three times
  bar-swipe-to-deck        swipe up on the bar into the deck, card tapped back, four times
  mini-player              a local video plays, another tab opens, the mini player shows (iPhone only)
  pinch-zoom               pinch out and back in on a page

Pages come from fixtures/ (long.html, video.html), served on port 8777: on corex for Android through adb reverse,
on the Mac for the simulator. clip.mp4 for the video page is made with ffmpeg on first use and not committed. Every
launch uses the demo data (ArdiaDemo), so tabs and settings are the same each run and real data is never touched.

Android (POCO F4, serial c39d2814, on corex)

  The phone with serial g6vcdmxgydjbrga6 is refused. Run on corex, where adb sees the phones.

  1. Lease the phone through agentos: install the build with the agentos install tool (phone f4, the APK path
     below). That lease is what keeps other agents off the phone during the run.
  2. Build the APK if it isn't there: apps/phone/scripts/corex-build <name> <commit> (lab builds are the default,
     and the harness needs a lab build for the app's PAGELAB frame probe). --commit SHA with no --apk builds
     perf-hillclimb-<sha9> that way. Never Gradle on the Mac.
  3. hillclimb android <label> --commit <sha> --apk ~/Developer/ardia-phone-apks/<name>.apk
     It installs the APK, locks portrait (cmd window user-rotation lock 0), builds the repo's uhid touch jar
     (apps/phone/test/phone-runs/touch-jar) to /tmp/perf-hillclimb-touch.jar once, and runs every scenario. MIUI
     refuses adb shell input; the jar's own touchscreen isn't refused, and replays each scenario's taps and swipes at
     fixed offsets, so every run gets the same input at the same times. Per scenario: dumpsys gfxinfo reset, a
     screenrecord, the input, then dumpsys gfxinfo, gfxinfo framestats, logcat PAGELAB lines and /proc/<pid>/stat CPU.
     cold-start and warm-start also keep am start -W (LaunchState, TotalTime, WaitTime).
  4. Two scenarios need agentos tools, because MIUI refuses shell key and multi-touch injection. For each, start the
     window in the background, then do the agentos steps while it records:
       search-tray-type, part typing (25 s window):
         hillclimb android-window <label> search-tray-type typing 25 --fresh &
         wait about 6 s for "window open", then with agentos on f4: tap the bar's New Tab button, type
         "swift concurrency" with the type tool, wait 2 s, tap the Close Search area above the tray (top half of the
         screen); repeat once more.
       pinch-zoom, part main (20 s window):
         hillclimb android-window <label> pinch-zoom main 20 --fresh &
         after "window open", agentos gesture on f4: pinch out [[[500,1200],[200,1200]],[[580,1200],[880,1200]]]
         over 400 ms, wait 1.5 s, pinch in [[[200,1200],[500,1200]],[[880,1200],[580,1200]]], wait 1.5 s; twice.
     Each window rewrites the bundle's summary with its part added.
  5. agentos release f4 when done.

iPhone (iOS Simulator on the Mac, T3 device host mac)

  Simulator timings are not device timings; the bundle says so at the top. Never the owner's physical iPhone.

  1. Build a Release lab simulator app on the Mac at the commit, with your own output and derived-data folders:
       ssh mac 'cd <a checkout at the commit with node_modules and Pods> &&
         ARDIA_APK_DIR=/tmp/perfhc-ios ARDIA_SIM_CACHE=/tmp/perfhc-ios/.sim-native \
         apps/phone/scripts/build-sim-app perfhc-<sha9> --commit <sha>'
     build-sim-app is docs/phone.md's xcodebuild line under scripts/agent/locked xcodebuild, with ARDIA_TEST_BUILD=YES
     and the bundle exported with EXPO_PUBLIC_ARDIA_LAB=true, so the app logs its PAGELAB frame probe.
  2. A simulator of your own: create one (xcrun simctl create PerfHillclimb-iPhone17Pro
     com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro com.apple.CoreSimulator.SimRuntime.iOS-27-0, then boot it),
     then T3's device_list and device_open with hostId mac and its id. device_open returns the agent-device command.
  3. AGENT_DEVICE=<that command> PERF_SIM_UDID=<udid> hillclimb ios <label> --commit <sha> --app /tmp/perfhc-ios/perfhc-<sha9>.app
     Every launch, tap, swipe, pinch, typed key and recording goes through agent-device. ssh to the Mac is used only
     for the fixture server, the app's log stream (PAGELAB lines) and ps for CPU. agent-device's own frame sampling
     works only on devices, so iPhone frame times come from the app's frame probe and the recording's cadence.

Rating a bundle

  Give each rater rater-brief.md and one bundle path, nothing else: not what changed and not earlier scores. One
  rater per platform, each independent. The brief asks for three 1 to 10 scores, an overall score and a ranked list
  of problems with evidence.

When the layout moves

  Android taps are coordinates for a 1080 x 2400 phone in ANDROID_LAYOUT in hillclimb.py: the bar's Tabs, New Tab
  and centre, the deck's focused card and More, the More menu's Settings row, the Close Search area and the sheet's
  grab point. iPhone taps find buttons by accessibility label (Tabs, New Tab, More, Settings, Close Search, the
  "Long Read" card); its swipes are coordinates in points for a 402 x 874 iPhone 17 Pro. When a redesign moves one,
  read the screen with agentos screen (or agent-device snapshot), change the value, and say so in the run's label:
  numbers taken with different input aren't compared.
