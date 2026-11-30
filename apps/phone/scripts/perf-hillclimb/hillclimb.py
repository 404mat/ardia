import argparse
import functools
import http.server
import json
import os
import re
import shlex
import shutil
import statistics
import subprocess
import sys
import threading
import time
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
PHONE_TMP = "/data/local/tmp/perf-hillclimb"

SCENARIOS = [
    ("cold-start", "Cold start: process killed, app launched onto a page, until the first usable frame"),
    ("warm-start", "Warm start: app sent to the home screen, then brought back"),
    ("deck-open-close", "Tap Tabs to open the tab deck, then tap the focused card to close it, five times"),
    ("tab-switch", "Swipe sideways on the bottom bar to switch tabs, three each way"),
    ("page-scroll", "Fling a long page down six times and up three times"),
    ("url-bar-collapse-expand", "Slow drags down and up on a page, which collapse and expand the address bar, four times"),
    ("search-tray-type", "Open the search tray from New Tab, type a query, close it"),
    ("settings-sheet-drag", "From the deck open More, Settings, then drag the Settings sheet down to dismiss it, three times"),
    ("bar-swipe-to-deck", "Swipe up on the bottom bar into the deck, then tap the card back, four times"),
    ("mini-player", "Play a video, switch tab so the mini player shows, then tap it back"),
    ("pinch-zoom", "Pinch out and back in on a page"),
]
SCENARIO_NAMES = [name for name, _ in SCENARIOS]

