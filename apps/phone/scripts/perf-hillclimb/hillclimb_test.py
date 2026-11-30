import importlib.util
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("hillclimb", HERE / "hillclimb.py")
hillclimb = importlib.util.module_from_spec(spec)
spec.loader.exec_module(hillclimb)
FFMPEG = shutil.which("ffmpeg")


PATTERNS = {
    "page": "if(mod(floor(X/3)+floor(Y/6),2),40,220)",
    "other-page": "if(mod(floor(X/5),2),30,230)",
    "wash": "100+100*X/W",
}


def make_video(folder, colours, size="402x874", rate=10):
    parts = []
    for index, colour in enumerate(colours):
        clip = folder / f"part{index}.mp4"
        source = f"color=c=white:s={size}:r={rate}:d=1,format=gray,geq=lum='{PATTERNS[colour]}'" if colour in PATTERNS else f"color=c={colour}:s={size}:r={rate}:d=1"
        subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", source,
                        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-bf", "0", str(clip)], check=True)
        parts.append(clip)
    listing = folder / "parts.txt"
    listing.write_text("".join(f"file '{clip}'\n" for clip in parts))
    video = folder / "video.mp4"
    subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-f", "concat", "-safe", "0", "-i", str(listing), "-c", "copy", str(video)], check=True)
    return video


def shimmed_ffmpeg(folder, behaviour):
    real = FFMPEG
    shim = folder / "bin" / "ffmpeg"
    shim.parent.mkdir()
    shim.write_text(f"""#!{sys.executable}
import re, subprocess, sys
result = subprocess.run([{real!r}] + sys.argv[1:])
behaviour = {behaviour!r}
if behaviour == "fail":
    sys.exit(1)
if behaviour == "drop-level":
    for arg in sys.argv:
        found = re.search(r"file=(\\S+)$", arg)
        if found:
            lines = open(found.group(1)).read().splitlines(True)
            heads = [index for index, line in enumerate(lines) if line.startswith("frame:")]
            cut = heads[1]
            del lines[cut:heads[2]]
            open(found.group(1), "w").write("".join(lines))
sys.exit(result.returncode)
""")
    shim.chmod(0o755)
    return shim.parent


@unittest.skipUnless(FFMPEG, "ffmpeg isn't installed, so the decode checks can't run here")
class FrameDecode(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="hillclimb-test-"))
        self.video = make_video(self.folder, ["white", "white", "black"])
        self.path = os.environ["PATH"]

    def tearDown(self):
        os.environ["PATH"] = self.path
        shutil.rmtree(self.folder, ignore_errors=True)

    def test_every_frame_gets_its_change_level(self):
        rows, _ = hillclimb.frame_rows(self.video, size=hillclimb.IOS_POINTS, levels=hillclimb.IOS_STILL_LEVELS)
        self.assertEqual(len(rows), 30)
        self.assertTrue(all(row[2] is not None for row in rows[1:]))
        moved = [index for index, row in enumerate(rows) if (row[2] or 0) >= hillclimb.IOS_MOVED_POINTS]
        self.assertEqual(moved, [20])

    def test_a_failed_decode_is_refused_rather_than_used_in_part(self):
        os.environ["PATH"] = f"{shimmed_ffmpeg(self.folder, 'fail')}:{self.path}"
        with self.assertRaises(RuntimeError):
            hillclimb.frame_rows(self.video, size=hillclimb.IOS_POINTS, levels=hillclimb.IOS_STILL_LEVELS)

    def test_a_frame_without_a_change_level_is_refused_rather_than_read_as_still(self):
        os.environ["PATH"] = f"{shimmed_ffmpeg(self.folder, 'drop-level')}:{self.path}"
        with self.assertRaisesRegex(RuntimeError, "no change level"):
            hillclimb.frame_rows(self.video, size=hillclimb.IOS_POINTS, levels=hillclimb.IOS_STILL_LEVELS)


@unittest.skipUnless(FFMPEG, "ffmpeg isn't installed, so the usable-page checks can't run here")
class UsablePage(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="hillclimb-test-"))

    def tearDown(self):
        shutil.rmtree(self.folder, ignore_errors=True)

    def measure(self, colours, entries, end):
        video = make_video(self.folder, colours, size="402x874", rate=10)
        images = hillclimb.thumbnails(video)
        times = [index / 10 for index in range(len(images))]
        return hillclimb.usable_page(entries, times, images, end)

    def test_a_placeholder_that_gives_way_counts_from_the_final_page(self):
        found = self.measure(["white", "gray", "page"], [{"kind": "launch", "rec_s": 0.0}], 3.0)
        self.assertEqual(found[0]["usable_ms"], 2000)

    def test_a_page_that_changes_again_before_the_next_input_is_judged_by_the_final_page(self):
        found = self.measure(["white", "page", "other-page", "other-page"], [{"kind": "launch", "rec_s": 0.0}, {"kind": "tap", "rec_s": 3.9}], 4.0)
        self.assertEqual(found[0]["usable_ms"], 2000)

    def test_a_wash_or_title_card_that_holds_until_the_end_is_no_usable_page(self):
        found = self.measure(["white", "wash", "wash"], [{"kind": "launch", "rec_s": 0.0}], 3.0)
        self.assertIsNone(found[0]["usable_ms"])
        self.assertLess(found[0]["page_detail"], hillclimb.USABLE_MIN_DETAIL)

    def test_a_final_blank_page_never_counts(self):
        found = self.measure(["page", "white", "white"], [{"kind": "launch", "rec_s": 0.0}], 3.0)
        self.assertIsNone(found[0]["usable_ms"])

    def test_a_page_still_changing_at_the_next_input_has_no_usable_time(self):
        found = self.measure(["white", "gray", "page"], [{"kind": "launch", "rec_s": 0.0}, {"kind": "tap", "rec_s": 2.3}], 3.0)
        self.assertIsNone(found[0]["usable_ms"])


