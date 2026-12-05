import importlib.util
import pathlib
import re
import unittest

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("plan", HERE.parent / "plan.py")
plan = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plan)


class GenerationTests(unittest.TestCase):
    def test_the_digest_is_a_full_sha256(self):
        for name in ("mac-arm64", "linux-x64", "win-x64"):
            self.assertRegex(plan.generation(name, inventory=[]), r"^[0-9.]+-[0-9a-f]{64}$")

    def test_a_new_touched_path_is_a_new_generation(self):
        for name in ("mac-arm64", "linux-x64"):
            paths = ["chrome/browser/a.cc", "chrome/browser/b.cc"]
            self.assertEqual(plan.generation(name, inventory=paths), plan.generation(name, inventory=list(paths)))
            self.assertNotEqual(plan.generation(name, inventory=paths),
                                plan.generation(name, inventory=paths + ["chrome/browser/c.cc"]))

    def test_the_inventory_is_the_series_touched_paths(self):
        listing = "chromium one.patch:\n  chrome/b.cc\n  chrome/a.cc\nchromium two.patch:\n  chrome/a.cc\n"
        self.assertEqual(plan.touched_paths(listing), ["chrome/a.cc", "chrome/b.cc"])
        for name in ("mac-arm64", "linux-x64"):
            paths = plan.series_inventory(name)
            self.assertIn("chrome/browser/ungoogled_flag_entries.h", paths)
            self.assertEqual(paths, sorted(set(paths)))
        self.assertEqual(plan.series_inventory("win-x64"), [])

    def test_the_checkout_and_its_commit_agree(self):
        dirty = plan.git("status", "--porcelain", "--", "engine")
        if dirty:
            self.skipTest("engine/ has uncommitted changes")
        for name in ("mac-arm64", "linux-x64"):
            self.assertEqual(plan.generation(name), plan.generation(name, "HEAD"))

    def test_the_capture_scripts_are_seed_inputs(self):
        for name in ("mac-arm64", "linux-x64"):
            files, _ = plan.SEED_INPUTS[name]
            for path in ("engine/patches/series.py", "scripts/engine/run-capture.py", "scripts/engine/series-base-pack.py",
                         "scripts/engine/ci/series_inventory.py", "engine/patches/build/helium-pins.ini"):
                self.assertIn(path, files + plan.PINS)
                self.assertTrue((plan.ROOT / path).is_file(), path)
        self.assertTrue(re.fullmatch(r"[0-9a-f]{40}", plan.git("rev-parse", "HEAD")))


if __name__ == "__main__":
    unittest.main()