ANDROID_LAYOUT = {
    "tabs": (132, 2275),
    "new_tab": (948, 2275),
    "bar_centre": (474, 2275),
    "focused_card": (573, 1234),
    "deck_more": (953, 151),
    "settings_row": (670, 719),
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
    index = min(len(ordered) - 1, max(0, int(round(share * len(ordered) + 0.5)) - 1))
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


class FixtureServer:
    def __init__(self):
        handler = functools.partial(QuietHandler, directory=str(FIXTURES))
        try:
            self.server = http.server.ThreadingHTTPServer(("127.0.0.1", FIXTURE_PORT), handler)
        except OSError:
            self.server = None
            log(f"port {FIXTURE_PORT} is taken; using whatever serves it already")
            return
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        if self.server:
            self.server.shutdown()


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


def ensure_video_fixture(directory):
    target = Path(directory) / "clip.mp4"
    if target.exists():
        return target
    run(["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=120",
         "-f", "lavfi", "-i", "sine=frequency=330:duration=120", "-c:v", "libx264", "-pix_fmt", "yuv420p",
         "-preset", "veryfast", "-c:a", "aac", "-shortest", str(target)], timeout=300, check=True)
    return target


def recording_analysis(video, frames_dir, fps=30):
    if not video.exists() or video.stat().st_size == 0:
        return {"error": "no recording"}
    frames_dir.mkdir(parents=True, exist_ok=True)
    run(["ffmpeg", "-y", "-loglevel", "error", "-i", str(video), "-vf", f"fps={fps},scale=540:-2",
         "-q:v", "4", str(frames_dir / "%04d.jpg")], timeout=600)
    info = run(["ffmpeg", "-hide_banner", "-i", str(video), "-vf", "showinfo", "-f", "null", "-"], timeout=600)
    stamps = []
    for line in info.stderr.splitlines():
        match = re.search(r"pts_time:([0-9.]+).*?checksum:([0-9A-Fa-f]+)", line)
        if match:
            stamps.append((float(match.group(1)), match.group(2)))
    changes = []
    previous = stamps[0][1] if stamps else None
    for at, checksum in stamps[1:]:
        if checksum != previous:
            changes.append(at)
        previous = checksum
    intervals = [round((b - a) * 1000, 2) for a, b in zip(changes, changes[1:]) if (b - a) < 0.25]
    duration = stamps[-1][0] if stamps else 0
    settle = None
    for a, b in zip(changes, changes[1:] + [duration + 10]):
        if b - a >= 0.5:
            settle = round((a - changes[0]) * 1000)
            break
    return {
        "frames_extracted": len(list(frames_dir.glob("*.jpg"))),
        "frames_dir": str(frames_dir),
        "duration_s": round(duration, 2),
        "changed_frames": len(changes),
        "change_cadence_while_moving": frame_stats(intervals),
        "first_change_s": round(changes[0], 3) if changes else None,
        "first_change_to_first_settle_ms": settle,
    }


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


def parse_framestats(text):
    durations = []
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
            durations.append((int(cells[end]) - int(cells[start])) / 1e6)
    return frame_stats(durations)


def parse_pagelab(text):
    interactions = []
    times = []
    other = []
    for line in text.splitlines():
        found = re.search(r"PAGELAB (?!\()", line)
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


def summarize_interactions(interactions):
    grouped = {}
    for entry in interactions:
        grouped.setdefault(entry["interaction"], []).append(entry)
    out = {}
    for name, entries in grouped.items():
        ui = [e["ui"] for e in entries if "ui" in e]
        out[name] = {
            "count": len(entries),
            "ui_p50_ms_median": round(statistics.median(u["p50_ms"] for u in ui), 2) if ui else None,
            "ui_p90_ms_median": round(statistics.median(u["p90_ms"] for u in ui), 2) if ui else None,
            "ui_max_ms_worst": max((u["max_ms"] for u in ui), default=None),
            "ui_slow_frames_total": sum(u["slow"] for u in ui) if ui else None,
            "js_p90_ms_median": round(statistics.median(e["js"]["p90_ms"] for e in entries), 2),
            "js_max_ms_worst": max(e["js"]["max_ms"] for e in entries),
            "renders_median": statistics.median(e["renders"] for e in entries),
        }
    return out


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
        log(f"installing {apk}")
        self.adb("install", "-r", "-d", str(apk), timeout=300, check=True)

    def launch(self, url=LONG_PAGE, extra=(), cold=True):
        args = ["am", "start", "-W"] + (["-S"] if cold else []) + ["-n", f"{ANDROID_PACKAGE}/{ANDROID_ACTIVITY}", "--ez", "ArdiaDemo", "true"]
        if url:
            args += ["--es", "BrowseOpen", url]
        args += list(extra)
        return self.shell(" ".join(shlex.quote(a) for a in args), timeout=60)

    def pid(self):
        return self.shell(f"pidof {ANDROID_PACKAGE}").strip().split(" ")[0]

    def cpu_ticks(self):
        pid = self.pid()
        if not pid:
            return None
        stat = self.shell(f"cat /proc/{pid}/stat").split()
        try:
            return int(stat[13]) + int(stat[14])
        except (IndexError, ValueError):
            return None

    def memory_mb(self):
        text = self.shell(f"dumpsys meminfo {ANDROID_PACKAGE}", timeout=60)
        match = re.search(r"TOTAL PSS:\s*(\d+)", text) or re.search(r"^\s*TOTAL\s+(\d+)", text, re.M)
        return round(int(match.group(1)) / 1024, 1) if match else None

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

    def start_recording(self, name):
        remote = f"/sdcard/perf-hillclimb-{name}.mp4"
        self.shell(f"rm -f {remote}")
        process = subprocess.Popen(["adb", "-s", self.serial, "shell", "screenrecord", "--bit-rate", "12000000", "--time-limit", "170", remote], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        hold(1.2)
        return process, remote

    def stop_recording(self, handle, local):
        process, remote = handle
        self.shell("pkill -INT screenrecord")
        try:
            process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            process.kill()
        hold(1.0)
        self.adb("pull", remote, str(local), timeout=120)
        self.shell(f"rm -f {remote}")

    def window(self, name, part, action, settle=1.2):
        folder = self.out / name
        folder.mkdir(parents=True, exist_ok=True)
        self.lock_portrait()
        self.adb("logcat", "-c")
        self.shell(f"dumpsys gfxinfo {ANDROID_PACKAGE} reset")
        cpu_before = self.cpu_ticks()
        recording_started = time.time()
        handle = self.start_recording(f"{name}-{part}")
        started = time.time()
        error = None
        try:
            action(folder)
        except Exception as problem:
            error = str(problem)
        hold(settle)
        elapsed = time.time() - started
        gfx = self.shell(f"dumpsys gfxinfo {ANDROID_PACKAGE}", timeout=60)
        framestats = self.shell(f"dumpsys gfxinfo {ANDROID_PACKAGE} framestats", timeout=60)
        cpu_after = self.cpu_ticks()
        self.stop_recording(handle, folder / f"{part}.mp4")
        logcat = self.adb("logcat", "-d", "-v", "time", "-s", "PAGELAB:I", "ActivityTaskManager:I", "ReactNativeJS:W", "AndroidRuntime:E", timeout=60).stdout
        (folder / f"{part}-gfxinfo.txt").write_text(gfx)
        (folder / f"{part}-framestats.txt").write_text(framestats)
        (folder / f"{part}-logcat.txt").write_text(logcat)
        cpu_ms = (cpu_after - cpu_before) * 10 if cpu_before is not None and cpu_after is not None else None
        return {"part": part, "captured": time.strftime("%H:%M:%S"), "input_starts_after_record_command_s": round(started - recording_started, 2), "error": error, "window_s": round(elapsed, 2), "app_cpu_ms": cpu_ms,
                "app_cpu_percent_of_one_core": round(cpu_ms / (elapsed * 10), 1) if cpu_ms is not None else None,
                "gfxinfo": parse_gfxinfo(gfx), "framestats_last_frames": parse_framestats(framestats),
                "pagelab": parse_pagelab(logcat), "recording": f"{name}/{part}.mp4"}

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
                part = self.window(name, f"run{attempt}", act)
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
            return [self.window(name, "main", lambda folder: self.touch(steps, folder), settle=2.0)]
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
        info = self.mac(f"xcrun simctl list devices | grep {self.udid}").stdout.strip()
        return {"simulator": info, "udid": self.udid, "host": MAC_HOST,
                "warning": "iOS Simulator on a Mac: frame pacing, GPU cost (glass, blur), touch latency, thermal behaviour and launch on real storage do not carry over to an iPhone. Animation lengths and the app's own JavaScript and layout work do."}

    def install(self, app_path):
        log(f"installing {app_path} on {self.udid}")
        self.ad("install", IOS_BUNDLE, app_path, timeout=480)

    def launch(self, url=LONG_PAGE):
        args = ["open", IOS_BUNDLE, "--relaunch", "--launch-args", "-ArdiaDemo", "--launch-args", "YES"]
        if url:
            args += ["--launch-args", "-BrowseOpen", "--launch-args", url]
        started = time.time()
        self.ad(*args, timeout=120)
        return round((time.time() - started) * 1000)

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
        try:
            sample = json.loads(self.ad("perf", "memory", "sample", "--json"))
            return sample.get("data", {}).get("metrics", sample.get("data"))
        except Exception as problem:
            return {"error": str(problem)[-200:]}

    def start_logs(self, path):
        command = f"xcrun simctl spawn {self.udid} log stream --style compact --level info --predicate 'eventMessage CONTAINS \"PAGELAB\" OR eventMessage CONTAINS \"ARDIA build\"'"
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
            self.mac(f"pkill -f 'simctl spawn {self.udid} log stream' || true")
        handle.close()

    def window(self, name, part, action, settle=1.2):
        folder = self.out / name
        folder.mkdir(parents=True, exist_ok=True)
        video = folder / f"{part}.mp4"
        logs = self.start_logs(folder / f"{part}-log.txt")
        pid = self.app_pid()
        cpu_before = self.cpu_seconds(pid)
        recording_started = time.time()
        self.ad("record", "start", str(video), "--scope", "device", "--hide-touches")
        hold(0.8)
        started = time.time()
        error = None
        extra = {}
        try:
            extra = action(folder) or {}
        except Exception as problem:
            error = str(problem)
        hold(settle)
        elapsed = time.time() - started
        pid_after = self.app_pid()
        cpu_after = self.cpu_seconds(pid_after)
        try:
            self.ad("record", "stop", timeout=240)
        except Exception as problem:
            error = (error + "; " if error else "") + f"record stop: {problem}"
        hold(1.0)
        self.stop_logs(logs)
        text = (folder / f"{part}-log.txt").read_text(errors="replace")
        cpu_ms = round((cpu_after - cpu_before) * 1000) if cpu_before is not None and cpu_after is not None and pid == pid_after else None
        return {"part": part, "captured": time.strftime("%H:%M:%S"), "input_starts_after_record_command_s": round(started - recording_started, 2), "error": error, "window_s": round(elapsed, 2), "app_cpu_ms": cpu_ms,
                "app_cpu_percent_of_one_core": round(cpu_ms / (elapsed * 10), 1) if cpu_ms is not None else None,
                "pagelab": parse_pagelab(text), "recording": f"{name}/{part}.mp4", **extra}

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
        self.ad("press", selector)

    def scenario(self, name):
        tabs = 'role=button label="Tabs"'
        card = 'role=button label="Long Read"'
        new_tab = 'role=button label="New Tab"'
        if name == "cold-start":
            parts = []
            for attempt in range(1, 4):
                self.mac(f"xcrun simctl terminate {self.udid} {IOS_BUNDLE} || true")
                hold(2.0)
                part = self.window(name, f"run{attempt}", lambda folder: {"open_command_ms": self.launch()}, settle=3.0)
                parts.append(part)
            return parts
        if name == "warm-start":
            self.ready_on_page()
            parts = []
            for attempt in range(1, 4):
                self.ad("home")
                hold(2.0)

                def act(folder):
                    started = time.time()
                    self.ad("open", IOS_BUNDLE)
                    return {"open_command_ms": round((time.time() - started) * 1000)}
                parts.append(self.window(name, f"run{attempt}", act, settle=2.0))
            return parts
        if name == "deck-open-close":
            self.ready_on_page()

            def act(folder):
                for _ in range(5):
                    self.press(tabs)
                    hold(1.3)
                    self.press(card)
                    hold(1.3)
            return [self.window(name, "main", act)]
        if name == "tab-switch":
            self.ready_on_page()

            def act(folder):
                for _ in range(3):
                    self.ad("gesture", "pan", 90, 829, 230, 0, 220)
                    hold(1.3)
                for _ in range(3):
                    self.ad("gesture", "pan", 320, 829, -230, 0, 220)
                    hold(1.3)
            return [self.window(name, "main", act)]
        if name == "page-scroll":
            self.ready_on_page()

            def act(folder):
                for _ in range(6):
                    self.ad("gesture", "fling", "up", 201, 600, 450)
                    hold(0.9)
                for _ in range(3):
                    self.ad("gesture", "fling", "down", 201, 300, 450)
                    hold(0.9)
            return [self.window(name, "main", act, settle=2.0)]
        if name == "url-bar-collapse-expand":
            self.ready_on_page()

            def act(folder):
                for _ in range(4):
                    self.ad("gesture", "pan", 201, 600, 0, -200, 450)
                    hold(1.0)
                    self.ad("gesture", "pan", 201, 400, 0, 150, 450)
                    hold(1.0)
            return [self.window(name, "main", act)]
        if name == "search-tray-type":
            self.ready_on_page()

            def act(folder):
                for _ in range(3):
                    self.press(new_tab)
                    hold(1.2)
                    self.ad("type", "swift concurrency")
                    hold(1.0)
                    self.dismiss_system_tips()
                    self.ad("press", 201, 120)
                    hold(1.2)
            return [self.window(name, "main", act)]
        if name == "settings-sheet-drag":
            self.ready_on_page()
            self.press(tabs)
            hold(1.5)

            def act(folder):
                for _ in range(3):
                    self.press('role=button label="More"')
                    hold(0.9)
                    self.press('label="Settings"')
                    hold(1.6)
                    self.ad("gesture", "pan", 201, 90, 0, 650, 350)
                    hold(1.6)
            return [self.window(name, "main", act)]
        if name == "bar-swipe-to-deck":
            self.ready_on_page()

            def act(folder):
                for _ in range(4):
                    self.ad("gesture", "pan", 177, 829, 0, -380, 260)
                    hold(1.4)
                    self.press(card)
                    hold(1.4)
            return [self.window(name, "main", act)]
        if name == "mini-player":
            ensure_video_fixture(FIXTURES)
            run(["scp", "-q", str(FIXTURES / "clip.mp4"), f"{MAC_HOST}:/tmp/perf-hillclimb-fixtures/clip.mp4"], timeout=120)
            self.ready_on_page(VIDEO_PAGE)
            self.press('label="Play"')
            hold(2.0)

            def act(folder):
                self.press(tabs)
                hold(1.2)
                self.press('role=button label="Sintra - Wikipedia"')
                hold(2.5)
                shown = self.ad("snapshot")
                found = "mini" in shown.lower() or "Video" in shown
                self.press(tabs)
                hold(1.2)
                self.press('role=button label="Perf Video"')
                hold(1.5)
                return {"mini_player_seen_in_snapshot": found}
            return [self.window(name, "main", act)]
        if name == "pinch-zoom":
            self.ready_on_page()

            def act(folder):
                for _ in range(2):
                    self.ad("gesture", "pinch", "2.0", 201, 450)
                    hold(1.2)
                    self.ad("gesture", "pinch", "0.5", 201, 450)
                    hold(1.2)
            return [self.window(name, "main", act)]
        raise SystemExit(f"unknown scenario {name}")


def git_commit():
    result = run(["git", "-C", str(ROOT), "rev-parse", "HEAD"])
    return result.stdout.strip() or None


def build_bundle(platform, label, meta=None):
    out = OUT_ROOT / platform / label
    raw_path = out / "raw.json"
    raw = json.loads(raw_path.read_text()) if raw_path.exists() else {"scenarios": {}}
    summary_path = out / "summary.json"
    if summary_path.exists():
        analysed = json.loads(summary_path.read_text()).get("scenarios", {})
        for name, parts in raw["scenarios"].items():
            for part in parts:
                for earlier in analysed.get(name, []):
                    if earlier.get("part") == part.get("part") and earlier.get("recording") == part.get("recording") and earlier.get("captured") == part.get("captured"):
                        part.setdefault("recording_analysis", earlier.get("recording_analysis"))
    if meta:
        raw.update(meta)
    for name, parts in raw["scenarios"].items():
        for part in parts:
            frames_dir = out / "frames" / name / part.get("part", "main")
            if part.get("recording") and not (part.get("recording_analysis") and frames_dir.is_dir()):
                video = out / part["recording"]
                part["recording_analysis"] = recording_analysis(video, out / "frames" / name / part["part"])
            if part.get("recording"):
                part["frames"] = f"frames/{name}/{part['part']}/"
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
    for key in ("commit", "build", "device", "captured_at"):
        if raw.get(key):
            lines.append(f"- **{key}:** {raw[key] if not isinstance(raw[key], dict) else json.dumps(raw[key])}")
    if platform == "ios":
        lines += ["", "**Simulator timings are not device timings.** Frame pacing, GPU cost (Liquid Glass, blur), touch latency, thermals and launch from real storage don't carry over to an iPhone; animation lengths and the app's own JavaScript and layout work do. The simulator recording only gets a frame when the screen changes, so its cadence is a lower bound on smoothness, not a hitch count."]
    else:
        lines += ["", "Android numbers come from `dumpsys gfxinfo` (every frame the app's window rendered in the window, since a reset at its start), `framestats` (the last 120 or so frames of the window), the app's own UI-thread frame probe (`PAGELAB perf` lines), `am start -W` and `/proc/<pid>/stat`. The phone draws at 120 Hz, so a frame over 8.3 ms already misses a refresh."]
    lines += ["", "| scenario | part | frames | janky % | p50 | p90 | p95 | p99 | >8.3ms | >16.7ms | >33ms | start ms | app CPU % | settle ms | note |", "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for name in SCENARIO_NAMES:
        for part in raw["scenarios"].get(name, []):
            gfx = part.get("gfxinfo") or {}
            cadence = (part.get("recording_analysis") or {}).get("change_cadence_while_moving") or {}
            source = gfx if gfx.get("total_frames") else cadence
            start = (part.get("am_start") or {}).get("TotalTime") or (part.get("am_start") or {}).get("WaitTime") or part.get("open_command_ms")
            note = part.get("skipped") or part.get("error") or part.get("note") or ""
            lines.append("| " + " | ".join([name, part.get("part", ""), cell(source.get("total_frames", source.get("frames"))), cell(gfx.get("janky_percent")),
                                           cell(source.get("p50_ms")), cell(source.get("p90_ms")), cell(source.get("p95_ms")), cell(source.get("p99_ms")),
                                           cell(source.get("over_8_3_ms")), cell(source.get("over_16_7_ms")), cell(source.get("over_33_ms")), cell(start),
                                           cell(part.get("app_cpu_percent_of_one_core")), cell((part.get("recording_analysis") or {}).get("first_change_to_first_settle_ms")),
                                           str(note).replace("|", "/")[:160]]) + " |")
    lines += ["", "## The app's own UI-thread frame probe (`PAGELAB perf`, lab builds)", "", "| scenario | part | interaction | count | ui p50 | ui p90 | ui worst | ui slow frames | js p90 | renders |", "|---|---|---|---|---|---|---|---|---|---|"]
    for name in SCENARIO_NAMES:
        for part in raw["scenarios"].get(name, []):
            for interaction, values in (part.get("app_frame_probe") or {}).items():
                lines.append(f"| {name} | {part.get('part')} | {interaction} | {values['count']} | {cell(values['ui_p50_ms_median'])} | {cell(values['ui_p90_ms_median'])} | {cell(values['ui_max_ms_worst'])} | {cell(values['ui_slow_frames_total'])} | {values['js_p90_ms_median']} | {values['renders_median']} |")
    if raw.get("memory"):
        memory = raw["memory"]
        text = f"{memory} MB, the app process's total PSS from dumpsys meminfo" if platform == "android" else json.dumps(memory)
        lines += ["", f"Memory at the end of the run: {text}"]
    lines += ["", "Recordings are `<scenario>/<part>.mp4`; frames at 30 fps are `frames/<scenario>/<part>/NNNN.jpg` (frame n is at (n-1)/30 s). Raw dumps sit beside each recording.", ""]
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
    try:
        raw["device"] = driver.prepare_device()
        if install_target:
            driver.install(install_target)
        raw["commit"] = args.commit or raw.get("commit") or git_commit()
        raw["build"] = str(install_target) if install_target else raw.get("build")
        raw["captured_at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
        raw["harness_commit"] = git_commit()
        for name in scenario_list(args.only):
            log(f"{platform_name}: {name}")
            try:
                raw["scenarios"][name] = driver.scenario(name)
            except Exception as problem:
                raw["scenarios"][name] = [{"part": "main", "error": f"{type(problem).__name__}: {problem}"[:800]}]
                log(f"{name} failed: {problem}")
            save_raw(out, raw)
        raw["memory"] = driver.memory_mb() if platform_name == "android" else driver.memory()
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
    driver = Android(args.label, args.serial)
    server = FixtureServer()
    try:
        driver.prepare_device()
        if args.fresh:
            driver.ready_on_page()
        log(f"window open for {args.seconds} s: do the agentos steps for {args.scenario} now")
        part = driver.window(args.scenario, args.part, lambda folder: hold(args.seconds), settle=0.5)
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
    window.add_argument("seconds", type=float)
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
