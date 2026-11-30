import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
REPO = ROOT.parents[5]
STUBS = TESTS / "passwords_replace"
SOURCE = ROOT / "ac_passwords_replace.cc"
PATCH = REPO / "engine" / "patches" / "chromium-password-store-conditional-write.patch"
STORE = "components/password_manager/core/browser/password_store/"
SHIPPED = ("conditional_login_write.h", "conditional_login_write.cc")


def added_files(patch):
    files = {}
    current = None
    for line in patch.read_text().splitlines():
        if line.startswith(("+++ ", "diff --git ", "new file mode ")):
            current = None
        if line.startswith("+++ b/"):
            current = line[len("+++ b/"):]
            files.setdefault(current, [])
        elif line.startswith("--- "):
            continue
        elif current is not None and line.startswith("+"):
            files[current].append(line[1:])
        elif current is not None and not line.startswith(("@@", "\\")):
            files[current] = None
            current = None
    return {path: "\n".join(lines) + "\n" for path, lines in files.items() if lines is not None}


class PasswordsReplaceTests(unittest.TestCase):
    def test_the_patch_adds_the_decision_the_store_runs(self):
        added = added_files(PATCH)
        for name in SHIPPED:
            self.assertIn(STORE + name, added)
        helper = PATCH.read_text()
        self.assertIn("LoginDatabaseAsyncHelper::ConditionallyWriteLogin", helper)
        self.assertIn("CheckConditionalLoginWrite(write, rows)", helper)
        self.assertIn("transaction->Begin()", helper)
        self.assertIn("transaction->Rollback()", helper)
        self.assertIn("ActOnPasswordStoreChanges(FROM_HERE", helper)
        self.assertLess(helper.index("ActOnPasswordStoreChanges(FROM_HERE"), helper.index("transaction->Commit()"))

    @unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
    def test_conditional_writes_land_only_on_the_login_they_name(self):
        with tempfile.TemporaryDirectory(prefix="ardia-passwords-replace-") as directory:
            shipped = pathlib.Path(directory) / "shipped"
            added = added_files(PATCH)
            for name in SHIPPED:
                target = shipped / STORE / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(added[STORE + name])
            executable = pathlib.Path(directory) / "replace"
            compiled = subprocess.run([
                "clang++", "-std=c++20", "-Wall", "-Wextra", "-Werror", "-Wno-missing-field-initializers", "-g",
                "-fsanitize=address,undefined", "-fno-omit-frame-pointer",
                "-I", str(STUBS), "-I", str(shipped), "-I", str(ROOT.parents[2]),
                str(SOURCE), str(STUBS / "scenarios.cc"), str(shipped / STORE / "conditional_login_write.cc"),
                "-o", str(executable),
            ], capture_output=True, text=True, timeout=180)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("passwords replace scenarios passed", result.stdout)

    def test_replace_reaches_only_the_password_stores(self):
        text = SOURCE.read_text()
        self.assertIn("ProfilePasswordStoreFactory::GetForProfile", text)
        self.assertIn("AccountPasswordStoreFactory::GetForProfile", text)
        self.assertIn("ConditionallyWriteLogin", text)
        for other in ("PasswordsPrivateDelegate", "SavedPasswordsPresenter", "ChangeCredential", "AddPassword(",
                      "Reauth", "GetAllLogins", "UpdateLogins", "AddLogin(", "RemoveLogin("):
            self.assertNotIn(other, text)
        self.assertRegex(text, r"AC_PROFILE_CALL\(ac_passwords_replace, ardia::Sensitive\{")
        passwords = (ROOT / "ac_passwords.cc").read_text()
        self.assertNotIn("ac_passwords_replace", passwords)
        self.assertEqual(len(re.findall(r"^AC_PROFILE_CALL\(ac_passwords_replace\b", text, re.M)), 1)


if __name__ == "__main__":
    unittest.main()
