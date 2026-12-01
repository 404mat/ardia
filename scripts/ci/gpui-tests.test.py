import contextlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("gpui_tests", Path(__file__).with_name("gpui-tests.py"))
gpui = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gpui)


class CoverageTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.reports = Path(temporary.name)
        self.state = "ardia-state/store/save"
        self.macos = "ardia-engine/auto_pip_hold/native_hold"
        self.harness = "ardia-ui/shots/@harness"
        self.visuals = [f"{package}/{target}/@harness" for package, target in gpui.VISUAL]
        self.ignored = "ardia-state/store/manual_probe"
        self.write("macos", [self.state, self.macos, self.harness], [self.macos], [self.ignored], 1)
        self.write("visual", self.visuals, self.visuals)
        for lane in gpui.PORTABLE:
            self.write(lane, [], [])
        self.write("state", [self.state], [self.state], [self.ignored])

    def write(self, lane, expected, passed, ignored=(), doctests=0):
        report = dict(expected=expected, passed=passed, ignored=ignored,
                      doctests=doctests, ignored_doctests=0)
        (self.reports / f"{lane}.json").write_text(json.dumps(report))

    def test_counts_each_test_harness_and_doctest_once(self):
        with contextlib.redirect_stdout(io.StringIO()) as output:
            gpui.verify(self.reports)
        self.assertIn("Coverage: 6/6 passed, 1 ignored", output.getvalue())

    def test_inode_reuse_check_stays_on_macos(self):
        self.assertEqual(
            gpui.owner("ardia-state", "ardia_state",
                       "downloads::tests::move_to_trash_only_moves_the_row_and_file_the_user_chose"),
            "macos",
        )

    def test_macos_engine_module_cases_are_preserved(self):
        macos = "macos::hosted::tests::hooks_install_only_on_the_main_thread"
        portable = "loader::tests::desktop_candidates_sit_next_to_the_executable"
        self.assertEqual(gpui.owner("ardia-engine", "ardia_engine", macos), "macos")
        self.assertEqual(gpui.owner("ardia-engine", "ardia_engine", portable), "support")

    def test_macos_keyboard_cases_are_preserved(self):
        macos = "tests::menus::holding_option_in_the_profiles_menu_opens_a_profile_in_a_new_window"
        portable = "tests::menus::an_open_reload_menu_follows_the_content_blocker"
        self.assertEqual(gpui.owner("ardia-ui", "ardia_ui", macos), "macos")
        self.assertEqual(gpui.owner("ardia-ui", "ardia_ui", portable), "ui")

    def test_linux_must_run_tests_skipped_on_macos(self):
        self.write("state", [], [])
        with contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(ValueError, "missing: .*ardia-state/store/save"):
                gpui.verify(self.reports)

    def test_visual_harness_must_run(self):
        self.write("visual", [], [])
        with contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(ValueError, "missing: .*ardia-ui/shots/@harness"):
                gpui.verify(self.reports)

    def test_same_case_twice_is_rejected(self):
        self.write("support", [self.state], [self.state])
        with contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(ValueError, "duplicate results: .*ardia-state/store/save"):
                gpui.verify(self.reports)


if __name__ == "__main__":
    unittest.main()
