import pathlib
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
FASTPATHS_STUBS = TESTS / "cli_fastpaths"
TRACK_C_STUBS = TESTS / "cli_track_c"
ARDIACORE = ROOT.parents[4] / "ardiacore" / "src"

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


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class CliTrackCTests(unittest.TestCase):
    def run_binary(self, sources, includes, expected_line):
        with tempfile.TemporaryDirectory(prefix="ardia-cli-track-c-") as directory:
            executable = pathlib.Path(directory) / "scenarios"
            flags = [flag for inc in includes for flag in ("-I", str(inc))]
            compiled = subprocess.run(
                [*SANITIZED, *flags, *map(str, sources), "-o", str(executable)],
                capture_output=True,
                text=True,
                timeout=180,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run(
                [str(executable)],
                capture_output=True,
                text=True,
                timeout=60,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn(expected_line, result.stdout)

    def test_mojo_snapshot_and_hit_probe_parity_and_fallback(self):
        self.run_binary(
            [
                ROOT / "ac_cli_page_model.cc",
                ROOT / "ac_cli_ref_store.cc",
                ROOT / "ac_cli_tab_report.cc",
                ROOT / "ac_cli_mojo_snapshot.cc",
                ROOT / "ac_cli_mojo_hit_probe.cc",
                ROOT / "ac_cli_page_reader.cc",
                ROOT / "ac_cli_hit_probe.cc",
                TRACK_C_STUBS / "mojo_snapshot_scenarios.cc",
            ],
            [TRACK_C_STUBS, FASTPATHS_STUBS, ROOT.parents[2]],
            "track c mojo snapshot scenarios passed",
        )

    def test_agent_tab_interceptors_policy_and_host(self):
        self.run_binary(
            [
                TRACK_C_STUBS / "interceptor_policy_scenarios.cc",
            ],
            [TRACK_C_STUBS, FASTPATHS_STUBS, ARDIACORE, ROOT.parents[2]],
            "track c interceptor scenarios passed",
        )

    def test_cross_platform_fastpaths_unconditional_in_source(self):
        signals = (ROOT / "ac_cli_page_signals.cc").read_text()
        policy = (ROOT / "ac_cli_token_policy.cc").read_text()
        self.assertNotIn("BUILDFLAG(IS_MAC)", signals)
        self.assertNotIn("BUILDFLAG(IS_MAC)", policy)
        self.assertIn('"Ardia.setLeanMode"', signals)
        self.assertIn('"Ardia.pageScriptId"', signals)
        self.assertIn('"Ardia.setLeanMode"', policy)
        linux_host = (
            ROOT.parents[4] / "ardiacore-linux" / "src" / "ardia" / "linux" / "ac_linux_host.cc"
        ).read_text()
        gpui_return = linux_host.index("if (ardiacore::StartLinuxAppHost()) return;")
        for hook in (
            "ardia::InstallCliTabInterceptors();",
            "ardiacore::InstallLinuxAgentPermissionPrompts();",
            "g_ardia_will_create_subresource_url_loader_factory =",
            "g_ardia_linux_page_host_binder = &ardiacore::RegisterLinuxPageHostBinder;",
        ):
            self.assertIn(hook, linux_host)
            self.assertLess(linux_host.index(hook), gpui_return)
        perm_patch = (
            ROOT.parents[4] / "patches" / "chromium-agent-tab-interceptors.patch"
        ).read_text()
        self.assertIn("g_ardia_agent_suppress_permission_embargo", perm_patch)
        self.assertIn("uses_automatic_embargo", perm_patch)
        self.assertIn("NOT_EMBARGOED", perm_patch)
        perm_calls = (ROOT / "ac_cli_tab_interceptors_calls.cc").read_text()
        self.assertIn("delegate_->Ignore(options)", perm_calls)
        self.assertIn("ScopedAgentPermissionIgnore", perm_calls)
        self.assertIn("base::ThreadPool::PostTaskAndReplyWithResult", perm_calls)
        self.assertIn("IsCurrentTabInterceptorSeq", perm_calls)
        self.assertIn("ChromeSelectFilePolicy(contents).CanOpenSelectFileDialog()", perm_calls)
        self.assertIn("frame_origin.IsSameOriginWith(main_origin)", perm_calls)
        self.assertIn("CaptureFileChooserBinding", perm_calls)
        self.assertIn("armed.Matches(", perm_calls)
        interceptors_cc = (ROOT / "ac_cli_tab_interceptors.cc").read_text()
        self.assertIn("g_ardia_agent_suppress_permission_embargo =", interceptors_cc)
        self.assertIn("g_agent_ignoring_contents", interceptors_cc)
        self.assertIn("ResolveChooserPathsOnPool", interceptors_cc)
        self.assertIn("ShouldFinishFileChooser(", interceptors_cc)
        self.assertIn("IsCurrentAppliedPolicyVersion(", interceptors_cc)
        self.assertIn("applied_policy_version()", interceptors_cc)
        self.assertIn("FileChooserFrameAllowed(", interceptors_cc)
        self.assertIn("CanOpenSelectFileForContents(", interceptors_cc)
        self.assertIn("armed_chooser_", interceptors_cc)
        self.assertIn("primary_nav_epoch_", interceptors_cc)
        self.assertNotIn("ValidateInterceptorRegularFile", interceptors_cc)
        self.assertNotIn("ValidateInterceptorDirectory", interceptors_cc)
        fs_h = (ROOT / "ac_cli_tab_interceptors_fs.h").read_text()
        self.assertIn("acl_set_fd_np", fs_h)
        self.assertIn("acl_get_fd_np", fs_h)
        self.assertIn("system.posix_acl_access", fs_h)
        self.assertIn("VerifySafeDownloadStagingDir", fs_h)
        self.assertIn("ACL_DELETE_CHILD", fs_h)
        relocate_h = (ROOT / "ac_cli_tab_interceptors_relocate.h").read_text()
        self.assertIn("O_TMPFILE", relocate_h)
        self.assertIn("/proc/self/fd/", relocate_h)
        self.assertIn("StripAndVerifyPrivateStageAcl", relocate_h)
        self.assertIn("VerifySafeDownloadStagingDir", relocate_h)
        self.assertIn("mkdirat(dir_fd", relocate_h)
        self.assertIn(".ardia-dl-stage-", relocate_h)
        self.assertIn("AT_REMOVEDIR", relocate_h)
        self.assertIn("renameatx_np(stage_fd", relocate_h)
        self.assertIn("SYS_renameat2, stage_fd", relocate_h)
        self.assertIn("RENAME_NOREPLACE", relocate_h)
        self.assertIn('linkat(stage_fd, "payload"', relocate_h)
        self.assertIn('unlinkat(stage_fd, "payload", 0)', relocate_h)
        self.assertNotIn("src_dir_fd", relocate_h)
        self.assertNotIn("DeleteFileW", relocate_h)
        self.assertIn("GENERIC_READ | DELETE", relocate_h)
        self.assertIn("GENERIC_READ | GENERIC_WRITE | DELETE", relocate_h)
        self.assertIn("SetFileInformationByHandle(src_h, FileDispositionInfo", relocate_h)
        self.assertIn("SetFileInformationByHandle(dst_h, FileDispositionInfo", relocate_h)
        self.assertIn("FILE_SHARE_READ | FILE_SHARE_DELETE", relocate_h)
        self.assertIn("FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE", relocate_h)


if __name__ == "__main__":
    unittest.main()
