// Copyright 2026 Ardia. Apache-2.0.

#include <cassert>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <string>
#include <system_error>
#include <unistd.h>

#include "ardia/core/ac_page_script_report.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_cli_page_script_id.h"
#include "chrome/browser/ardia/ac_cli_tab_interceptors_policy.h"

namespace {

size_t CountStagingDirs(const std::filesystem::path& dir) {
  size_t count = 0;
  for (const auto& entry : std::filesystem::directory_iterator(dir)) {
    const std::string name = entry.path().filename().string();
    if (name.rfind(".ardia-dl-stage-", 0) == 0) {
      ++count;
    }
  }
  return count;
}

void TestPathValidationAncestorSymlinksAndRelocation() {
  std::string error;
  assert(!ardia::ValidateInterceptorPathSyntax("", &error));
  assert(!ardia::ValidateInterceptorPathSyntax("relative/file.txt", &error));
  assert(!ardia::ValidateInterceptorPathSyntax("/tmp/../etc/passwd", &error));
  assert(!ardia::ValidateInterceptorPathSyntax("/tmp/bad\nname", &error));
  assert(ardia::ValidateInterceptorPathSyntax("/tmp/ok.txt", &error));
  assert(ardia::ValidateInterceptorPathSyntax("C:\\temp\\ok.txt", &error));

  const std::filesystem::path dir =
      std::filesystem::temp_directory_path() /
      ("ardia-track-c-test-" + std::to_string(getpid()));
  std::error_code ec;
  std::filesystem::remove_all(dir, ec);
  const std::filesystem::path real_sub = dir / "real_sub";
  const std::filesystem::path dl_dir = dir / "downloads";
  assert(std::filesystem::create_directories(real_sub));
  assert(std::filesystem::create_directories(dl_dir));

  const std::filesystem::path real_file = real_sub / "sample.txt";
  {
    std::ofstream out(real_file);
    out << "hello";
  }
  const std::filesystem::path link_file = real_sub / "link.txt";
  std::filesystem::create_symlink(real_file, link_file, ec);
  assert(!ec);

  const std::filesystem::path link_dir = dir / "sym_ancestor";
  std::filesystem::create_directory_symlink(real_sub, link_dir, ec);
  assert(!ec);

  assert(ardia::ValidateInterceptorRegularFile(real_file.string(), &error));
  assert(!ardia::ValidateInterceptorRegularFile(link_file.string(), &error));
  assert(!ardia::ValidateInterceptorRegularFile((link_dir / "sample.txt").string(), &error));
  assert(!ardia::ValidateInterceptorRegularFile(real_sub.string(), &error));
  assert(!ardia::ValidateInterceptorRegularFile((real_sub / "missing.txt").string(), &error));

  assert(ardia::ValidateInterceptorDirectory(dl_dir.string(), &error));
  assert(!ardia::ValidateInterceptorDirectory(link_dir.string(), &error));
  assert(!ardia::ValidateInterceptorDirectory(real_file.string(), &error));

  const std::filesystem::path existing = dl_dir / "report.pdf";
  {
    std::ofstream out(existing);
    out << "original";
  }
  const std::filesystem::path src_dl = dir / "incoming.tmp";
  {
    std::ofstream out(src_dl);
    out << "new-download";
  }
  auto moved = ardia::RelocateDownloadFileNoOverwrite(
      src_dl.string(), dl_dir.string(), "../../evil/report.pdf");
  assert(moved.ok);
  assert(moved.final_path.find("1-report.pdf") != std::string::npos);
#if !defined(_WIN32)
  assert(std::filesystem::exists(src_dl));
#else
  assert(!std::filesystem::exists(src_dl));
#endif
  {
    std::ifstream in(existing);
    std::string keep;
    in >> keep;
    assert(keep == "original");
  }
  {
    std::ifstream in(moved.final_path);
    std::string content;
    in >> content;
    assert(content == "new-download");
  }

  auto second = ardia::RelocateDownloadFileNoOverwrite(
      moved.final_path, dl_dir.string(), "report.pdf");
  assert(second.ok);
  assert(second.final_path.find("2-report.pdf") != std::string::npos);
  assert(CountStagingDirs(dl_dir) == 0);
  {
    std::ifstream in(second.final_path);
    std::string content;
    in >> content;
    assert(content == "new-download");
  }

  const std::filesystem::path full_dir = dir / "full_collisions";
  assert(std::filesystem::create_directories(full_dir));
  for (int i = 0; i < 1000; ++i) {
    const std::string name =
        i == 0 ? "coll.bin" : (std::to_string(i) + "-coll.bin");
    std::ofstream f(full_dir / name);
  }
  auto exhausted = ardia::RelocateDownloadFileNoOverwrite(
      src_dl.string(), full_dir.string(), "coll.bin");
  assert(!exhausted.ok);
  assert(CountStagingDirs(full_dir) == 0);
  assert(std::filesystem::exists(src_dl));

  auto sym_dst = ardia::RelocateDownloadFileNoOverwrite(
      moved.final_path, link_dir.string(), "report.pdf");
  assert(!sym_dst.ok);
  assert(std::filesystem::exists(moved.final_path));

  auto missing_dst = ardia::RelocateDownloadFileNoOverwrite(
      moved.final_path, (dir / "vanished-dir").string(), "report.pdf");
  assert(!missing_dst.ok);
  assert(std::filesystem::exists(moved.final_path));

#if !defined(_WIN32)
  int dir_fd = ardia::OpenValidatedDirectoryFd(dl_dir.string(), false, &error);
  assert(dir_fd >= 0);
  ::close(dir_fd);
  assert(ardia::OpenValidatedDirectoryFd(link_dir.string(), false, &error) < 0);
  std::string canonical_regular;
  assert(ardia::ResolveValidatedInterceptorRegularFile(
      moved.final_path, &canonical_regular, &error));
  assert(!canonical_regular.empty());
  assert(!ardia::ResolveValidatedInterceptorRegularFile(
      (link_dir / "secret.txt").string(), &canonical_regular, &error));

  const std::filesystem::path fifo_path = dir / "nonblocking.fifo";
  assert(::mkfifo(fifo_path.c_str(), 0600) == 0);
  assert(!ardia::ResolveValidatedInterceptorRegularFile(
      fifo_path.string(), &canonical_regular, &error));
  auto fifo_reloc = ardia::RelocateDownloadFileNoOverwrite(
      fifo_path.string(), dl_dir.string(), "fifo.bin");
  assert(!fifo_reloc.ok);
#endif
#if defined(__APPLE__)
  const std::filesystem::path q_src = dir / "quarantined.txt";
  {
    std::ofstream out(q_src);
    out << "quarantine-payload";
  }
  const char q_val[] = "0081;65a00000;Ardia;1234";
  assert(::setxattr(q_src.c_str(), "com.apple.quarantine", q_val,
                    sizeof(q_val) - 1, 0, 0) == 0);
  const std::filesystem::path q_copy_dst = dl_dir / "xattr-direct.txt";
  int q_sfd = ::open(q_src.c_str(), O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC);
  int q_dfd = ::open(q_copy_dst.c_str(), O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0600);
  assert(q_sfd >= 0 && q_dfd >= 0);
  assert(ardia::PreservePosixXattrs(q_sfd, q_dfd, &error));
  char q_got[64] = {};
  const ssize_t q_len =
      ::fgetxattr(q_dfd, "com.apple.quarantine", q_got, sizeof(q_got) - 1, 0, 0);
  assert(q_len == static_cast<ssize_t>(sizeof(q_val) - 1));
  assert(std::string_view(q_got, static_cast<size_t>(q_len)) == q_val);
  assert(!ardia::PreservePosixXattrs(q_sfd, -1, &error));
  ::close(q_sfd);
  ::close(q_dfd);
  auto q_moved =
      ardia::RelocateDownloadFileNoOverwrite(q_src.string(), dl_dir.string(), "quarantined.txt");
  assert(q_moved.ok);
  assert(CountStagingDirs(dl_dir) == 0);
  char q_moved_got[64] = {};
  const ssize_t q_moved_len = ::getxattr(
      q_moved.final_path.c_str(), "com.apple.quarantine", q_moved_got,
      sizeof(q_moved_got) - 1, 0, 0);
  assert(q_moved_len == static_cast<ssize_t>(sizeof(q_val) - 1));

  const std::filesystem::path acl_dir = dir / "acl_inherit_dir";
  assert(std::filesystem::create_directories(acl_dir));
  assert(::chmod(acl_dir.c_str(), 0700) == 0);
  uuid_t everyone_uuid = {};
  assert(::mbr_gid_to_uuid(12, everyone_uuid) == 0);
  int acl_dir_fd = ::open(acl_dir.c_str(), O_RDONLY | O_DIRECTORY | O_CLOEXEC);
  assert(acl_dir_fd >= 0);
  acl_t inherit_acl = ::acl_init(1);
  assert(inherit_acl != nullptr);
  acl_entry_t inherit_entry = nullptr;
  assert(::acl_create_entry(&inherit_acl, &inherit_entry) == 0);
  assert(::acl_set_tag_type(inherit_entry, ACL_EXTENDED_ALLOW) == 0);
  assert(::acl_set_qualifier(inherit_entry, everyone_uuid) == 0);
  acl_permset_t inherit_perms = nullptr;
  assert(::acl_get_permset(inherit_entry, &inherit_perms) == 0);
  assert(::acl_add_perm(inherit_perms, ACL_READ_DATA) == 0);
  acl_flagset_t inherit_flags = nullptr;
  assert(::acl_get_flagset_np(inherit_entry, &inherit_flags) == 0);
  assert(::acl_add_flag_np(inherit_flags, ACL_ENTRY_DIRECTORY_INHERIT) == 0);
  assert(::acl_add_flag_np(inherit_flags, ACL_ENTRY_FILE_INHERIT) == 0);
  assert(::acl_set_fd_np(acl_dir_fd, inherit_acl, ACL_TYPE_EXTENDED) == 0);
  ::acl_free(inherit_acl);
  assert(::mkdirat(acl_dir_fd, "raw_child", 0700) == 0);
  int raw_child_fd = ::openat(acl_dir_fd, "raw_child",
                              O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
  assert(raw_child_fd >= 0);
  bool child_has_acl_before = false;
  assert(ardia::HasPosixExtendedAclEntries(raw_child_fd, &child_has_acl_before, &error));
  assert(child_has_acl_before);
  assert(ardia::StripAndVerifyPrivateStageAcl(raw_child_fd, &error));
  bool child_has_acl_after = true;
  assert(ardia::HasPosixExtendedAclEntries(raw_child_fd, &child_has_acl_after, &error));
  assert(!child_has_acl_after);
  ::close(raw_child_fd);
  assert(::unlinkat(acl_dir_fd, "raw_child", AT_REMOVEDIR) == 0);
  ::close(acl_dir_fd);
  auto acl_reloc = ardia::RelocateDownloadFileNoOverwrite(
      src_dl.string(), acl_dir.string(), "acl-ok.bin");
  assert(acl_reloc.ok);
  assert(CountStagingDirs(acl_dir) == 0);

  const std::filesystem::path acl_write_dir = dir / "acl_write_dir";
  assert(std::filesystem::create_directories(acl_write_dir));
  assert(::chmod(acl_write_dir.c_str(), 0700) == 0);
  int acl_wfd = ::open(acl_write_dir.c_str(), O_RDONLY | O_DIRECTORY | O_CLOEXEC);
  assert(acl_wfd >= 0);
  acl_t write_acl = ::acl_init(1);
  assert(write_acl != nullptr);
  acl_entry_t write_entry = nullptr;
  assert(::acl_create_entry(&write_acl, &write_entry) == 0);
  assert(::acl_set_tag_type(write_entry, ACL_EXTENDED_ALLOW) == 0);
  assert(::acl_set_qualifier(write_entry, everyone_uuid) == 0);
  acl_permset_t write_perms = nullptr;
  assert(::acl_get_permset(write_entry, &write_perms) == 0);
  assert(::acl_add_perm(write_perms, ACL_ADD_FILE) == 0);
  assert(::acl_add_perm(write_perms, ACL_DELETE_CHILD) == 0);
  assert(::acl_set_fd_np(acl_wfd, write_acl, ACL_TYPE_EXTENDED) == 0);
  ::acl_free(write_acl);
  ::close(acl_wfd);
  auto acl_blocked = ardia::RelocateDownloadFileNoOverwrite(
      src_dl.string(), acl_write_dir.string(), "blocked.bin");
  assert(!acl_blocked.ok);
  assert(CountStagingDirs(acl_write_dir) == 0);
#endif
#if !defined(_WIN32)
  const std::filesystem::path shared_dir = dir / "shared_non_sticky";
  assert(std::filesystem::create_directories(shared_dir));
  assert(::chmod(shared_dir.c_str(), 0777) == 0);
  int shared_fd = ::open(shared_dir.c_str(), O_RDONLY | O_DIRECTORY | O_CLOEXEC);
  assert(shared_fd >= 0);
  struct stat shared_st;
  assert(::fstat(shared_fd, &shared_st) == 0);
  assert(!ardia::VerifySafeDownloadStagingDir(shared_fd, shared_st, &error));
#if !defined(__linux__) || !defined(O_TMPFILE)
  auto shared_refused = ardia::RelocateDownloadFileNoOverwrite(
      src_dl.string(), shared_dir.string(), "shared.bin");
  assert(!shared_refused.ok);
  assert(CountStagingDirs(shared_dir) == 0);
#endif
  assert(::chmod(shared_dir.c_str(), 01777) == 0);
  assert(::fstat(shared_fd, &shared_st) == 0);
  assert(ardia::VerifySafeDownloadStagingDir(shared_fd, shared_st, &error));
  ::close(shared_fd);
  auto sticky_ok = ardia::RelocateDownloadFileNoOverwrite(
      src_dl.string(), shared_dir.string(), "sticky.bin");
  assert(sticky_ok.ok);
  assert(CountStagingDirs(shared_dir) == 0);
#endif

  assert(ardia::SanitizeDownloadFilename("../../evil/report.pdf") == "report.pdf");
  assert(ardia::SanitizeDownloadFilename("...hidden") == "hidden");
  assert(ardia::SanitizeDownloadFilename("///") == "download");
  assert(ardia::SanitizeDownloadFilename("CON") == "download-CON");
  assert(ardia::SanitizeDownloadFilename("nul.txt") == "download-nul.txt");
  assert(ardia::SanitizeDownloadFilename("COM1.pdf") == "download-COM1.pdf");
  assert(ardia::SanitizeDownloadFilename("lpt9") == "download-lpt9");
  assert(ardia::SanitizeDownloadFilename("COM\xC2\xB9.txt") ==
         "download-COM\xC2\xB9.txt");
  assert(ardia::SanitizeDownloadFilename("LPT\xC2\xB2.txt") ==
         "download-LPT\xC2\xB2.txt");
  assert(ardia::SanitizeDownloadFilename("com\xC2\xB3") ==
         "download-com\xC2\xB3");
  assert(ardia::SanitizeDownloadFilename("aux .doc") == "download-aux .doc");
  assert(ardia::SanitizeDownloadFilename("report.pdf...  ") == "report.pdf");

  assert(ardia::WindowsParentDirectory(L"\\\\?\\C:\\report.txt") ==
         L"\\\\?\\C:\\");
  assert(ardia::WindowsParentDirectory(L"\\\\?\\C:\\dl\\report.txt") ==
         L"\\\\?\\C:\\dl");
  assert(ardia::WindowsParentDirectory(L"C:\\report.txt") == L"C:\\");
  assert(ardia::WindowsParentDirectory(L"\\\\?\\UNC\\srv\\share\\a.txt") ==
         L"\\\\?\\UNC\\srv\\share");

  const std::string long_msg(5000, 'a');
  assert(ardia::ClipUtf8Text(long_msg, ardia::kMaxCapturedDialogTextBytes).size() ==
         ardia::kMaxCapturedDialogTextBytes);

  std::filesystem::remove_all(dir, ec);
}

void TestInterceptorPolicyParsingAndSafePermissions() {
  assert(ardia::IsNonSensitivePermissionKind("sensors"));
  assert(ardia::IsNonSensitivePermissionKind("keyboardLock"));
  assert(!ardia::IsNonSensitivePermissionKind("notifications"));
  assert(!ardia::IsNonSensitivePermissionKind("multipleDownloads"));
  assert(!ardia::IsNonSensitivePermissionKind("idleDetection"));
  assert(!ardia::IsNonSensitivePermissionKind("windowManagement"));
  assert(!ardia::IsNonSensitivePermissionKind("diskQuota"));
  assert(!ardia::IsNonSensitivePermissionKind("pointerLock"));
  assert(!ardia::IsNonSensitivePermissionKind("clipboard"));
  assert(!ardia::IsNonSensitivePermissionKind("midi"));
  assert(!ardia::IsNonSensitivePermissionKind("storageAccess"));
  assert(!ardia::IsNonSensitivePermissionKind("camera"));
  assert(!ardia::IsNonSensitivePermissionKind("microphone"));
  assert(!ardia::IsNonSensitivePermissionKind("location"));
  assert(!ardia::IsNonSensitivePermissionKind("fileSystem"));
  assert(!ardia::IsNonSensitivePermissionKind("localFonts"));
  assert(!ardia::IsNonSensitivePermissionKind("identityProvider"));
  assert(!ardia::IsNonSensitivePermissionKind("protocolHandler"));

  const ardia::TabInterceptorPolicy defaults =
      ardia::OwnedTabDefaultInterceptorPolicy();
  assert(defaults.AnyEnabled());
  assert(defaults.dialog.mode == ardia::DialogPolicyMode::kAuto);
  assert(!defaults.dialog.accept);
  assert(defaults.file_chooser.mode == ardia::FileChooserPolicyMode::kCancel);
  assert(defaults.download.mode == ardia::DownloadPolicyMode::kRecord);
  assert(defaults.permission.mode == ardia::PermissionPolicyMode::kDeny);

  ardia::TabInterceptorPolicy policy = defaults;
  std::string error;

  base::DictValue partial;
  partial.Set("dialogs", base::DictValue()
                             .Set("mode", "queue")
                             .Set("accept", true)
                             .Set("promptText", "yes")
                             .Set("timeoutMs", 5000));
  assert(ardia::ParseInterceptorPolicyPatch(partial, &policy, false, &error));
  assert(policy.dialog.mode == ardia::DialogPolicyMode::kQueue);
  assert(policy.file_chooser.mode == ardia::FileChooserPolicyMode::kCancel);
  assert(policy.download.mode == ardia::DownloadPolicyMode::kRecord);
  assert(policy.permission.mode == ardia::PermissionPolicyMode::kDeny);

  base::DictValue allow_ok;
  allow_ok.Set("permissions",
               base::DictValue()
                   .Set("mode", "allowlist")
                   .Set("allow",
                        base::ListValue().Append("sensors").Append("keyboardLock")));
  assert(ardia::ParseInterceptorPolicyPatch(allow_ok, &policy, false, &error));

  for (const char* forbidden : {"camera", "clipboard", "midi", "storageAccess",
                                "notifications", "multipleDownloads",
                                "idleDetection", "windowManagement",
                                "diskQuota", "pointerLock"}) {
    base::DictValue bad_perm;
    bad_perm.Set("permissions",
                 base::DictValue()
                     .Set("mode", "allowlist")
                     .Set("allow", base::ListValue().Append(forbidden)));
    assert(!ardia::ParseInterceptorPolicyPatch(bad_perm, &policy, false, &error));
  }

  base::DictValue bad_timeout;
  bad_timeout.Set("dialogs",
                  base::DictValue().Set("mode", "queue").Set("timeoutMs", 50));
  assert(!ardia::ParseInterceptorPolicyPatch(bad_timeout, &policy, false, &error));

  ardia::InterceptorPolicyGate gate;
  const uint64_t async_seq = gate.BeginUpdate();
  assert(gate.IsCurrentRequest(async_seq));
  const uint64_t sync_cancel_seq = gate.BeginUpdate();
  assert(gate.IsCurrentRequest(sync_cancel_seq));
  assert(!gate.IsCurrentRequest(async_seq));

  const uint64_t committed_ver = gate.MarkApplied();
  const uint64_t inflight_async_req = gate.BeginUpdate();
  assert(gate.IsCurrentRequest(inflight_async_req));
  const uint64_t chooser_captured_ver = gate.applied_version;
  assert(chooser_captured_ver == committed_ver);
  assert(gate.IsCurrentApplied(chooser_captured_ver));
  const uint64_t newer_committed_ver = gate.MarkApplied();
  assert(newer_committed_ver != chooser_captured_ver);
  assert(!gate.IsCurrentApplied(chooser_captured_ver));

  assert(ardia::FileChooserOriginAllowed(true, false, false, true));
  assert(ardia::FileChooserOriginAllowed(true, true, true, false));
  assert(ardia::FileChooserOriginAllowed(false, false, false, true));
  assert(!ardia::FileChooserOriginAllowed(false, false, false, false));
  assert(!ardia::FileChooserOriginAllowed(false, true, false, true));
  assert(!ardia::FileChooserOriginAllowed(false, false, true, true));

  ardia::ArmedFileChooserBinding unarmed;
  assert(!unarmed.Matches(false, "https://a.example", 1));
  assert(!unarmed.Matches(true, "", 0));

  ardia::ArmedFileChooserBinding armed_a;
  armed_a.valid = true;
  armed_a.opaque = false;
  armed_a.origin = "https://a.example";
  armed_a.nav_epoch = 1;
  assert(armed_a.Matches(false, "https://a.example", 1));
  assert(armed_a.Matches(false, "https://a.example", 2));
  assert(!armed_a.Matches(false, "https://b.example", 2));
  assert(!armed_a.Matches(true, "", 2));

  ardia::ArmedFileChooserBinding armed_opaque;
  armed_opaque.valid = true;
  armed_opaque.opaque = true;
  armed_opaque.nav_epoch = 3;
  assert(armed_opaque.Matches(true, "", 3));
  assert(!armed_opaque.Matches(true, "", 4));
  assert(!armed_opaque.Matches(false, "https://a.example", 4));

  const std::vector<std::string> armed = {"/tmp/a.txt"};
  ardia::FileChooserPolicy consumed_once;
  consumed_once.mode = ardia::FileChooserPolicyMode::kCancel;
  consumed_once.once = true;
  assert(ardia::ShouldFinishFileChooser(true, false, true, true, true,
                                        consumed_once, armed));
  assert(!ardia::ShouldFinishFileChooser(
      true, false, true, gate.IsCurrentApplied(chooser_captured_ver), true,
      consumed_once, armed));
  assert(!ardia::ShouldFinishFileChooser(false, false, true, true, true,
                                         consumed_once, armed));
  assert(!ardia::ShouldFinishFileChooser(true, true, true, true, true,
                                         consumed_once, armed));
  assert(!ardia::ShouldFinishFileChooser(true, false, false, true, true,
                                         consumed_once, armed));
  assert(!ardia::ShouldFinishFileChooser(true, false, true, false, true,
                                         consumed_once, armed));

  ardia::FileChooserPolicy persistent;
  persistent.mode = ardia::FileChooserPolicyMode::kFiles;
  persistent.once = false;
  persistent.files = armed;
  assert(ardia::ShouldFinishFileChooser(true, false, true, true, false,
                                        persistent, armed));
  persistent.files = {"/tmp/b.txt"};
  assert(!ardia::ShouldFinishFileChooser(true, false, true, true, false,
                                         persistent, armed));
  persistent.mode = ardia::FileChooserPolicyMode::kCancel;
  persistent.files = armed;
  assert(!ardia::ShouldFinishFileChooser(true, false, true, true, false,
                                         persistent, armed));
}

void TestPageScriptReportAndReply() {
  ardiacore::PageScriptReport<std::string> report;
  report.Installed("doc-1", 123);
  assert(!report.Ready("doc-1"));
  report.Committed("doc-1");
  assert(report.Ready("doc-1"));
  auto taken = report.Take();
  assert(taken.first == "doc-1" && taken.second == 123);
  assert(!report.Ready("doc-1"));
  auto released = report.Released();
  assert(released && *released == "doc-1");
  assert(!report.Released().has_value());

  std::string expected = "doc-1";
  auto matched =
      ardia::PageScriptIdReply(std::string("doc-1"), 123, &expected);
  assert(matched.has_value());
  assert(*matched->FindString("documentId") == "doc-1");
  assert(*matched->FindString("scriptId") == "123");
  std::string wrong = "doc-2";
  auto mismatched =
      ardia::PageScriptIdReply(std::string("doc-1"), 123, &wrong);
  assert(!mismatched.has_value());
}

}

int main() {
  TestPathValidationAncestorSymlinksAndRelocation();
  TestInterceptorPolicyParsingAndSafePermissions();
  TestPageScriptReportAndReply();
  std::cout << "track c interceptor scenarios passed\n";
  return 0;
}
