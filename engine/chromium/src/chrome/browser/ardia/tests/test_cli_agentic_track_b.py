import pathlib
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
TRACK_B = TESTS / "cli_agentic_track_b"
TRACK_B_STUBS = TRACK_B / "stubs"
FASTPATHS = TESTS / "cli_fastpaths"
MEDIA_LEAN = TESTS / "cli_media_lean"

SANITIZED = [
    "clang++",
    "-std=c++20",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-Wno-unused-parameter",
    "-Wno-unused-private-field",
    "-g",
    "-O2",
    "-fsanitize=address,undefined",
    "-fno-sanitize-recover=all",
    "-fno-omit-frame-pointer",
]


def build_and_run(test, sources, includes, passed):
    with tempfile.TemporaryDirectory(prefix="ardia-cli-track-b-") as directory:
        executable = pathlib.Path(directory) / "scenarios"
        flags = [flag for include in includes for flag in ("-I", str(include))]
        compiled = subprocess.run(
            [*SANITIZED, *flags, *map(str, sources), "-o", str(executable)],
            capture_output=True,
            text=True,
            timeout=180,
        )
        test.assertEqual(compiled.returncode, 0, compiled.stderr)
        result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=60)
        test.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        test.assertIn(passed, result.stdout)


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class CliAgenticTrackBTests(unittest.TestCase):
    def test_page_delta_and_ref_store_under_sanitizers(self):
        build_and_run(
            self,
            [
                ROOT / "ac_cli_page_model.cc",
                ROOT / "ac_cli_ref_store.cc",
                ROOT / "ac_cli_page_delta.cc",
                ROOT / "ac_cli_tab_report.cc",
                TRACK_B / "page_delta_scenarios.cc",
            ],
            [TRACK_B_STUBS, FASTPATHS, ROOT.parents[2]],
            "track b page delta scenarios passed",
        )

    def test_network_ring_and_page_signals_under_sanitizers(self):
        build_and_run(
            self,
            [
                ROOT / "ac_cli_network_ring.cc",
                ROOT / "ac_cli_console_ring.cc",
                ROOT / "ac_cli_page_signals.cc",
                TRACK_B / "network_ring_scenarios.cc",
            ],
            [TRACK_B_STUBS, FASTPATHS, ROOT.parents[2]],
            "track b network ring scenarios passed",
        )

    def test_screenshot_som_ref_crop_and_hash_under_sanitizers(self):
        build_and_run(
            self,
            [
                ROOT / "ac_cli_page_model.cc",
                ROOT / "ac_cli_ref_store.cc",
                ROOT / "ac_cli_page_delta.cc",
                ROOT / "ac_cli_screenshot.cc",
                ROOT / "ac_cli_screenshot_args.cc",
                ROOT / "ac_cli_screenshot_budget.cc",
                ROOT / "ac_cli_screenshot_encode.cc",
                ROOT / "ac_cli_screenshot_frames.cc",
                ROOT / "ac_cli_screenshot_som.cc",
                ROOT / "ac_cli_devtools_sessions.cc",
                TRACK_B / "screenshot_som_scenarios.cc",
            ],
            [TRACK_B_STUBS, MEDIA_LEAN, ROOT.parents[2]],
            "track b screenshot som scenarios passed",
        )

    def test_atomic_act_settle_observe_under_sanitizers(self):
        build_and_run(
            self,
            [
                ROOT / "ac_cli_page_model.cc",
                ROOT / "ac_cli_ref_store.cc",
                ROOT / "ac_cli_page_delta.cc",
                ROOT / "ac_cli_console_ring.cc",
                ROOT / "ac_cli_network_ring.cc",
                ROOT / "ac_cli_act_args.cc",
                ROOT / "ac_cli_act.cc",
                TRACK_B / "act_scenarios.cc",
            ],
            [TRACK_B / "act_stubs", TRACK_B_STUBS, FASTPATHS, ROOT.parents[2]],
            "track b act scenarios passed",
        )


if __name__ == "__main__":
    unittest.main()
