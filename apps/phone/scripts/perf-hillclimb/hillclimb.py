import argparse
import calendar
import functools
import hashlib
import http.server
import json
import math
import os
import re
import shlex
import shutil
import statistics
import struct
import subprocess
import sys
import threading
import time
import urllib.request
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2].parent
FIXTURES = HERE / "fixtures"
OUT_ROOT = Path(os.environ.get("PERF_HILLCLIMB_OUT", "/tmp/phone-perf"))
FIXTURE_PORT = 8777
LONG_PAGE = f"http://localhost:{FIXTURE_PORT}/long.html"
VIDEO_PAGE = f"http://localhost:{FIXTURE_PORT}/video.html"
FORBIDDEN_SERIALS = {"g6vcdmxgydjbrga6"}
ANDROID_SERIAL = os.environ.get("PERF_ANDROID_SERIAL", "c39d2814")
ANDROID_PACKAGE = os.environ.get("PERF_ANDROID_PACKAGE", "com.ardia.browser.android.dev")
ANDROID_ACTIVITY = "com.ardia.browser.android.MainActivity"
APK_DIR = Path(os.environ.get("PERF_APK_DIR", str(Path.home() / "Developer/ardia-phone-apks")))
IOS_BUNDLE = "com.ardia.browser.ios"
MAC_HOST = os.environ.get("PERF_MAC_HOST", "mac")
SIM_SET = os.environ.get("PERF_SIM_SET")
SIMCTL = "xcrun simctl" + (f" --set {shlex.quote(SIM_SET)}" if SIM_SET else "")
PHONE_TMP = "/data/local/tmp/perf-hillclimb"

SCENARIOS = [
    ("idle-baseline", "The app resting on a page for 10 s with no input: the CPU and frames it spends doing nothing"),
    ("cold-start", "Cold start: process killed, app launched onto a page, until the first usable frame"),
    ("warm-start", "Warm start: another app brought forward so Ardia goes to the background, then Ardia brought back without a relaunch"),
    ("deck-open-close", "Tap Tabs to open the tab deck, then tap the focused card to close it, five times"),
    ("tab-switch", "Swipe sideways on the bottom bar to switch tabs, three each way"),
    ("page-scroll", "Fling a long page down six times and up three times"),
    ("url-bar-collapse-expand", "Slow drags down and up on a page, which collapse and expand the address bar, four times"),
    ("search-tray-type", "Open the search tray from New Tab, type a query, close it"),
    ("settings-sheet-drag", "From the deck open More, Settings, then drag the Settings sheet down to dismiss it, three times"),
    ("bar-swipe-to-deck", "Swipe up on the bottom bar into the deck, then tap the card back, four times"),
    ("mini-player", "Play a video, switch tab so the mini player shows, then tap the mini player to go back to the video"),
    ("pinch-zoom", "Pinch out and back in on a page"),
]
SCENARIO_NAMES = [name for name, _ in SCENARIOS]

ANDROID_LAYOUT = {
    "tabs": (132, 2275),
    "new_tab": (948, 2275),
    "bar_centre": (474, 2275),
    "focused_card": (573, 1234),
    "deck_more": (953, 151),
    "settings_row": (671, 664),
    "close_search": (540, 600),
    "sheet_grab": (540, 190),
}


def log(message):
    print(f"[hillclimb {time.strftime('%H:%M:%S')}] {message}", flush=True)