class Inputs(unittest.TestCase):
    def test_motion_that_stops_before_the_release_leaves_nothing_after_it(self):
        found = hillclimb.interactions_from([{"kind": "touch down", "rec_s": 1.0, "release_s": 1.3}], [1.05, 1.1], 3.0)
        self.assertEqual(found[0]["after_release_ms"], 0)
        self.assertEqual(found[0]["held_ms"], 300)

    def test_motion_that_runs_on_after_the_release_is_counted_from_it(self):
        found = hillclimb.interactions_from([{"kind": "touch down", "rec_s": 1.0, "release_s": 1.3}], [1.05, 1.2, 1.5], 3.0)
        self.assertEqual(found[0]["after_release_ms"], 200)


class Records(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="hillclimb-test-"))

    def tearDown(self):
        for path in self.folder.rglob("*"):
            path.chmod(stat.S_IRWXU)
        shutil.rmtree(self.folder, ignore_errors=True)

    def test_an_unreadable_telemetry_file_is_a_cache_miss_not_a_crash(self):
        telemetry = self.folder / "main.gesture-telemetry.json"
        telemetry.write_text('{"events": []}')
        telemetry.chmod(0)
        if os.access(telemetry, os.R_OK):
            self.skipTest("this user reads files without read permission, so the file can't be made unreadable")
        self.assertTrue(hillclimb.file_sha1(telemetry).startswith("unreadable"))
        self.assertEqual(hillclimb.telemetry_events(telemetry), [])
        self.assertIsNone(hillclimb.file_sha1(self.folder / "missing.json"))

    def test_a_memory_sampler_error_reaches_the_series_and_the_summary(self):
        point = hillclimb.memory_point("after idle-baseline", lambda: {"unit": "MB", "error": "agent-device perf memory sample: timed out"})
        self.assertEqual(point["error"], "agent-device perf memory sample: timed out")
        text = hillclimb.markdown("ios", "label", {"scenarios": {}, "memory_series": [point]})
        self.assertIn("unmeasured: agent-device perf memory sample: timed out", text)

    def test_a_physical_iphone_window_skips_the_log_check_it_cant_make(self):
        part = {"part": "main", "physical_device": True}
        hillclimb.check_state("ios", "deck-open-close", part, "")
        self.assertNotIn("invalid", part)
        self.assertIn("skipped", part["state_check"])

    def test_a_simulator_window_without_its_app_line_is_invalid(self):
        part = {"part": "main"}
        hillclimb.check_state("ios", "deck-open-close", part, "PAGELAB perf card open 900ms | js")
        self.assertIn("1 of the 5", part["invalid"])

    def test_a_window_where_another_build_ran_is_invalid(self):
        part = {"part": "run1"}
        hillclimb.check_build(part, "1796025820.5 I ReactNativeJS: PAGELAB build 15d17ce41aada1f2ab5c75941bcfb232a92e87df dirty: no", "4f41a30922f2a72ae6e42014aa972e8ecb8057bf")
        self.assertIn("15d17ce41", part["invalid"])
        same = {"part": "run2"}
        hillclimb.check_build(same, "ARDIA build 4f41a30922f2a72ae6e42014aa972e8ecb8057bf dirty: no", "4f41a3092")
        self.assertNotIn("invalid", same)
        self.assertEqual(same["build_check"], "the app logged build 4f41a3092, the bundle's commit")

    def test_a_physical_bundle_is_described_by_its_own_timing(self):
        text = hillclimb.markdown("ios", "label", {"scenarios": {}, "device": {"physical_iphone": "0000-0000"}})
        self.assertIn("A physical iPhone", text)
        self.assertNotIn("Simulator timings are not device timings", text)
        self.assertNotIn("status bar flashes at known Mac times", text)

    def test_a_partial_run_on_another_device_is_refused(self):
        out = self.folder / "ios" / "label"
        out.mkdir(parents=True)
        (out / "raw.json").write_text(json.dumps({"scenarios": {"idle-baseline": [{"part": "main"}]}, "commit": "abc", "build": "app",
                                                   "device_identity": "iOS simulator AAAA in the default device set on mac"}))

        class Driver:
            def __init__(self):
                self.out = out

            def identity(self):
                return "physical iPhone BBBB on mac"

            def prepare_device(self):
                raise AssertionError("the device was touched before the label was checked")

        args = type("Args", (), {"only": "cold-start", "commit": "abc", "label": "label"})()
        with self.assertRaisesRegex(SystemExit, "mix devices"):
            hillclimb.capture("ios", Driver(), args, "app")


class PhysicalIPhone(unittest.TestCase):
    def test_an_iphone_devicectl_cant_find_is_refused_even_though_its_error_names_the_udid(self):
        os.environ.setdefault("AGENT_DEVICE", "/bin/false")
        phone = hillclimb.IPhoneDevice("test-label-unwritten", "00008140-000000000000001C")
        phone.out.rmdir()
        answers = {"error": {"code": 1000, "userInfo": {"DeviceName": {"string": "00008140-000000000000001C"},
                                                         "NSLocalizedDescription": {"string": "The specified device was not found."}}}, "info": {}}
        phone.devicectl = lambda args, timeout=120: answers
        phone.mac = lambda command, timeout=120: self.fail(f"the Mac was asked to {command} before the iPhone was found")
        with self.assertRaisesRegex(SystemExit, "was not found"):
            phone.prepare_device()


if __name__ == "__main__":
    unittest.main(verbosity=2)
