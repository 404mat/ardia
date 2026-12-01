import pathlib
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
STUBS = TESTS / "cookies_import"
SOURCE = ROOT / "ac_cookies.cc"


class CookiesImportTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
    def test_carry_back_keeps_chromiums_same_site_and_host_only_cookies(self):
        with tempfile.TemporaryDirectory(prefix="ardia-cookies-import-") as directory:
            executable = pathlib.Path(directory) / "cookies-import"
            compiled = subprocess.run([
                "clang++", "-std=c++20", "-Wall", "-Wextra", "-Werror", "-g",
                "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined", "-fno-omit-frame-pointer",
                "-I", str(STUBS), "-I", str(ROOT.parents[2]),
                str(SOURCE), str(STUBS / "scenarios.cc"), "-o", str(executable),
            ], capture_output=True, text=True, timeout=180)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("cookies import scenarios passed", result.stdout)


if __name__ == "__main__":
    unittest.main()
