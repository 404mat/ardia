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

void TestPathValidationAndSymlinks() {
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
  assert(std::filesystem::create_directories(dir));

  const std::filesystem::path real_file = dir / "sample.txt";
  {
    std::ofstream out(real_file);
    out << "hello";
  }
  const std::filesystem::path link_file = dir / "link.txt";
  std::filesystem::create_symlink(real_file, link_file, ec);
  assert(!ec);

  const std::filesystem::path link_dir = dir / "dir_link";
  std::filesystem::create_directory_symlink(dir, link_dir, ec);
  assert(!ec);

  assert(ardia::ValidateInterceptorRegularFile(real_file.string(), &error));
  assert(!ardia::ValidateInterceptorRegularFile(link_file.string(), &error));
  assert(!ardia::ValidateInterceptorRegularFile(dir.string(), &error));
  assert(!ardia::ValidateInterceptorRegularFile((dir / "missing.txt").string(), &error));

  assert(ardia::ValidateInterceptorDirectory(dir.string(), &error));
  assert(!ardia::ValidateInterceptorDirectory(link_dir.string(), &error));
  assert(!ardia::ValidateInterceptorDirectory(real_file.string(), &error));

  assert(ardia::SanitizeDownloadFilename("../../evil/report.pdf") == "report.pdf");
  assert(ardia::SanitizeDownloadFilename("...hidden") == "hidden");
  assert(ardia::SanitizeDownloadFilename("///") == "download");

  std::filesystem::remove_all(dir, ec);
}

void TestInterceptorPolicyParsingAndPermissions() {
  assert(ardia::IsNonSensitivePermissionKind("notifications"));
  assert(ardia::IsNonSensitivePermissionKind("clipboard"));
  assert(ardia::IsNonSensitivePermissionKind("storageAccess"));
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

  ardia::TabInterceptorPolicy policy;
  std::string error;

  base::DictValue good;
  good.Set("dialogs", base::DictValue()
                          .Set("mode", "queue")
                          .Set("accept", true)
                          .Set("promptText", "yes")
                          .Set("timeoutMs", 5000));
  good.Set("fileChooser",
           base::DictValue()
               .Set("mode", "files")
               .Set("once", false)
               .Set("files", base::ListValue().Append("/tmp/upload.txt")));
  good.Set("downloads",
           base::DictValue().Set("mode", "redirect").Set("directory", "/tmp"));
  good.Set("permissions",
           base::DictValue()
               .Set("mode", "allowlist")
               .Set("allow",
                    base::ListValue().Append("notifications").Append("midi")));
  assert(ardia::ParseInterceptorPolicyPatch(good, &policy, false, &error));
  assert(policy.dialog.mode == ardia::DialogPolicyMode::kQueue);
  assert(policy.dialog.timeout_ms == 5000);
  assert(policy.file_chooser.mode == ardia::FileChooserPolicyMode::kFiles);
  assert(!policy.file_chooser.once);
  assert(policy.download.mode == ardia::DownloadPolicyMode::kRedirect);
  assert(policy.permission.mode == ardia::PermissionPolicyMode::kAllowlist);
  assert(policy.permission.allow.contains("notifications"));
  assert(policy.permission.allow.contains("midi"));

  base::DictValue serialized = ardia::SerializeInterceptorPolicy(policy);
  assert(*serialized.FindDict("dialogs")->FindString("mode") == "queue");
  assert(*serialized.FindDict("fileChooser")->FindString("mode") == "files");
  assert(*serialized.FindDict("downloads")->FindString("mode") == "redirect");
  assert(*serialized.FindDict("permissions")->FindString("mode") == "allowlist");

  base::DictValue bad_perm;
  bad_perm.Set("permissions",
               base::DictValue()
                   .Set("mode", "allowlist")
                   .Set("allow", base::ListValue().Append("camera")));
  assert(!ardia::ParseInterceptorPolicyPatch(bad_perm, &policy, false, &error));

  base::DictValue bad_timeout;
  bad_timeout.Set("dialogs",
                  base::DictValue().Set("mode", "queue").Set("timeoutMs", 50));
  assert(!ardia::ParseInterceptorPolicyPatch(bad_timeout, &policy, false, &error));

  base::DictValue missing_files;
  missing_files.Set("fileChooser", base::DictValue().Set("mode", "files"));
  ardia::TabInterceptorPolicy fresh;
  assert(!ardia::ParseInterceptorPolicyPatch(missing_files, &fresh, false, &error));

  base::DictValue missing_dir;
  missing_dir.Set("downloads", base::DictValue().Set("mode", "redirect"));
  assert(!ardia::ParseInterceptorPolicyPatch(missing_dir, &fresh, false, &error));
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
  TestPathValidationAndSymlinks();
  TestInterceptorPolicyParsingAndPermissions();
  TestPageScriptReportAndReply();
  std::cout << "track c interceptor scenarios passed\n";
  return 0;
}
