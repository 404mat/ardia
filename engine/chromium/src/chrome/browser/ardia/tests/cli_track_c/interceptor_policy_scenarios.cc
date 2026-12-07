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
  assert(!std::filesystem::exists(src_dl));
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

  auto sym_dst = ardia::RelocateDownloadFileNoOverwrite(
      moved.final_path, link_dir.string(), "report.pdf");
  assert(!sym_dst.ok);
  assert(std::filesystem::exists(moved.final_path));

  auto missing_dst = ardia::RelocateDownloadFileNoOverwrite(
      moved.final_path, (dir / "vanished-dir").string(), "report.pdf");
  assert(!missing_dst.ok);
  assert(std::filesystem::exists(moved.final_path));

  assert(ardia::SanitizeDownloadFilename("../../evil/report.pdf") == "report.pdf");
  assert(ardia::SanitizeDownloadFilename("...hidden") == "hidden");
  assert(ardia::SanitizeDownloadFilename("///") == "download");

  const std::string long_msg(5000, 'a');
  assert(ardia::ClipUtf8Text(long_msg, ardia::kMaxCapturedDialogTextBytes).size() ==
         ardia::kMaxCapturedDialogTextBytes);

  std::filesystem::remove_all(dir, ec);
}

void TestInterceptorPolicyParsingAndSafePermissions() {
  assert(ardia::IsNonSensitivePermissionKind("notifications"));
  assert(ardia::IsNonSensitivePermissionKind("sensors"));
  assert(ardia::IsNonSensitivePermissionKind("pointerLock"));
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
                        base::ListValue().Append("notifications").Append("sensors")));
  assert(ardia::ParseInterceptorPolicyPatch(allow_ok, &policy, false, &error));

  for (const char* forbidden : {"camera", "clipboard", "midi", "storageAccess"}) {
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