def hold(seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        time.sleep(min(0.02, max(0.0, deadline - time.monotonic())))


def run(command, timeout=120, check=False, capture=True, input_text=None):
    result = subprocess.run(command, capture_output=capture, text=True, timeout=timeout, input=input_text)
    if check and result.returncode != 0:
        raise RuntimeError(f"{' '.join(map(str, command))} failed {result.returncode}: {(result.stderr or '')[-600:]}")
    return result


def percentile(values, share):
    if not values:
        return None
    ordered = sorted(values)
    index = min(len(ordered) - 1, max(0, math.ceil(share * len(ordered)) - 1))
    return round(ordered[index], 2)


def frame_stats(durations):
    if not durations:
        return None
    return {
        "frames": len(durations),
        "p50_ms": percentile(durations, 0.5),
        "p90_ms": percentile(durations, 0.9),
        "p95_ms": percentile(durations, 0.95),
        "p99_ms": percentile(durations, 0.99),
        "max_ms": round(max(durations), 2),
        "over_8_3_ms": sum(1 for d in durations if d > 1000 / 120),
        "over_16_7_ms": sum(1 for d in durations if d > 1000 / 60),
        "over_33_ms": sum(1 for d in durations if d > 1000 / 30),
    }


class RefuseRedirects(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def serves_fixture(port):
    opener = urllib.request.build_opener(RefuseRedirects)
    try:
        with opener.open(f"http://127.0.0.1:{port}/long.html", timeout=5) as response:
            return response.status == 200 and response.geturl() == f"http://127.0.0.1:{port}/long.html" and response.read() == (FIXTURES / "long.html").read_bytes()
    except OSError:
        return False


class FixtureServer:
    def __init__(self):
        handler = functools.partial(QuietHandler, directory=str(FIXTURES))
        try:
            self.server = http.server.ThreadingHTTPServer(("127.0.0.1", FIXTURE_PORT), handler)
        except OSError:
            self.server = None
            if not serves_fixture(FIXTURE_PORT):
                raise SystemExit(f"port {FIXTURE_PORT} is taken by something that doesn't serve fixtures/long.html; free it and run again")
            log(f"port {FIXTURE_PORT} already serves the fixtures; reusing it")
            return
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        if self.server:
            self.server.shutdown()
            self.server.server_close()


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


def ensure_video_fixture(directory):
    target = Path(directory) / "silent-clip.mp4"
    if target.exists():
        return target
    run(["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=120",
         "-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo", "-c:v", "libx264", "-pix_fmt", "yuv420p",
         "-preset", "veryfast", "-c:a", "aac", "-shortest", str(target)], timeout=300, check=True)
    return target


SCREENRECORD_MAGIC = b"#VV1NSC0PET1ME2#"


def screenrecord_walls(video):
    data = Path(video).read_bytes()
    at = data.find(SCREENRECORD_MAGIC)
    if at < 0:
        return None
    offset, = struct.unpack_from("<q", data, at + 20)
    count, = struct.unpack_from("<I", data, at + 28)
    stamps = struct.unpack_from("<%dq" % count, data, at + 32)
    return [(stamp + offset) / 1e9 for stamp in stamps]


def video_frames(video, crop=None, moved_points=False):
    chain = (f"crop={crop}," if crop else "") + "showinfo"
    if moved_points:
        width, height = IOS_POINTS
        chain += (f",scale={width}:{height}:flags=area,format=gray,tblend=all_mode=difference,"
                  f"lut=c0='if(gt(val,{IOS_STILL_LEVELS}),255,0)',signalstats,metadata=print:key=lavfi.signalstats.YAVG")
    info = run(["ffmpeg", "-hide_banner", "-i", str(video), "-map", "0:v:0", "-vf", chain, "-fps_mode", "passthrough", "-f", "null", "-"], timeout=900)
    frames = []
    frame_moved = []
    steps_back = []
    last_pts = None
    kept = False
    for line in info.stderr.splitlines():
        match = re.search(r"pts_time:(-?[0-9.]+).*?checksum:([0-9A-Fa-f]+)", line)
        if match:
            pts = float(match.group(1))
            if last_pts is not None and pts < last_pts:
                steps_back.append((last_pts, pts))
            last_pts = pts
            kept = pts >= 0
            if kept:
                frames.append((pts, match.group(2)))
                frame_moved.append(None)
            continue
        share = re.search(r"lavfi\.signalstats\.YAVG=([0-9.]+)", line)
        if share and kept:
            frame_moved[-1] = round(float(share.group(1)) * IOS_POINTS[0] * IOS_POINTS[1] / 255)
    container = re.search(r"Duration: (\d+):(\d+):([0-9.]+)", info.stderr)
    duration = int(container.group(1)) * 3600 + int(container.group(2)) * 60 + float(container.group(3)) if container else None
    if moved_points:
        return frames, duration, frame_moved, steps_back
    return frames, duration


def change_times(frames, times):
    changes = []
    previous = frames[0][1] if frames else None
    for (_, checksum), at in zip(frames[1:], times[1:]):
        if checksum != previous:
            changes.append(at)
        previous = checksum
    return changes


def timeline_break(steps_back, tap_marks, changes):
    if steps_back:
        before, after = steps_back[0]
        more = f", and {len(steps_back) - 1} more time{'s' if len(steps_back) > 2 else ''}" if len(steps_back) > 1 else ""
        return f"the recording's frame timestamps step back from {before:.3f} to {after:.3f} s{more}"
    unmatched = [mark for mark in tap_marks or [] if not any(mark <= at < mark + IOS_TAP_MOTION_WITHIN for at in changes)]
    if unmatched:
        return (f"{len(unmatched)} of {len(tap_marks)} taps have no changed frame within {IOS_TAP_MOTION_WITHIN:g} s after agent-device's stamp for them "
                f"(the first at {unmatched[0]:.3f} s), where a whole recording shows each tap's motion a few hundred ms after it")
    return None


def extract_frames(video, frames_dir, fps):
    staging = frames_dir.with_name(frames_dir.name + ".extracting")
    shutil.rmtree(staging, ignore_errors=True)
    staging.mkdir(parents=True)
    run(["ffmpeg", "-y", "-loglevel", "error", "-i", str(video), "-vf", f"fps={fps}:start_time=0,scale=540:-2",
         "-q:v", "4", str(staging / "%05d.jpg")], timeout=1200, check=True)
    shutil.rmtree(frames_dir, ignore_errors=True)
    staging.rename(frames_dir)
    return len(list(frames_dir.glob("*.jpg")))


def interactions_from(inputs, changes, end, frames=None, settle_gap=0.5, decoded=None):
    results = []
    for index, event in enumerate(inputs):
        bounded = "request_s" in event
        start = event["request_s"] if bounded else event["rec_s"]
        following = inputs[index + 1] if index + 1 < len(inputs) else None
        limit = (following.get("request_s", following["rec_s"]) if following else end)
        moving = [at for at in changes if start <= at < limit]
        onset = moving[0] if moving else None
        settled_at = None
        for at, after in zip(moving, moving[1:] + [limit]):
            if after - at >= settle_gap:
                settled_at = at
                break
        entry = {**event, "settled_before_next_input": settled_at is not None}
        if bounded:
            entry["response_ms"] = None
            entry["response_note"] = (f"unmeasured: the simulator took this {event['kind']} somewhere in the {round((event['rec_s'] - event['request_s']) * 1000)} ms it is bounded to; "
                                      "motion is timed from its first changed frame")
            moving_at_request = any(start - settle_gap < at < start for at in changes)
            began_after_return = onset is not None and onset > event["rec_s"] + settle_gap
            if moving_at_request or began_after_return:
                entry["motion_note"] = ("the screen was still moving at the start of this input's bound, so this motion can't be told from earlier motion" if moving_at_request
                                        else "no motion began within half a second after this input's bound, so later motion isn't credited to it")
                onset, settled_at = None, None
                entry["settled_before_next_input"] = False
            entry["settle_ms"] = None
            entry["settle_from"] = "not timed from the input on the simulator; see motion_ms"
        else:
            entry["response_ms"] = round((onset - start) * 1000) if onset is not None else None
            entry["settle_ms"] = round((settled_at - start) * 1000) if settled_at is not None else None
            entry["settle_from"] = "the input"
        entry["motion_onset_s"] = round(onset, 3) if onset is not None else None
        entry["motion_ms"] = round((settled_at - onset) * 1000) if settled_at is not None and onset is not None else None
        if settled_at is not None:
            in_span = lambda at: start <= at <= settled_at
        else:
            in_span = lambda at: start <= at < limit
        if frames is not None:
            entry["frames"] = frame_stats([duration for at, duration in frames if in_span(at)])
        else:
            shown = [at for at in (moving if decoded is None else decoded) if onset is not None and onset <= at < limit]
            cadence = [round((b - a) * 1000, 2) for a, b in zip(shown, shown[1:]) if in_span(b)]
            entry["recording_cadence"] = frame_stats(cadence)
        results.append(entry)
    return results


def recording_analysis(video, frames_dir, fps, walls=None, epoch0=None, inputs_epoch=None, frames_epoch=None, window_end_epoch=None, moved_points=False, tap_marks=None):
    if not video.exists() or video.stat().st_size == 0:
        return {"error": "no recording"}
    steps_back = []
    if moved_points:
        frames, container, moved, steps_back = video_frames(video, moved_points=True)
    else:
        frames, container = video_frames(video)
    if not frames:
        return {"error": "no frames decoded"}
    times = [at - frames[0][0] for at, _ in frames]
    clock = "pts"
    timing_note = None
    if walls is not None:
        if len(walls) == len(frames):
            times = [wall - walls[0] for wall in walls]
            epoch0 = walls[0]
            clock = "screenrecord frame stamps (phone clock)"
        else:
            epoch0 = None
            timing_note = f"input timing unavailable: the recording carries {len(walls)} frame stamps for {len(frames)} decoded frames"
    elif walls is None and epoch0 is None and inputs_epoch is not None:
        timing_note = "input timing unavailable: the recording couldn't be placed on the clock the inputs use"
    change_rule = "any change to a frame's pixels"
    if moved_points:
        if None in moved[1:]:
            return {"error": f"no moved-point count for {moved[1:].count(None)} of {len(frames) - 1} frame steps"}
        changes = [at for count, at in zip(moved[1:], times[1:]) if count >= IOS_MOVED_POINTS]
        change_rule = (f"a frame changes when at least {IOS_MOVED_POINTS} points of the {IOS_POINTS[0]} x {IOS_POINTS[1]} screen move more than {IOS_STILL_LEVELS} of 255 grey levels "
                       "from the frame before; the deck's drifting backdrop, the simulator's encoder noise and stray few-point flickers stay under that, so they read as still")
    else:
        changes = change_times(frames, times)
    broken = timeline_break(steps_back, tap_marks, changes) if moved_points else None
    if broken:
        epoch0 = None
        timing_note = f"input timing unavailable: {broken}, so the timeline isn't whole and its inputs are left untimed"
    covered = times[-1]
    window_end = window_end_epoch - epoch0 if epoch0 is not None and window_end_epoch else None
    end = max(covered, window_end) if window_end is not None else covered
    extracted = extract_frames(video, frames_dir, fps)
    intervals = [round((b - a) * 1000, 2) for a, b in zip(changes, changes[1:]) if (b - a) < 0.25]
    result = {
        "timeline": f"seconds from the recording's first frame, by {clock}",
        "recording_first_frame_epoch": round(epoch0, 3) if epoch0 is not None else None,
        "container_duration_s": round(container, 3) if container is not None else None,
        "last_frame_s": round(times[-1], 3),
        "window_end_s": round(window_end, 3) if window_end is not None else None,
        "recording_note": "the recorder writes a frame only when the screen changes, so a still ending isn't in the file; window_end_s is used as the end of the last stillness only when the recorder was still running then",
        "change_rule": change_rule,
        "timeline_whole": broken is None if moved_points else None,
        "frames_in_recording": len(frames),
        "changed_frames": len(changes),
        "frames_extracted": extracted,
        "frames_fps": fps,
        "frame_file_time": f"frame n is at (n - 1) / {fps} s on this timeline",
        "change_cadence_while_moving": frame_stats(intervals),
    }
    if timing_note:
        result["input_timing"] = timing_note
    if epoch0 is not None and inputs_epoch is not None:
        inputs = []
        for event in inputs_epoch:
            entry = {"kind": event["kind"], "rec_s": round(event["epoch"] - epoch0, 3)}
            if event.get("request_epoch") is not None:
                entry["request_s"] = round(event["request_epoch"] - epoch0, 3)
            inputs.append(entry)
        frame_times = [(at - epoch0, duration) for at, duration in frames_epoch] if frames_epoch is not None else None
        result["inputs"] = interactions_from(inputs, changes, end, frame_times, decoded=times[1:] if moved_points else None)
    return result


def parse_gfxinfo(text):
    out = {}
    patterns = {
        "total_frames": r"Total frames rendered:\s*(\d+)",
        "janky_frames": r"Janky frames:\s*(\d+)",
        "janky_percent": r"Janky frames:\s*\d+\s*\(([0-9.]+)%\)",
        "p50_ms": r"50th percentile:\s*(\d+)ms",
        "p90_ms": r"90th percentile:\s*(\d+)ms",
        "p95_ms": r"95th percentile:\s*(\d+)ms",
        "p99_ms": r"99th percentile:\s*(\d+)ms",
        "missed_vsync": r"Number Missed Vsync:\s*(\d+)",
        "high_input_latency": r"Number High input latency:\s*(\d+)",
        "slow_ui_thread": r"Number Slow UI thread:\s*(\d+)",
        "slow_bitmap_uploads": r"Number Slow bitmap uploads:\s*(\d+)",
        "slow_draw_commands": r"Number Slow issue draw commands:\s*(\d+)",
        "frame_deadline_missed": r"Number Frame deadline missed:\s*(\d+)",
        "gpu_p50_ms": r"50th gpu percentile:\s*(\d+)ms",
        "gpu_p90_ms": r"90th gpu percentile:\s*(\d+)ms",
        "gpu_p99_ms": r"99th gpu percentile:\s*(\d+)ms",
    }
    head = text.split("Profile data in ms:")[0]
    if re.search(r"Total frames rendered:\s*0\b", head):
        return {"total_frames": 0, "note": "no frames were drawn in the window"}
    for key, pattern in patterns.items():
        match = re.search(pattern, head)
        if match:
            out[key] = float(match.group(1)) if "." in match.group(1) else int(match.group(1))
    histogram = re.search(r"^HISTOGRAM:(.*)$", head, re.M)
    if histogram:
        buckets = [(int(ms), int(count)) for ms, count in re.findall(r"(\d+)ms=(\d+)", histogram.group(1))]
        out["over_8_3_ms"] = sum(count for ms, count in buckets if ms >= 9)
        out["over_16_7_ms"] = sum(count for ms, count in buckets if ms >= 17)
        out["over_33_ms"] = sum(count for ms, count in buckets if ms >= 34)
    return out


def framestats_rows(text):
    rows = []
    for block in re.findall(r"---PROFILEDATA---\n(.*?)---PROFILEDATA---", text, re.S):
        lines = [line for line in block.strip().splitlines() if line.strip()]
        if not lines:
            continue
        header = lines[0].rstrip(",").split(",")
        try:
            flags = header.index("Flags")
            start = header.index("IntendedVsync")
            end = header.index("FrameCompleted")
        except ValueError:
            continue
        for row in lines[1:]:
            cells = row.rstrip(",").split(",")
            if len(cells) <= end or cells[flags] != "0":
                continue
            rows.append((int(cells[start]), (int(cells[end]) - int(cells[start])) / 1e6))
    return rows


def parse_framestats(text):
    return frame_stats([duration for _, duration in framestats_rows(text)])


class FramePoller:
    BUFFER = 120

    def __init__(self, android):
        self.android = android
        self.rows = {}
        self.polls = 0
        self.failed = 0
        self.gaps = 0
        self.newest = None
        self.stopping = threading.Event()
        self.thread = threading.Thread(target=self.loop, daemon=True)

    def take(self, rows):
        if rows and self.newest is not None and len(rows) >= self.BUFFER - 2 and min(intended for intended, _ in rows) > self.newest:
            self.gaps += 1
        for intended, duration in rows:
            self.rows[intended] = duration
        if rows:
            self.newest = max(self.newest or 0, max(intended for intended, _ in rows))

    def loop(self):
        while not self.stopping.is_set():
            self.polls += 1
            try:
                self.take(framestats_rows(self.android.shell(f"dumpsys gfxinfo {ANDROID_PACKAGE} framestats", timeout=20)))
            except Exception:
                self.failed += 1
            self.stopping.wait(0.3)

    def coverage(self):
        return {"polls": self.polls, "failed_polls": self.failed, "possible_gaps": self.gaps,
                "meaning": "best effort: framestats keeps about 120 frames, so a poll that found a full buffer newer than everything already read may have missed frames between them; gfxinfo's window totals don't depend on polling"}

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *problem):
        self.stopping.set()
        self.thread.join(timeout=30)
        return False


def parse_pagelab(text):
    interactions = []
    times = []
    other = []
    for line in text.splitlines():
        found = re.search(r"PAGELAB (?![(:])", line)
        if not found:
            continue
        body = line[found.start():]
        perf = re.match(r"PAGELAB perf (.+?) (\d+)ms \| js (\d+) frames p50 ([0-9.]+) p90 ([0-9.]+) max ([0-9.]+) slow (\d+) \| (ui (\d+) frames p50 ([0-9.]+) p90 ([0-9.]+) max ([0-9.]+) slow (\d+)|ui unmeasured) \| renders (\d+)", body)
        if perf:
            entry = {"interaction": perf.group(1), "window_ms": int(perf.group(2)),
                     "js": {"frames": int(perf.group(3)), "p50_ms": float(perf.group(4)), "p90_ms": float(perf.group(5)), "max_ms": float(perf.group(6)), "slow": int(perf.group(7))},
                     "renders": int(perf.group(14))}
            if perf.group(9):
                entry["ui"] = {"frames": int(perf.group(9)), "p50_ms": float(perf.group(10)), "p90_ms": float(perf.group(11)), "max_ms": float(perf.group(12)), "slow": int(perf.group(13))}
            interactions.append(entry)
        elif body.startswith("PAGELAB time "):
            times.append(body[len("PAGELAB time "):])
        elif body.startswith("PAGELAB perf"):
            other.append(body)
        elif "deck shown" in body or "search" in body or "launch" in body.lower():
            other.append(body)
    return {"interactions": interactions, "timing_marks": times[:200], "lines": other[:200]}


def apk_package(apk):
    sdk = Path(os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT") or Path.home() / "Android/Sdk")
    tools = sorted((sdk / "build-tools").glob("*/aapt2"), key=lambda path: [int(part) if part.isdigit() else 0 for part in path.parent.name.split(".")])
    for tool in reversed(tools):
        try:
            found = run([str(tool), "dump", "packagename", str(apk)], timeout=60)
        except (OSError, subprocess.TimeoutExpired):
            continue
        if found.returncode == 0 and found.stdout.strip():
            return found.stdout.strip()
    return None


class Android:
    def __init__(self, label, serial):
        if serial in FORBIDDEN_SERIALS:
            raise SystemExit(f"phone {serial} is off limits for this harness")
        self.serial = serial
        self.out = OUT_ROOT / "android" / label
        self.out.mkdir(parents=True, exist_ok=True)

    def adb(self, *args, timeout=60, check=False):
        return run(["adb", "-s", self.serial, *args], timeout=timeout, check=check)

    def shell(self, command, timeout=60):
        return self.adb("shell", command, timeout=timeout).stdout

    def prepare_device(self):
        state = self.adb("get-state").stdout.strip()
        if state != "device":
            raise SystemExit(f"phone {self.serial} is not attached ({state})")
        self.shell(f"mkdir -p {PHONE_TMP}")
        jar = Path(os.environ.get("PERF_TOUCH_JAR", "/tmp/perf-hillclimb-touch.jar"))
        if not jar.exists():
            env = dict(os.environ, ANDROID_HOME=os.environ.get("ANDROID_HOME", str(Path.home() / "Android/Sdk")))
            subprocess.run([str(ROOT / "apps/phone/test/phone-runs/touch-jar/build.sh"), str(jar)], check=True, env=env, timeout=300)
        self.adb("push", str(jar), f"{PHONE_TMP}/ardia-touch.jar", check=True)
        self.adb("reverse", f"tcp:{FIXTURE_PORT}", f"tcp:{FIXTURE_PORT}", check=True)
        self.lock_portrait()
        scale = self.shell("settings get global animator_duration_scale").strip()
        refresh = re.search(r"renderFrameRate ([0-9.]+)", self.shell("dumpsys display | grep -m1 renderFrameRate"))
        props = {key: self.shell(f"getprop {key}").strip() for key in ("ro.product.model", "ro.build.version.release", "ro.product.device")}
        return {"serial": self.serial, "animator_duration_scale": scale, "refresh_rate_hz": float(refresh.group(1)) if refresh else None, **props}

    def lock_portrait(self):
        for _ in range(10):
            self.shell("cmd window user-rotation lock 0")
            if "ROTATION_0" in self.shell("dumpsys window displays | grep -m1 -o 'mRotation=ROTATION_[0-9]*'"):
                return
            hold(0.5)
        raise RuntimeError("the phone stays out of portrait")

    def install(self, apk):
        package = apk_package(apk)
        if package is None:
            raise SystemExit(f"couldn't read {apk}'s package with any aapt2 in the Android SDK's build-tools, so it may not be "
                             f"{ANDROID_PACKAGE}, the lab app the harness measures. Install build-tools, or set ANDROID_HOME to an SDK that has them.")
        if package != ANDROID_PACKAGE:
            raise SystemExit(f"{apk} installs {package}, but the harness launches and measures {ANDROID_PACKAGE}. "
                             "Lab builds (corex-build's default) are com.ardia.browser.android.dev and take the ArdiaDemo launch; "
                             "a release or store build ignores ArdiaDemo and opens onboarding, so it can't be measured here.")
        log(f"installing {apk}")
        self.adb("install", "-r", "-d", str(apk), timeout=300, check=True)

    def launch(self, url=LONG_PAGE, extra=(), cold=True):
        args = ["am", "start", "-W"] + (["-S"] if cold else []) + ["-n", f"{ANDROID_PACKAGE}/{ANDROID_ACTIVITY}", "--ez", "ArdiaDemo", "true"]
        if url:
            args += ["--es", "BrowseOpen", url]
        args += list(extra)
        return self.shell(" ".join(shlex.quote(a) for a in args), timeout=60)

    def touch(self, steps, folder):
        lines = []
        for at, action, *args in steps:
            if action == "tap":
                x, y = ANDROID_LAYOUT[args[0]] if isinstance(args[0], str) else args[:2]
                lines.append(f"{int(at)} tap {x} {y}")
            else:
                lines.append(f"{int(at)} swipe {' '.join(str(int(v)) for v in args)}")
        self.lock_portrait()
        schedule = folder / "touch-schedule.txt"
        schedule.write_text("\n".join(lines) + "\n")
        self.adb("push", str(schedule), f"{PHONE_TMP}/schedule.txt", check=True)
        span = max(int(step[0]) for step in steps) / 1000 + 30
        result = self.adb("shell", f"CLASSPATH={PHONE_TMP}/ardia-touch.jar app_process /system/bin agentd.ArdiaTouch {PHONE_TMP}/schedule.txt", timeout=span)
        (folder / "touch-output.txt").write_text(result.stdout + result.stderr)
        if "done" not in result.stdout:
            raise RuntimeError(f"touch jar failed: {(result.stdout + result.stderr)[-400:]}")

    def pid(self):
        return self.shell(f"pidof {ANDROID_PACKAGE}").strip().split(" ")[0]

    def cpu_ticks(self, pid=None):
        pid = pid or self.pid()
        if not pid:
            return None, None
        stat = self.shell(f"cat /proc/{pid}/stat").split()
        try:
            return pid, int(stat[13]) + int(stat[14])
        except (IndexError, ValueError):
            return pid, None

    def memory_tree(self):
        listing = self.shell("ps -A -o PID,NAME")
        members = []
        for line in listing.splitlines()[1:]:
            parts = line.split()
            if len(parts) < 2:
                continue
            pid, name = parts[0], parts[1]
            if name.startswith(ANDROID_PACKAGE) or ("webview" in name and "sandboxed_process" in name):
                text = self.shell(f"dumpsys meminfo {pid}", timeout=60)
                found = re.search(r"TOTAL PSS:\s*(\d+)", text) or re.search(r"^\s*TOTAL\s+(\d+)", text, re.M)
                if found:
                    members.append({"pid": int(pid), "name": name, "pss_mb": round(int(found.group(1)) / 1024, 1)})
        return {"unit": "MB", "measure": "PSS from dumpsys meminfo",
                "scope": "the app's processes plus every WebView renderer (sandboxed_process) running; the app is the only foreground WebView client during the run",
                "total_mb": round(sum(member["pss_mb"] for member in members), 1), "processes": members}

    def clock_offset(self):
        tag = f"perfhc-clock-{time.time_ns()}"
        self.shell(f"log -t PERFHC {tag}")
        epoch = self.adb("logcat", "-d", "-v", "epoch", "-s", "PERFHC:I").stdout
        monotonic = self.adb("logcat", "-d", "-v", "monotonic", "-s", "PERFHC:I").stdout

        def stamp(text):
            for line in text.splitlines():
                if tag in line:
                    return float(line.split()[0])
            return None
        at_epoch, at_monotonic = stamp(epoch), stamp(monotonic)
        return at_epoch - at_monotonic if at_epoch is not None and at_monotonic is not None else None

    def window_inputs(self, logcat):
        inputs = []
        for line in logcat.splitlines():
            fields = line.split()
            if not fields:
                continue
            try:
                at = float(fields[0])
            except ValueError:
                continue
            if "MIUIInput" in line and "publisher action=0x0," in line and f"{ANDROID_PACKAGE}/" in line:
                inputs.append({"kind": "touch down", "epoch": at})
            elif "START u0" in line and f"cmp={ANDROID_PACKAGE}/" in line:
                inputs.append({"kind": "launch", "epoch": at})
            else:
                typed = re.search(r"PAGELAB search local (\d+)", line)
                if typed:
                    inputs.append({"kind": "keystroke received by the app", "epoch": at - int(typed.group(1)) / 1000})
        inputs.sort(key=lambda event: event["epoch"])
        return inputs

    def start_recording(self, name):
        remote = f"/sdcard/perf-hillclimb-{name}.mp4"
        self.shell(f"rm -f {remote}")
        process = subprocess.Popen(["adb", "-s", self.serial, "shell", "screenrecord", "--bit-rate", "20000000", "--time-limit", "170", remote], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        hold(1.2)
        return process, remote

    def stop_recording(self, handle, local):
        process, remote = handle
        still_recording = process.poll() is None
        self.shell("pkill -INT screenrecord")
        try:
            process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            process.kill()
        hold(1.0)
        partial = local.with_name(local.name + ".partial")
        partial.unlink(missing_ok=True)
        try:
            self.adb("pull", remote, str(partial), timeout=120, check=True)
            partial.replace(local)
        finally:
            partial.unlink(missing_ok=True)
            self.shell(f"rm -f {remote}")
        return still_recording

    def window(self, name, part, action, settle=1.2, launches=False):
        folder = self.out / name
        folder.mkdir(parents=True, exist_ok=True)
        self.lock_portrait()
        self.adb("logcat", "-c")
        self.shell(f"dumpsys gfxinfo {ANDROID_PACKAGE} reset")
        offset = self.clock_offset()
        handle = None
        error = None
        (folder / f"{part}.mp4").unlink(missing_ok=True)
        result = {"part": part, "captured": time.strftime("%Y-%m-%dT%H:%M:%S"), "capture_id": uuid.uuid4().hex, "recording": f"{name}/{part}.mp4"}
        try:
            handle = self.start_recording(f"{name}-{part}")
            with FramePoller(self) as poller:
                pid_before, cpu_before = self.cpu_ticks()
                started = time.time()
                try:
                    action(folder)
                except Exception as problem:
                    error = f"{type(problem).__name__}: {problem}"
                hold(settle)
                elapsed = time.time() - started
                self.shell("log -t PERFHC window-end")
                pid_after, cpu_after = self.cpu_ticks()
            if cpu_after is not None and cpu_before is not None and pid_before == pid_after:
                cpu_ms = (cpu_after - cpu_before) * 10
                cpu_scope = "the app process over the window"
            elif cpu_after is not None and launches:
                cpu_ms = cpu_after * 10
                cpu_scope = "the new app process from its launch inside the window to the window's end"
            else:
                cpu_ms, cpu_scope = None, "the app process changed during the window"
            result.update({"input_span_s": round(elapsed, 2), "app_cpu_ms": cpu_ms, "app_cpu_scope": cpu_scope,
                           "app_cpu_percent_of_one_core": round(cpu_ms / (elapsed * 10), 1) if cpu_ms is not None else None})
            gfx = self.shell(f"dumpsys gfxinfo {ANDROID_PACKAGE}", timeout=60)
            framestats = self.shell(f"dumpsys gfxinfo {ANDROID_PACKAGE} framestats", timeout=60)
            poller.take(framestats_rows(framestats))
            result["frame_timeline_coverage"] = poller.coverage()
            (folder / f"{part}-gfxinfo.txt").write_text(gfx)
            (folder / f"{part}-framestats.txt").write_text(framestats)
            result["gfxinfo"] = parse_gfxinfo(gfx)
            if offset is not None:
                timeline = sorted((intended / 1e9 + offset, duration) for intended, duration in poller.rows.items())
                (folder / f"{part}-frames.json").write_text(json.dumps({"clock": "epoch seconds on the phone (framestats IntendedVsync, CLOCK_MONOTONIC, moved to epoch through one logcat line read in both clocks)", "frames": timeline}))
                result["frame_timeline"] = f"{name}/{part}-frames.json"
                result["frame_timeline_frames"] = len(timeline)
                result["frames_whole_window"] = frame_stats([duration for _, duration in timeline])
        except Exception as problem:
            error = (error + "; " if error else "") + f"{type(problem).__name__}: {problem}"
        finally:
            if handle is None:
                result["recording"] = None
                result["recording_failed"] = True
                error = (error + "; " if error else "") + "the recording never started"
            if handle is not None:
                local = folder / f"{part}.mp4"
                local.unlink(missing_ok=True)
                try:
                    result["recorder_covered_window_end"] = self.stop_recording(handle, local)
                except Exception as problem:
                    error = (error + "; " if error else "") + f"recording stop or transfer failed: {problem}"
                    result["recording"] = None
                    result["recording_failed"] = True
        logcat = self.adb("logcat", "-d", "-v", "epoch", "-b", "all", timeout=90).stdout
        kept = "\n".join(line for line in logcat.splitlines() if any(key in line for key in ("PAGELAB", "MIUIInput", "START u0", "AndroidRuntime", "ReactNativeJS", "PERFHC")) and ("MIUIInput" not in line or f"{ANDROID_PACKAGE}/" in line))
        window_end = [float(line.split()[0]) for line in kept.splitlines() if "window-end" in line and line.split()[0].replace(".", "", 1).isdigit()]
        result["window_end_epoch"] = window_end[-1] if window_end else None
        (folder / f"{part}-logcat.txt").write_text(kept)
        result["pagelab"] = parse_pagelab(kept)
        result["inputs_epoch"] = self.window_inputs(kept)
        result["error"] = error
        return result

    def ready_on_page(self, url=LONG_PAGE):
        self.lock_portrait()
        self.launch(url)
        hold(4.0)

    def ready_in_deck(self):
        self.ready_on_page()
        folder = self.out / "_setup"
        folder.mkdir(exist_ok=True)
        self.touch([(0, "tap", "tabs")], folder)
        hold(1.5)

    def scenario(self, name):
        layout = ANDROID_LAYOUT
        if name == "cold-start":
            parts = []
            for attempt in range(1, 4):
                self.shell(f"am force-stop {ANDROID_PACKAGE}")
                hold(2.0)
                launched = {}

                def act(folder, launched=launched):
                    launched["text"] = self.launch()
                    hold(4.0)
                part = self.window(name, f"run{attempt}", act, launches=True)
                part["am_start"] = am_start_fields(launched.get("text", ""))
                parts.append(part)
            return parts
        if name == "warm-start":
            self.ready_on_page()
            parts = []
            for attempt in range(1, 4):
                self.shell("am start -a android.intent.action.MAIN -c android.intent.category.HOME")
                hold(2.5)
                launched = {}

                def act(folder, launched=launched):
                    launched["text"] = self.shell(f"am start -W -n {ANDROID_PACKAGE}/{ANDROID_ACTIVITY}")
                    hold(2.5)
                part = self.window(name, f"run{attempt}", act)
                part["am_start"] = am_start_fields(launched.get("text", ""))
                parts.append(part)
            return parts
        if name == "idle-baseline":
            self.ready_on_page()
            hold(2.0)
            return [self.window(name, "main", lambda folder: hold(10.0), settle=0.0)]
        if name == "deck-open-close":
            self.ready_on_page()
            steps = []
            for i in range(5):
                steps += [(i * 3200, "tap", "tabs"), (i * 3200 + 1600, "tap", "focused_card")]
            return [self.window(name, "main", lambda folder: self.touch(steps, folder))]
        if name == "tab-switch":
            self.ready_on_page()
            x, y = layout["bar_centre"]
            steps = []
            for i in range(3):
                steps.append((i * 1600, "swipe", 300, y, 850, y, 220))
            for i in range(3):
                steps.append((4800 + i * 1600, "swipe", 850, y, 300, y, 220))
            return [self.window(name, "main", lambda folder: self.touch(steps, folder))]
        if name == "page-scroll":
            self.ready_on_page()
            steps = [(i * 1100, "swipe", 540, 1900, 540, 500, 110) for i in range(6)]
            steps += [(6600 + i * 1100, "swipe", 540, 600, 540, 2000, 110) for i in range(3)]
            return [self.window(name, "main", lambda folder: self.touch(steps, folder), settle=3.5)]
        if name == "url-bar-collapse-expand":
            self.ready_on_page()
            steps = []
            for i in range(4):
                steps += [(i * 3000, "swipe", 540, 1700, 540, 1150, 450), (i * 3000 + 1500, "swipe", 540, 1150, 540, 1550, 450)]
            return [self.window(name, "main", lambda folder: self.touch(steps, folder))]
        if name == "search-tray-type":
            self.ready_on_page()
            steps = []
            for i in range(4):
                steps += [(i * 3600, "tap", "new_tab"), (i * 3600 + 1800, "tap", "close_search")]
            part = self.window(name, "open-close", lambda folder: self.touch(steps, folder))
            part["note"] = "typing is the agentos runbook step (android-window search-tray-type typing); MIUI refuses shell key injection"
            return [part]
        if name == "settings-sheet-drag":
            self.ready_in_deck()
            gx, gy = layout["sheet_grab"]
            steps = []
            for i in range(3):
                steps += [(i * 4800, "tap", "deck_more"), (i * 4800 + 1000, "tap", "settings_row"), (i * 4800 + 2800, "swipe", gx, gy, gx, 2000, 350)]
            return [self.window(name, "main", lambda folder: self.touch(steps, folder))]
        if name == "bar-swipe-to-deck":
            self.ready_on_page()
            x, y = layout["bar_centre"]
            steps = []
            for i in range(4):
                steps += [(i * 3400, "swipe", x, y, x, 1300, 260), (i * 3400 + 1700, "tap", "focused_card")]
            return [self.window(name, "main", lambda folder: self.touch(steps, folder))]
        if name == "mini-player":
            return [{"part": "main", "skipped": "Android has no mini player at this commit; it is an iPhone feature (docs/phone.md, mini_player_* counts are iPhone only)"}]
        if name == "pinch-zoom":
            return [{"part": "main", "skipped": "two-finger input on the F4 is the agentos gesture runbook step (android-window pinch-zoom main)"}]
        raise SystemExit(f"unknown scenario {name}")


def am_start_fields(text):
    fields = {}
    for key in ("LaunchState", "TotalTime", "WaitTime"):
        match = re.search(rf"{key}: (\S+)", text)
        if match:
            fields[key] = int(match.group(1)) if match.group(1).isdigit() else match.group(1)
    return fields


class IPhone:
    def __init__(self, label):
        self.agent = os.environ.get("AGENT_DEVICE")
        self.udid = os.environ.get("PERF_SIM_UDID")
        if not self.agent or not self.udid:
            raise SystemExit("set AGENT_DEVICE to the command T3's device_open returned and PERF_SIM_UDID to its simulator")
        self.out = OUT_ROOT / "ios" / label
        self.out.mkdir(parents=True, exist_ok=True)
        self.log_process = None
        self.window_inputs = None
        self.mac_offset = 0.0
        self.points = {}

    def ad(self, *args, timeout=120):
        result = run([self.agent, *map(str, args)], timeout=timeout)
        if result.returncode != 0:
            raise RuntimeError(f"agent-device {' '.join(map(str, args))}: {(result.stdout + result.stderr)[-500:]}")
        return result.stdout

    def mac(self, command, timeout=120):
        return run(["ssh", MAC_HOST, "bash", "-lc", shlex.quote(command)], timeout=timeout)

    def prepare_device(self):
        self.mac("mkdir -p /tmp/perf-hillclimb-fixtures")
        run(["scp", "-q", "-r", f"{FIXTURES}/.", f"{MAC_HOST}:/tmp/perf-hillclimb-fixtures/"], timeout=300, check=True)
        self.mac(f"cd /tmp/perf-hillclimb-fixtures && (lsof -iTCP:{FIXTURE_PORT} -sTCP:LISTEN >/dev/null || (nohup python3 -m http.server {FIXTURE_PORT} --bind 127.0.0.1 >/tmp/perf-hillclimb-http.log 2>&1 &)); sleep 1")
        served = self.mac(f"curl -s -o /dev/null -w %{{http_code}} {LONG_PAGE}").stdout.strip()
        if served != "200":
            raise SystemExit(f"fixture server on {MAC_HOST} answered {served}")
        info = self.mac(f"{SIMCTL} list devices | grep {self.udid}").stdout.strip()
        if not info:
            raise SystemExit(f"no simulator {self.udid} in {SIM_SET or 'the default device set'} on {MAC_HOST}; check PERF_SIM_UDID and PERF_SIM_SET")
        return {"simulator": info, "udid": self.udid, "host": MAC_HOST,
                "warning": "iOS Simulator on a Mac: frame pacing, GPU cost (glass, blur), touch latency, thermal behaviour and launch on real storage do not carry over to an iPhone. Animation lengths and the app's own JavaScript and layout work do."}

    def install(self, app_path):
        log(f"installing {app_path} on {self.udid}")
        self.ad("install", IOS_BUNDLE, app_path, timeout=480)

    def mac_time(self):
        text = self.mac("python3 -c 'import time; print(repr(time.time()))'").stdout.strip()
        return float(text) - time.time()

    def launch(self, url=LONG_PAGE):
        args = ["open", IOS_BUNDLE, "--relaunch", "--launch-args", "-ArdiaDemo", "--launch-args", "YES"]
        if url:
            args += ["--launch-args", "-BrowseOpen", "--launch-args", url]
        started = time.time()
        self.note_input("launch", started)
        self.ad(*args, timeout=120)
        return round((time.time() - started) * 1000)

    def note_input(self, kind, corex_time, request_time=None):
        if self.window_inputs is not None:
            event = {"kind": kind, "epoch": corex_time + self.mac_offset}
            if request_time is not None:
                event["request_epoch"] = request_time + self.mac_offset
            self.window_inputs.append(event)

    def gesture(self, *args):
        requested = time.time()
        self.ad("gesture", *args)
        self.note_input("gesture", time.time(), requested)

    def app_pid(self):
        text = self.mac(f"pgrep -f '{self.udid}/data/Containers/Bundle/Application/[^ ]*[.]app/Ardia( |$)' | head -1").stdout.strip()
        return text or None

    def cpu_seconds(self, pid):
        if not pid:
            return None
        text = self.mac(f"ps -o time= -p {pid}").stdout.strip()
        match = re.match(r"(?:(\d+):)?(\d+):([0-9.]+)", text)
        if not match:
            return None
        hours = int(match.group(1) or 0)
        return hours * 3600 + int(match.group(2)) * 60 + float(match.group(3))

    def memory(self):
        script = (f"launchd=$(pgrep -f 'launchd_sim .*{self.udid}' | head -1); "
                  "ps -A -o pid=,ppid=,rss=,comm=")
        listing = self.mac(script + f"; echo LAUNCHD $(pgrep -f 'launchd_sim .*{self.udid}' | head -1)").stdout
        launchd = re.search(r"LAUNCHD (\d+)", listing)
        rows = []
        for line in listing.splitlines():
            parts = line.split(None, 3)
            if len(parts) == 4 and parts[0].isdigit():
                rows.append((int(parts[0]), int(parts[1]), int(parts[2]), parts[3]))
        children = {}
        for pid, ppid, rss, command in rows:
            children.setdefault(ppid, []).append((pid, rss, command))
        members = []
        stack = [int(launchd.group(1))] if launchd else []
        while stack:
            parent = stack.pop()
            for pid, rss, command in children.get(parent, []):
                stack.append(pid)
                if ("/data/Containers/Bundle/Application/" in command and "AgentDeviceRunner" not in command) or "com.apple.WebKit" in command:
                    members.append({"pid": pid, "name": command.rsplit("/", 1)[-1], "rss_mb": round(rss / 1024, 1)})
        return {"unit": "MB", "measure": "resident size (ps rss) on the Mac",
                "scope": "the Ardia app, its extensions and every WebKit process (WebContent, Networking, GPU) in this simulator, which runs no other app",
                "total_mb": round(sum(member["rss_mb"] for member in members), 1), "processes": members}

    def start_logs(self, path):
        command = f"{SIMCTL} spawn {self.udid} log stream --style compact --level info --predicate 'eventMessage CONTAINS \"PAGELAB\" OR eventMessage CONTAINS \"ARDIA build\"'"
        handle = open(path, "w")
        self.log_process = subprocess.Popen(["ssh", MAC_HOST, "bash", "-lc", shlex.quote(command)], stdout=handle, stderr=subprocess.STDOUT)
        hold(1.5)
        return handle

    def stop_logs(self, handle):
        if self.log_process:
            self.log_process.terminate()
            try:
                self.log_process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.log_process.kill()
            self.mac(f"pkill -f 'spawn {self.udid} log stream' || true")
            self.log_process = None
        handle.close()

    def flip_status_bar(self, clock_text):
        text = self.mac(f"python3 -c 'import time; print(repr(time.time()))'; {SIMCTL} status_bar {self.udid} override --time '{clock_text}'; python3 -c 'import time; print(repr(time.time()))'").stdout.split()
        values = [float(value) for value in text if re.match(r"^[0-9.]+$", value)]
        return (values[0] + values[-1]) / 2 if len(values) >= 2 else None

    def window(self, name, part, action, settle=1.2, launches=False):
        folder = self.out / name
        folder.mkdir(parents=True, exist_ok=True)
        video = folder / f"{part}.mp4"
        self.mac_offset = self.mac_time()
        self.mac(f"{SIMCTL} status_bar {self.udid} override --time '9:41'")
        result = {"part": part, "captured": time.strftime("%Y-%m-%dT%H:%M:%S"), "capture_id": uuid.uuid4().hex, "recording": f"{name}/{part}.mp4"}
        error = None
        logs = None
        recording = False
        self.window_inputs = []
        video.unlink(missing_ok=True)
        video.with_name(f"{part}.gesture-telemetry.json").unlink(missing_ok=True)
        try:
            logs = self.start_logs(folder / f"{part}-log.txt")
            requested = time.time()
            self.ad("record", "start", str(video), "--scope", "device", "--hide-touches")
            result["record_start_epochs"] = [requested + self.mac_offset, time.time() + self.mac_offset]
            recording = True
            hold(0.8)
            first_flash = self.flip_status_bar("9:42")
            hold(1.0)
            result["sync_flashes_mac_epoch"] = [first_flash, self.flip_status_bar("9:43")]
            hold(0.5)
            pid = self.app_pid()
            cpu_before = self.cpu_seconds(pid)
            started = time.time()
            try:
                result.update(action(folder) or {})
            except Exception as problem:
                error = f"{type(problem).__name__}: {problem}"
            hold(settle)
            elapsed = time.time() - started
            result["window_end_epoch"] = time.time() + self.mac_offset
            pid_after = self.app_pid()
            cpu_after = self.cpu_seconds(pid_after)
            if cpu_before is not None and cpu_after is not None and pid == pid_after:
                cpu_ms, scope = round((cpu_after - cpu_before) * 1000), "the app process over the window"
            elif cpu_after is not None and launches:
                cpu_ms, scope = round(cpu_after * 1000), "the new app process from its launch inside the window to the window's end"
            else:
                cpu_ms, scope = None, "the app process changed during the window"
            result.update({"input_span_s": round(elapsed, 2), "app_cpu_ms": cpu_ms, "app_cpu_scope": scope,
                           "app_cpu_percent_of_one_core": round(cpu_ms / (elapsed * 10), 1) if cpu_ms is not None else None,
                           "app_pid_before": pid, "app_pid_after": pid_after})
        except Exception as problem:
            error = (error + "; " if error else "") + f"{type(problem).__name__}: {problem}"
        finally:
            if not recording:
                result["recording"] = None
                result["recording_failed"] = True
                error = (error + "; " if error else "") + "the recording never started"
            if recording:
                try:
                    stopped = json.loads(self.ad("record", "stop", "--json", timeout=240))
                    names = [artifact.get("fileName", "") for artifact in stopped.get("data", {}).get("artifacts", [])]
                    started_ms = next((re.search(r"recording-(\d{13})", n).group(1) for n in names if re.search(r"recording-(\d{13})", n)), None)
                    result["telemetry_base_mac_epoch"] = int(started_ms) / 1000 if started_ms else None
                except Exception as problem:
                    error = (error + "; " if error else "") + f"record stop: {problem}"
            hold(1.0)
            if logs is not None:
                self.stop_logs(logs)
        result["inputs_epoch"] = sorted(self.window_inputs, key=lambda event: event["epoch"])
        self.window_inputs = None
        text = (folder / f"{part}-log.txt").read_text(errors="replace") if (folder / f"{part}-log.txt").exists() else ""
        result["pagelab"] = parse_pagelab(text)
        result["error"] = error
        return result

    def ready_on_page(self, url=LONG_PAGE):
        self.launch(url)
        hold(3.0)
        self.dismiss_system_tips()

    def dismiss_system_tips(self):
        for selector in ('role=button label="Continue"', 'label="Continue"'):
            try:
                self.ad("press", selector, timeout=30)
                hold(1.0)
                return True
            except Exception:
                continue
        return False

    def press(self, selector):
        requested = time.time()
        if selector in self.points:
            x, y = self.points[selector]
            self.ad("press", x, y)
            self.note_input("tap", time.time(), requested)
            return
        out = self.ad("press", selector)
        self.note_input("tap", time.time(), requested)
        found = re.search(r"\((\d+), (\d+)\)", out)
        if found:
            self.points[selector] = (int(found.group(1)), int(found.group(2)))

    def rehearse(self, *steps):
        for selector, pause in steps:
            self.press(selector)
            hold(pause)

    def scenario(self, name):
        tabs = 'role=button label="Tabs"'
        card = 'role=button label="Long Read"'
        new_tab = 'role=button label="New Tab"'
        if name == "cold-start":
            parts = []
            for attempt in range(1, 4):
                self.mac(f"{SIMCTL} terminate {self.udid} {IOS_BUNDLE} || true")
                hold(2.0)
                part = self.window(name, f"run{attempt}", lambda folder: {"open_command_ms": self.launch()}, settle=4.0, launches=True)
                parts.append(part)
            return parts
        if name == "warm-start":
            self.ready_on_page()
            parts = []
            for attempt in range(1, 4):
                self.ad("open", "com.apple.Preferences")
                hold(2.5)

                def act(folder):
                    started = time.time()
                    self.note_input("resume", started)
                    self.ad("open", IOS_BUNDLE)
                    return {"open_command_ms": round((time.time() - started) * 1000)}
                part = self.window(name, f"run{attempt}", act, settle=2.0)
                part["backgrounded_by"] = "opening the Settings app, then Ardia again without relaunching it"
                part["resumed_same_process"] = part.get("app_pid_before") is not None and part.get("app_pid_before") == part.get("app_pid_after")
                parts.append(part)
            return parts
        if name == "idle-baseline":
            self.ready_on_page()
            hold(2.0)
            return [self.window(name, "main", lambda folder: hold(10.0), settle=0.0)]
        if name == "deck-open-close":
            self.ready_on_page()
            self.rehearse((tabs, 1.3), (card, 1.5))

            def act(folder):
                for _ in range(5):
                    self.press(tabs)
                    hold(3.0)
                    self.press(card)
                    hold(3.0)
            return [self.window(name, "main", act)]
        if name == "tab-switch":
            self.ready_on_page()

            def act(folder):
                for _ in range(3):
                    self.gesture("pan", 90, 829, 230, 0, 220)
                    hold(1.3)
                for _ in range(3):
                    self.gesture("pan", 320, 829, -230, 0, 220)
                    hold(1.3)
            return [self.window(name, "main", act)]
        if name == "page-scroll":
            self.ready_on_page()

            def act(folder):
                for _ in range(6):
                    self.gesture("fling", "up", 201, 600, 450)
                    hold(0.9)
                for _ in range(3):
                    self.gesture("fling", "down", 201, 300, 450)
                    hold(0.9)
            return [self.window(name, "main", act, settle=3.5)]
        if name == "url-bar-collapse-expand":
            self.ready_on_page()

            def act(folder):
                for _ in range(4):
                    self.gesture("pan", 201, 600, 0, -200, 450)
                    hold(1.0)
                    self.gesture("pan", 201, 400, 0, 150, 450)
                    hold(1.0)
            return [self.window(name, "main", act)]
        if name == "search-tray-type":
            self.ready_on_page()
            self.rehearse((new_tab, 1.2))
            self.dismiss_system_tips()
            self.ad("press", 201, 120)
            hold(1.2)

            def act(folder):
                for _ in range(3):
                    self.press(new_tab)
                    hold(1.2)
                    self.ad("type", "swift concurrency")
                    hold(1.0)
                    self.dismiss_system_tips()
                    requested = time.time()
                    self.ad("press", 201, 120)
                    self.note_input("tap", time.time(), requested)
                    hold(1.2)
            return [self.window(name, "main", act)]
        if name == "settings-sheet-drag":
            self.ready_on_page()
            self.press(tabs)
            hold(1.5)
            self.rehearse(('role=button label="More"', 0.9), ('label="Settings"', 1.6))
            self.gesture("pan", 201, 90, 0, 650, 350)
            hold(1.6)

            def act(folder):
                for _ in range(3):
                    self.press('role=button label="More"')
                    hold(0.9)
                    self.press('label="Settings"')
                    hold(1.6)
                    self.gesture("pan", 201, 90, 0, 650, 350)
                    hold(1.6)
            return [self.window(name, "main", act)]
        if name == "bar-swipe-to-deck":
            self.ready_on_page()
            self.rehearse((tabs, 1.3), (card, 1.5))

            def act(folder):
                for _ in range(4):
                    self.gesture("pan", 177, 829, 0, -380, 260)
                    hold(3.0)
                    self.press(card)
                    hold(3.0)
            return [self.window(name, "main", act)]
        if name == "mini-player":
            ensure_video_fixture(FIXTURES)
            run(["scp", "-q", str(FIXTURES / "silent-clip.mp4"), f"{MAC_HOST}:/tmp/perf-hillclimb-fixtures/silent-clip.mp4"], timeout=120)
            self.ready_on_page(VIDEO_PAGE)
            self.press('label="Play"')
            hold(2.0)
            self.rehearse((tabs, 1.2), ('role=button label="Sintra - Wikipedia"', 2.5), ('role=button label="Now playing: Perf Video"', 2.0))

            def act(folder):
                self.press(tabs)
                hold(1.2)
                self.press('role=button label="Sintra - Wikipedia"')
                hold(2.5)
                shown = self.ad("snapshot", "-i")
                found = "Now playing: Perf Video" in shown
                self.press('role=button label="Now playing: Perf Video"')
                hold(1.5)
                return {"mini_player_seen_in_snapshot": found, "returned_by": "a tap on the mini player"}
            return [self.window(name, "main", act)]
        if name == "pinch-zoom":
            self.ready_on_page()

            def act(folder):
                for _ in range(2):
                    self.gesture("pinch", "2.0", 201, 450)
                    hold(1.2)
                    self.gesture("pinch", "0.5", 201, 450)
                    hold(1.2)
            return [self.window(name, "main", act)]
        raise SystemExit(f"unknown scenario {name}")


def git_commit():
    result = run(["git", "-C", str(ROOT), "rev-parse", "HEAD"])
    return result.stdout.strip() or None


ANALYSIS_VERSION = 12
FRAME_RATE = {"android": 120, "ios": 30}
IOS_STATUS_CLOCK = "iw*0.32:ih*0.045:iw*0.04:ih*0.004"
IOS_POINTS = (402, 874)
IOS_STILL_LEVELS = 6
IOS_MOVED_POINTS = 16
IOS_TAP_MOTION_WITHIN = 1.0


def summarize_interactions(interactions):
    grouped = {}
    for entry in interactions:
        grouped.setdefault(entry["interaction"], []).append(entry)
    out = {}
    for name, entries in grouped.items():
        ui = [e["ui"] for e in entries if "ui" in e and e["ui"]["frames"] > 0]
        out[name] = {
            "count": len(entries),
            "ui_samples": "none: the probe started before the app's UI-thread recorder existed" if not ui else sum(u["frames"] for u in ui),
            "ui_p50_ms_median": round(statistics.median(u["p50_ms"] for u in ui), 2) if ui else None,
            "ui_p90_ms_median": round(statistics.median(u["p90_ms"] for u in ui), 2) if ui else None,
            "ui_p90_ms_worst": max((u["p90_ms"] for u in ui), default=None),
            "ui_max_ms_worst": max((u["max_ms"] for u in ui), default=None),
            "ui_slow_frames_total": sum(u["slow"] for u in ui) if ui else None,
            "js_p90_ms_median": round(statistics.median(e["js"]["p90_ms"] for e in entries), 2),
            "js_max_ms_worst": max(e["js"]["max_ms"] for e in entries),
            "renders_median": statistics.median(e["renders"] for e in entries),
        }
    return out


def recording_created_epoch(video):
    info = run(["ffmpeg", "-hide_banner", "-i", str(video)], timeout=60).stderr
    found = re.search(r"creation_time\s*:\s*(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)", info)
    if not found:
        return None
    return calendar.timegm(time.strptime(found.group(1), "%Y-%m-%dT%H:%M:%S"))


def ios_sync(video, flashes):
    if not flashes or len(flashes) < 2 or None in flashes:
        return None, "no pair of sync flashes was recorded"
    created = recording_created_epoch(video)
    frames, _ = video_frames(video)
    clock, _ = video_frames(video, IOS_STATUS_CLOCK)
    if not frames or not clock or created is None:
        return None, "the recording has no frames or no creation time"
    times = [at - frames[0][0] for at, _ in clock]
    flips = change_times(clock, times)
    gap = flashes[1] - flashes[0]
    earliest, latest = flashes[0] - created - 1.1, flashes[0] - created + 0.5
    for index, first in enumerate(flips):
        if not earliest <= first <= latest:
            continue
        for second in flips[index + 1:]:
            if abs((second - first) - gap) <= 0.15:
                return flashes[0] - first, (f"status bar clock set to 9:42 and then 9:43 {gap:.2f} s apart at known Mac times, seen at {first:.3f} and {second:.3f} s, "
                                            "inside the second the recording's creation time allows; the simulator draws a status bar change up to about 0.2 s late, so iPhone input times carry that uncertainty")
            if second - first > gap + 0.15:
                break
    return None, "the two status bar changes weren't found where the recording's creation time puts them"


def telemetry_events(telemetry_path):
    try:
        events = json.loads(telemetry_path.read_text()).get("events")
    except (OSError, ValueError, AttributeError):
        return []
    if not isinstance(events, list):
        return []
    return [event for event in events if isinstance(event, dict) and isinstance(event.get("tMs"), (int, float))]


def file_sha1(path):
    return hashlib.sha1(path.read_bytes()).hexdigest() if path.exists() else None


def place_gestures(part, telemetry_path):
    noted = part.get("inputs_epoch") or []
    kept = [event for event in noted if event["kind"] in ("tap", "launch", "resume")]
    calls = [event for event in noted if event["kind"] == "gesture"]
    stored = [event for event in noted if event["kind"] not in ("tap", "launch", "resume", "gesture")]
    events = telemetry_events(telemetry_path)
    swipes = [event for event in events if event.get("kind") != "tap"]
    base = part.get("telemetry_base_mac_epoch")
    paired = bool(calls) and len(swipes) == len(calls)
    earliest = latest = None
    if not base:
        taps = [event for event in events if event.get("kind") == "tap"]
        pressed = [event for event in kept if event["kind"] == "tap" and "request_epoch" in event]
        pairs = (list(zip(taps, pressed)) if len(taps) == len(pressed) else []) + (list(zip(swipes, calls)) if paired else [])
        bounds = [(call["request_epoch"] - event["tMs"] / 1000, call["epoch"] - event["tMs"] / 1000) for event, call in pairs]
        bounds += [tuple(part["record_start_epochs"])] if part.get("record_start_epochs") else []
        if bounds and max(low for low, _ in bounds) <= min(high for _, high in bounds):
            earliest, latest = max(low for low, _ in bounds), min(high for _, high in bounds)
            sources = [f"{len(pairs)} telemetry {'inputs' if len(pairs) != 1 else 'input'} inside {'their calls' if len(pairs) != 1 else 'its call'}"] if pairs else []
            sources += ["the record start call"] if part.get("record_start_epochs") else []
    if calls and not paired:
        placed = calls
        how = f"agent-device's telemetry has {len(swipes)} gestures for {len(calls)} gesture calls, so each gesture is bounded by its own call's request and return"
    elif base:
        placed = stored or [{"kind": event.get("kind", "gesture"), "epoch": base + event["tMs"] / 1000} for event in swipes]
        how = "at agent-device's gesture telemetry time, counted from the recording start in the telemetry file's name"
    elif earliest is not None:
        placed = [{"kind": event.get("kind", "gesture"), "request_epoch": earliest + event["tMs"] / 1000, "epoch": latest + event["tMs"] / 1000} for event in swipes]
        how = (f"the telemetry file's name gives no recording start, so {' and '.join(sources)} bound it to a {round((latest - earliest) * 1000)} ms span, "
               "and each gesture is bounded by that span like a tap")
    else:
        placed = calls
        how = "the telemetry couldn't be placed on the Mac's clock, so each gesture is bounded by its own call's request and return"
    unplaced = max(len(swipes), len(calls), len(stored)) - len(placed)
    note = f"{unplaced} gesture{'s' if unplaced != 1 else ''} left out: nothing places {'them' if unplaced != 1 else 'it'} on the Mac's clock" if unplaced > 0 else None
    return sorted(kept + placed, key=lambda event: event["epoch"]), how if placed else None, note


def analyse_part(platform, out, name, part):
    video = out / part["recording"]
    frames_dir = out / "frames" / name / part["part"]
    walls = None
    epoch0 = None
    frames_epoch = None
    tap_marks = None
    window_end_epoch = part.get("window_end_epoch") if part.get("recorder_covered_window_end", True) else None
    if platform == "android" and video.exists():
        try:
            walls = screenrecord_walls(video)
        except (struct.error, ValueError) as problem:
            walls = None
            part["clock_error"] = f"screenrecord frame stamps unreadable: {problem}"
        if walls is None:
            walls = []
        timeline = out / part.get("frame_timeline", "missing")
        if timeline.exists():
            frames_epoch = json.loads(timeline.read_text())["frames"]
        part["clock"] = "phone epoch: screenrecord frame stamps, MIUIInput and START lines, framestats moved to epoch"
    inputs_epoch, gestures_placed, gestures_unplaced = part.get("inputs_epoch"), None, None
    telemetry = video.with_name(f"{video.stem}.gesture-telemetry.json")
    if platform == "ios" and video.exists():
        epoch0, how = ios_sync(video, part.get("sync_flashes_mac_epoch"))
        part["clock"] = f"Mac epoch: {how}; a tap is bounded by the press request and its return, gestures as gesture_placement says, launches and resumes by the harness's own calls"
        inputs_epoch, gestures_placed, gestures_unplaced = place_gestures(part, telemetry)
        tap_marks = [event["tMs"] / 1000 for event in telemetry_events(telemetry) or [] if event.get("kind") == "tap" and isinstance(event.get("tMs"), (int, float))]
    analysis = recording_analysis(video, frames_dir, FRAME_RATE[platform], walls=walls, epoch0=epoch0, inputs_epoch=inputs_epoch,
                                  frames_epoch=frames_epoch, window_end_epoch=window_end_epoch, moved_points=platform == "ios", tap_marks=tap_marks)
    analysis["gesture_telemetry_sha1"] = file_sha1(telemetry)
    if gestures_placed:
        analysis["gesture_placement"] = gestures_placed
    if gestures_unplaced:
        analysis["gestures_unplaced"] = gestures_unplaced
    analysis["analysis_version"] = ANALYSIS_VERSION
    analysis["capture_id"] = part.get("capture_id")
    part["recording_analysis"] = analysis
    part["frames"] = f"frames/{name}/{part['part']}/"


def interaction_digest(inputs):
    if not inputs:
        return None
    responses = [entry["response_ms"] for entry in inputs if entry["response_ms"] is not None]
    settles = [entry["settle_ms"] for entry in inputs if entry["settle_ms"] is not None]
    motions = [entry["motion_ms"] for entry in inputs if entry.get("motion_ms") is not None]
    frames = [entry.get("frames") or entry.get("recording_cadence") for entry in inputs]
    frames = [f for f in frames if f]
    return {
        "inputs": len(inputs),
        "response_ms_p50": percentile(responses, 0.5), "response_ms_max": max(responses, default=None),
        "settle_ms_p50": percentile(settles, 0.5), "settle_ms_max": max(settles, default=None),
        "motion_ms_p50": percentile(motions, 0.5), "motion_ms_max": max(motions, default=None),
        "not_settled": sum(1 for entry in inputs if not entry["settled_before_next_input"]),
        "frames_over_16_7_ms": sum(f["over_16_7_ms"] for f in frames) if frames else None,
        "frames_over_33_ms": sum(f["over_33_ms"] for f in frames) if frames else None,
        "worst_frame_ms": max((f["max_ms"] for f in frames), default=None),
    }


def build_bundle(platform, label):
    out = OUT_ROOT / platform / label
    raw_path = out / "raw.json"
    raw = json.loads(raw_path.read_text()) if raw_path.exists() else {"scenarios": {}}
    summary_path = out / "summary.json"
    analysed = json.loads(summary_path.read_text()).get("scenarios", {}) if summary_path.exists() else {}
    for name, parts in raw["scenarios"].items():
        for part in parts:
            if not part.get("recording"):
                continue
            earlier = next((e for e in analysed.get(name, []) if e.get("part") == part.get("part") and part.get("capture_id") and e.get("capture_id") == part.get("capture_id")), None)
            frames_dir = out / "frames" / name / part["part"]
            cached = (earlier or {}).get("recording_analysis") or {}
            stills = len(list(frames_dir.glob("*.jpg"))) if frames_dir.is_dir() else -1
            telemetry = (out / part["recording"]).with_name(f"{Path(part['recording']).stem}.gesture-telemetry.json")
            if (cached.get("analysis_version") == ANALYSIS_VERSION and cached.get("capture_id") == part.get("capture_id") and cached.get("frames_extracted") == stills
                    and cached.get("gesture_telemetry_sha1") == file_sha1(telemetry) and "error" not in cached):
                part["recording_analysis"] = cached
                part["clock"] = earlier.get("clock")
                part["frames"] = earlier.get("frames")
            else:
                log(f"analysing {name}/{part['part']}")
                try:
                    analyse_part(platform, out, name, part)
                except Exception as problem:
                    part["recording_analysis"] = {"error": f"analysis failed, retried on the next bundle run: {type(problem).__name__}: {problem}"[:600]}
                    log(f"analysis of {name}/{part['part']} failed: {problem}")
            part["per_input_summary"] = interaction_digest((part.get("recording_analysis") or {}).get("inputs"))
            interactions = part.get("pagelab", {}).get("interactions", [])
            if interactions:
                part["app_frame_probe"] = summarize_interactions(interactions)
    raw["scenario_descriptions"] = dict(SCENARIOS)
    (out / "summary.json").write_text(json.dumps(raw, indent=2))
    (out / "summary.md").write_text(markdown(platform, label, raw))
    log(f"bundle ready: {out}")
    return out


def cell(value):
    return "–" if value is None else str(value)


def markdown(platform, label, raw):
    lines = [f"# Phone perf bundle: {platform}, {label}", ""]
    for key in ("commit", "build", "device", "captured_at", "harness_commit"):
        if raw.get(key):
            lines.append(f"- **{key}:** {raw[key] if not isinstance(raw[key], dict) else json.dumps(raw[key])}")
    if platform == "ios":
        lines += ["", "**Simulator timings are not device timings.** Frame pacing, GPU cost (Liquid Glass, blur), touch latency, thermals and launch from real storage don't carry over to an iPhone; animation lengths, the order things appear in and the app's own JavaScript and UI-thread work do. A simulator recording gets a frame only when the screen changes, so its cadence says whether motion kept moving, not how many refreshes were missed.",
                  "", "Timeline: every recording is placed on the Mac's clock by two sync flashes (the status bar clock is set from 9:41 to 9:42 and then 9:43 at known Mac times just before the first input, found inside the second the recording's creation time allows; the simulator draws them up to about 0.2 s late, so the recording's place on that clock is good to about ±0.2 s); a tap's response is unmeasured on the simulator, since the touch lands somewhere between the press request and its return, so each tap's settle is timed from the first frame it changed; gestures are placed by agent-device's gesture telemetry, or bounded like taps when its start isn't known (each part's `gesture_placement` says how), and launches and resumes by the harness's calls, on the same clock."]
    else:
        lines += ["", "Frames: `dumpsys gfxinfo` counts every frame the app drew in the window. The per-input frame times come from `framestats` read every 0.3 s through the window; that is best effort, since framestats keeps about 120 frames, and each part's `frame_timeline_coverage` gives the polls, the failed polls and the possible gaps. The phone refreshes at 120 Hz: a frame over 8.3 ms misses a refresh.",
                  "", "Timeline: one clock, the phone's. Each recording frame has screenrecord's own stamp, each touch is the phone's MIUIInput line, each launch its START line, each keystroke the app's own receipt time (`PAGELAB search local`), and framestats is moved to the same clock through one log line read in both clocks."]
    lines += ["", "Response is input to the first changed frame. Settle is input to the last change before 0.5 s with no change (or before the next input)." + (f" A change is at least {IOS_MOVED_POINTS} points moving more than {IOS_STILL_LEVELS} of 255 grey levels, so the deck's slowly drifting backdrop reads as still." if platform == "ios" else "") + " Motion is the first changed frame to that same last change, the one figure every input has on both platforms. `not settled` counts inputs whose motion was still going when the next input came, and bounded inputs whose motion is marked ambiguous.",
              "", "## Per scenario", "", "| scenario | part | inputs | response p50 / max ms | settle p50 / max ms | motion p50 / max ms | not settled | frames >16.7 / >33 ms in interactions | worst frame ms | janky % | start ms | app CPU % | window s | note |", "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for name in SCENARIO_NAMES:
        for part in raw["scenarios"].get(name, []):
            digest = part.get("per_input_summary") or {}
            gfx = part.get("gfxinfo") or {}
            analysis = part.get("recording_analysis") or {}
            start = (part.get("am_start") or {}).get("TotalTime") or part.get("open_command_ms")
            analysis_error = analysis.get("error") or analysis.get("input_timing")
            note = "; ".join(filter(None, [analysis.get("gestures_unplaced"), part.get("skipped") or part.get("error") or analysis_error or part.get("note")]))
            lines.append("| " + " | ".join([name, part.get("part", ""), cell(digest.get("inputs")),
                                           f"{cell(digest.get('response_ms_p50'))} / {cell(digest.get('response_ms_max'))}",
                                           f"{cell(digest.get('settle_ms_p50'))} / {cell(digest.get('settle_ms_max'))}",
                                           f"{cell(digest.get('motion_ms_p50'))} / {cell(digest.get('motion_ms_max'))}", cell(digest.get("not_settled")),
                                           f"{cell(digest.get('frames_over_16_7_ms'))} / {cell(digest.get('frames_over_33_ms'))}", cell(digest.get("worst_frame_ms")),
                                           cell(gfx.get("janky_percent")), cell(start), cell(part.get("app_cpu_percent_of_one_core")),
                                           cell(analysis.get("window_end_s") or analysis.get("container_duration_s")), str(note).replace("|", "/")[:160]]) + " |")
    if platform == "android":
        lines += ["", "## Whole windows (`dumpsys gfxinfo`)", "", "| scenario | part | frames | janky % | p50 | p90 | p95 | p99 | >8.3ms | >16.7ms | >33ms |", "|---|---|---|---|---|---|---|---|---|---|---|"]
        for name in SCENARIO_NAMES:
            for part in raw["scenarios"].get(name, []):
                gfx = part.get("gfxinfo") or {}
                if gfx:
                    lines.append(f"| {name} | {part.get('part')} | {cell(gfx.get('total_frames'))} | {cell(gfx.get('janky_percent'))} | {cell(gfx.get('p50_ms'))} | {cell(gfx.get('p90_ms'))} | {cell(gfx.get('p95_ms'))} | {cell(gfx.get('p99_ms'))} | {cell(gfx.get('over_8_3_ms'))} | {cell(gfx.get('over_16_7_ms'))} | {cell(gfx.get('over_33_ms'))} |")
    lines += ["", "## Every input", "", "| scenario | part | # | kind | at s | response ms | settle ms | motion ms | frames | p90 ms | worst ms | >16.7 / >33 |", "|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for name in SCENARIO_NAMES:
        for part in raw["scenarios"].get(name, []):
            for index, entry in enumerate((part.get("recording_analysis") or {}).get("inputs") or [], 1):
                f = entry.get("frames") or entry.get("recording_cadence") or {}
                response = cell(entry["response_ms"]) if entry["response_ms"] is not None or "response_note" not in entry else "unmeasured"
                settle = cell(entry["settle_ms"])
                motion = cell(entry.get("motion_ms")) if "motion_note" not in entry else "ambiguous"
                lines.append(f"| {name} | {part.get('part')} | {index} | {entry['kind']} | {entry['rec_s']} | {response} | {settle} | {motion} | {cell(f.get('frames'))} | {cell(f.get('p90_ms'))} | {cell(f.get('max_ms'))} | {cell(f.get('over_16_7_ms'))} / {cell(f.get('over_33_ms'))} |")
    lines += ["", "## The app's own frame probe (`PAGELAB perf`, lab builds)", "", "| scenario | part | interaction | count | ui samples | ui p50 | ui p90 median / worst | ui worst | ui slow frames | js p90 | renders |", "|---|---|---|---|---|---|---|---|---|---|---|"]
    for name in SCENARIO_NAMES:
        for part in raw["scenarios"].get(name, []):
            for interaction, values in (part.get("app_frame_probe") or {}).items():
                lines.append(f"| {name} | {part.get('part')} | {interaction} | {values['count']} | {values['ui_samples']} | {cell(values['ui_p50_ms_median'])} | {cell(values['ui_p90_ms_median'])} / {cell(values['ui_p90_ms_worst'])} | {cell(values['ui_max_ms_worst'])} | {cell(values['ui_slow_frames_total'])} | {values['js_p90_ms_median']} | {values['renders_median']} |")
    memory = raw.get("memory")
    if isinstance(memory, dict) and "total_mb" in memory:
        lines += ["", f"Memory at the end of the run: **{memory['total_mb']} {memory['unit']}** ({memory['measure']}; {memory['scope']}): " + ", ".join(f"{m['name']} {m.get('pss_mb', m.get('rss_mb'))}" for m in memory["processes"])]
    elif memory:
        lines += ["", f"Memory at the end of the run: {json.dumps(memory)}"]
    lines += ["", f"Recordings are `<scenario>/<part>.mp4`; frames are `frames/<scenario>/<part>/NNNNN.jpg` at {FRAME_RATE[platform]} fps on each recording's timeline (frame n at (n - 1) / {FRAME_RATE[platform]} s), the same timeline as every input's `at s`. Raw dumps sit beside each recording.", ""]
    return "\n".join(lines)


def scenario_list(only):
    if not only:
        return SCENARIO_NAMES
    wanted = [name.strip() for name in only.split(",") if name.strip()]
    unknown = [name for name in wanted if name not in SCENARIO_NAMES]
    if unknown:
        raise SystemExit(f"unknown scenarios: {', '.join(unknown)}; known: {', '.join(SCENARIO_NAMES)}")
    return wanted


def save_raw(out, raw):
    (out / "raw.json").write_text(json.dumps(raw, indent=2))


def capture(platform_name, driver, args, install_target):
    server = FixtureServer() if platform_name == "android" else None
    out = driver.out
    raw_path = out / "raw.json"
    raw = json.loads(raw_path.read_text()) if raw_path.exists() and args.only else {"scenarios": {}}
    commit = args.commit or raw.get("commit") or git_commit()
    build = str(install_target) if install_target else raw.get("build")
    if raw["scenarios"] and (raw.get("commit") != commit or (install_target and raw.get("build") != build)):
        raise SystemExit(f"{out} holds a capture of {raw.get('commit')} ({raw.get('build')}); a partial run of {commit} ({build}) would mix builds under one label. Use a new label.")
    try:
        raw["device"] = driver.prepare_device()
        if install_target:
            driver.install(install_target)
        raw["commit"] = commit
        raw["build"] = build
        raw["captured_at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
        raw["harness_commit"] = git_commit()
        for name in scenario_list(args.only):
            log(f"{platform_name}: {name}")
            try:
                raw["scenarios"][name] = [{**part, "commit": commit, "build": build} for part in driver.scenario(name)]
            except Exception as problem:
                raw["scenarios"][name] = [{"part": "main", "error": f"{type(problem).__name__}: {problem}"[:800]}]
                log(f"{name} failed: {problem}")
            save_raw(out, raw)
        raw["memory"] = driver.memory_tree() if platform_name == "android" else driver.memory()
        save_raw(out, raw)
    finally:
        if server:
            server.close()
    build_bundle(platform_name, args.label)


def android_apk(args):
    if args.apk:
        return Path(args.apk)
    if not args.commit:
        return None
    short = args.commit[:9]
    built = sorted(APK_DIR.glob(f"*-{short}.apk"), key=lambda path: path.stat().st_mtime)
    if built:
        return built[-1]
    name = f"perf-hillclimb-{short}"
    log(f"building {name} in corex's bots container")
    script = ("b=$HOME/Developer/ardia-android-build; mkdir -p $b; [ -d $b/src/.git ] || git clone -q --no-checkout "
              "https://github.com/ardia-browser/ardia.git $b/src; git -C $b/src fetch -q origin main; "
              f"git -C $b/src show FETCH_HEAD:apps/phone/scripts/corex-build > $b/corex-build.run; bash $b/corex-build.run {name} {args.commit}")
    subprocess.run(["docker", "exec", "-i", "bots", "bash", "-lc", script], check=True, timeout=3600)
    return APK_DIR / f"{name}.apk"


def android_window(args):
    if not 0 < args.seconds <= 150:
        raise SystemExit("a window runs at most 150 s, so screenrecord's 170 s limit covers all of it")
    driver = Android(args.label, args.serial)
    server = FixtureServer()
    try:
        driver.prepare_device()
        if args.fresh:
            driver.ready_on_page()
        def open_window(folder):
            log(f"window open for {args.seconds} s: recording now, do the agentos steps for {args.scenario}")
            hold(args.seconds)
        part = driver.window(args.scenario, args.part, open_window, settle=0.5)
        part["driven_by"] = "agentos MCP runbook (README)"
    finally:
        server.close()
    raw_path = driver.out / "raw.json"
    raw = json.loads(raw_path.read_text()) if raw_path.exists() else {"scenarios": {}}
    parts = [p for p in raw["scenarios"].get(args.scenario, []) if p.get("part") != args.part and not p.get("skipped")]
    raw["scenarios"][args.scenario] = parts + [part]
    save_raw(driver.out, raw)
    build_bundle("android", args.label)


def main():
    parser = argparse.ArgumentParser(prog="hillclimb", description="Phone perf hillclimb harness; see README.md")
    sub = parser.add_subparsers(dest="command", required=True)
    android = sub.add_parser("android")
    android.add_argument("label")
    android.add_argument("--commit")
    android.add_argument("--apk")
    android.add_argument("--serial", default=ANDROID_SERIAL)
    android.add_argument("--only")
    window = sub.add_parser("android-window")
    window.add_argument("label")
    window.add_argument("scenario", choices=SCENARIO_NAMES)
    window.add_argument("part")
    window.add_argument("seconds", type=float, help="at most 150, so screenrecord's 170 s limit covers the whole window")
    window.add_argument("--serial", default=ANDROID_SERIAL)
    window.add_argument("--fresh", action="store_true")
    ios = sub.add_parser("ios")
    ios.add_argument("label")
    ios.add_argument("--commit")
    ios.add_argument("--app")
    ios.add_argument("--only")
    bundle = sub.add_parser("bundle")
    bundle.add_argument("platform", choices=["android", "ios"])
    bundle.add_argument("label")
    sub.add_parser("scenarios")
    args = parser.parse_args()
    if args.command == "scenarios":
        for name, text in SCENARIOS:
            print(f"{name}\t{text}")
    elif args.command == "android":
        capture("android", Android(args.label, args.serial), args, android_apk(args))
    elif args.command == "android-window":
        android_window(args)
    elif args.command == "ios":
        capture("ios", IPhone(args.label), args, args.app)
    elif args.command == "bundle":
        build_bundle(args.platform, args.label)


if __name__ == "__main__":
    main()
