import pathlib
import re
import unittest


ROOT = pathlib.Path(__file__).resolve().parent.parent
SOURCE = (ROOT / "ac_extensions_reload.cc").read_text()


def body(signature):
    start = SOURCE.index(signature)
    opened = SOURCE.index("{", start)
    depth = 0
    for index in range(opened, len(SOURCE)):
        depth += {"{": 1, "}": -1}.get(SOURCE[index], 0)
        if depth == 0:
            return SOURCE[opened : index + 1]
    raise AssertionError(f"{signature} never closes")


class ExtensionsReloadTests(unittest.TestCase):
    def test_the_reload_id_is_checked_off_the_ui_thread_before_anything_loads(self):
        call = body("AC_PROFILE_CALL(ac_extensions_reload)")
        self.assertNotIn("UnpackedInstaller", call)
        self.assertIn("base::ThreadPool::PostTaskAndReplyWithResult", call)
        self.assertIn("base::MayBlock()", call)
        self.assertLess(call.index("&ardia::ReloadIdProblem"), call.index("&ardia::ReloadChecked"))

    def test_the_id_check_matches_how_chromium_derives_unpacked_ids(self):
        check = body("std::string ReloadIdProblem(")
        self.assertIn("extensions::file_util::LoadManifest", check)
        self.assertIn("manifest_keys::kPublicKey", check)
        self.assertIn("Extension::ParsePEMKeyBytes", check)
        self.assertIn("crx_file::id_util::GenerateId(", check)
        self.assertLess(
            check.index("base::MakeAbsoluteFilePath"),
            check.index("crx_file::id_util::GenerateIdForPath"),
        )

    def test_loading_waits_for_a_passing_check_on_the_same_folder(self):
        checked = body("void ReloadChecked(")
        refusal = checked.index("if (!problem.empty())")
        self.assertLess(refusal, checked.index("installer->Load(load_path)"))
        self.assertIn("extension->path() != load_path", checked)
        self.assertLess(checked.index("GetIDs()"), checked.index("installer->Load(load_path)"))

    def test_a_mismatched_registration_is_undone_and_success_needs_the_replacement(self):
        loaded = body("void ReloadLoaded(")
        mismatch = loaded.index("loaded->id() != id")
        uninstall = loaded.index("UninstallExtension")
        self.assertLess(mismatch, uninstall)
        self.assertIn("installed_before.contains(loaded->id())", loaded)
        verified = loaded.index("GetInstalledExtension(id)")
        self.assertLess(verified, loaded.index("reply.Send"))
        self.assertRegex(loaded, re.compile(r"installed->path\(\) != loaded->path\(\)"))


if __name__ == "__main__":
    unittest.main()
