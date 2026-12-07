// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_CLI_TAB_INTERCEPTORS_POLICY_H_
#define CHROME_BROWSER_ARDIA_AC_CLI_TAB_INTERCEPTORS_POLICY_H_

#include <algorithm>
#include <array>
#include <cstdint>
#include <filesystem>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <system_error>
#include <utility>
#include <vector>

#include "base/values.h"

namespace ardia {

inline constexpr size_t kMaxCapturedDialogs = 64;
inline constexpr size_t kMaxCapturedDownloads = 64;
inline constexpr size_t kMaxInterceptorFiles = 32;
inline constexpr size_t kMaxInterceptorPathBytes = 4096;
inline constexpr int kDefaultDialogTimeoutMs = 30000;
inline constexpr int kMinDialogTimeoutMs = 100;
inline constexpr int kMaxDialogTimeoutMs = 120000;

enum class DialogPolicyMode { kOff, kAuto, kQueue };
enum class FileChooserPolicyMode { kOff, kCancel, kFiles };
enum class DownloadPolicyMode { kOff, kRecord, kRedirect, kCancel };
enum class PermissionPolicyMode { kOff, kDeny, kAllowlist };

struct DialogPolicy {
  DialogPolicyMode mode = DialogPolicyMode::kOff;
  bool accept = false;
  std::string prompt_text;
  int timeout_ms = kDefaultDialogTimeoutMs;
};

struct FileChooserPolicy {
  FileChooserPolicyMode mode = FileChooserPolicyMode::kOff;
  std::vector<std::string> files;
  bool once = true;
};

struct DownloadPolicy {
  DownloadPolicyMode mode = DownloadPolicyMode::kOff;
  std::string directory;
};

struct PermissionPolicy {
  PermissionPolicyMode mode = PermissionPolicyMode::kOff;
  std::set<std::string> allow;
};

struct TabInterceptorPolicy {
  DialogPolicy dialog;
  FileChooserPolicy file_chooser;
  DownloadPolicy download;
  PermissionPolicy permission;

  bool AnyEnabled() const {
    return dialog.mode != DialogPolicyMode::kOff ||
           file_chooser.mode != FileChooserPolicyMode::kOff ||
           download.mode != DownloadPolicyMode::kOff ||
           permission.mode != PermissionPolicyMode::kOff;
  }
};

struct CapturedDialog {
  int64_t id = 0;
  std::string kind;
  std::string message;
  std::string default_prompt;
  std::string url;
  bool answered = false;
  bool accepted = false;
  std::string prompt_text;
  std::string resolution;
};

struct CapturedDownload {
  std::string guid;
  std::string url;
  std::string filename;
  std::string state;
  std::string path;
  int64_t bytes_received = 0;
  std::string error;
};

inline TabInterceptorPolicy OwnedTabDefaultInterceptorPolicy() {
  TabInterceptorPolicy policy;
  policy.dialog.mode = DialogPolicyMode::kAuto;
  policy.dialog.accept = false;
  policy.file_chooser.mode = FileChooserPolicyMode::kCancel;
  policy.download.mode = DownloadPolicyMode::kRecord;
  policy.permission.mode = PermissionPolicyMode::kDeny;
  return policy;
}

inline bool IsNonSensitivePermissionKind(std::string_view kind) {
  static constexpr std::array<std::string_view, 11> kAllowed = {
      "notifications", "clipboard", "midi",          "multipleDownloads",
      "idleDetection", "storageAccess", "windowManagement", "sensors",
      "diskQuota",     "pointerLock",   "keyboardLock",
  };
  return std::find(kAllowed.begin(), kAllowed.end(), kind) != kAllowed.end();
}

inline bool ValidateInterceptorPathSyntax(std::string_view path,
                                          std::string* error) {
  if (path.empty() || path.size() > kMaxInterceptorPathBytes) {
    if (error) *error = "path must be a non-empty absolute path";
    return false;
  }
  for (char ch : path) {
    if (ch == '\0' || ch == '\r' || ch == '\n') {
      if (error) *error = "path contains control characters";
      return false;
    }
  }
  const bool posix_abs = path[0] == '/';
  const bool win_abs =
      path.size() >= 3 &&
      ((path[0] >= 'A' && path[0] <= 'Z') ||
       (path[0] >= 'a' && path[0] <= 'z')) &&
      path[1] == ':' && (path[2] == '\\' || path[2] == '/');
  if (!posix_abs && !win_abs) {
    if (error) *error = "path must be absolute";
    return false;
  }
  size_t pos = 0;
  while (pos < path.size()) {
    size_t next = path.find_first_of("/\\", pos);
    std::string_view seg =
        next == std::string_view::npos ? path.substr(pos) : path.substr(pos, next - pos);
    if (seg == "..") {
      if (error) *error = "path must not contain parent traversal (..)";
      return false;
    }
    if (next == std::string_view::npos) break;
    pos = next + 1;
  }
  return true;
}

inline bool ValidateInterceptorRegularFile(const std::string& path,
                                           std::string* error) {
  if (!ValidateInterceptorPathSyntax(path, error)) {
    return false;
  }
  std::error_code ec;
  const std::filesystem::path fs_path(path);
  const std::filesystem::file_status st =
      std::filesystem::symlink_status(fs_path, ec);
  if (ec || !std::filesystem::exists(st)) {
    if (error) *error = "file does not exist";
    return false;
  }
  if (std::filesystem::is_symlink(st)) {
    if (error) *error = "symlinks are not allowed";
    return false;
  }
  if (!std::filesystem::is_regular_file(st)) {
    if (error) *error = "path must be a regular file";
    return false;
  }
  return true;
}

inline bool ValidateInterceptorDirectory(const std::string& path,
                                         std::string* error) {
  if (!ValidateInterceptorPathSyntax(path, error)) {
    return false;
  }
  std::error_code ec;
  const std::filesystem::path fs_path(path);
  const std::filesystem::file_status st =
      std::filesystem::symlink_status(fs_path, ec);
  if (ec || !std::filesystem::exists(st)) {
    if (error) *error = "directory does not exist";
    return false;
  }
  if (std::filesystem::is_symlink(st)) {
    if (error) *error = "symlinks are not allowed for download directory";
    return false;
  }
  if (!std::filesystem::is_directory(st)) {
    if (error) *error = "path must be a directory";
    return false;
  }
  return true;
}

inline std::string SanitizeDownloadFilename(std::string_view raw) {
  size_t sep = raw.find_last_of("/\\");
  std::string_view base = sep == std::string_view::npos ? raw : raw.substr(sep + 1);
  std::string clean;
  clean.reserve(base.size());
  for (char ch : base) {
    if (ch == '\0' || ch == '\r' || ch == '\n' || ch == '/' || ch == '\\') {
      continue;
    }
    clean.push_back(ch);
  }
  while (!clean.empty() && clean.front() == '.') {
    clean.erase(clean.begin());
  }
  if (clean.empty()) {
    clean = "download";
  }
  if (clean.size() > 180) {
    clean.resize(180);
  }
  return clean;
}

inline bool ParseInterceptorPolicyPatch(const base::DictValue& args,
                                        TabInterceptorPolicy* policy,
                                        bool check_disk,
                                        std::string* error) {
  if (!policy) {
    return false;
  }
  TabInterceptorPolicy next = *policy;
  if (const base::Value* raw = args.Find("dialogs")) {
    const base::DictValue* dict = raw->GetIfDict();
    if (!dict) {
      if (error) *error = "dialogs must be an object";
      return false;
    }
    if (const std::string* mode = dict->FindString("mode")) {
      if (*mode == "off") {
        next.dialog.mode = DialogPolicyMode::kOff;
      } else if (*mode == "auto") {
        next.dialog.mode = DialogPolicyMode::kAuto;
      } else if (*mode == "queue") {
        next.dialog.mode = DialogPolicyMode::kQueue;
      } else {
        if (error) *error = "dialogs.mode must be off, auto, or queue";
        return false;
      }
    }
    if (std::optional<bool> accept = dict->FindBool("accept")) {
      next.dialog.accept = *accept;
    }
    if (const std::string* prompt = dict->FindString("promptText")) {
      next.dialog.prompt_text = *prompt;
    }
    if (std::optional<int> timeout = dict->FindInt("timeoutMs")) {
      if (*timeout < kMinDialogTimeoutMs || *timeout > kMaxDialogTimeoutMs) {
        if (error) *error = "dialogs.timeoutMs must be 100 to 120000";
        return false;
      }
      next.dialog.timeout_ms = *timeout;
    }
  }
  if (const base::Value* raw = args.Find("fileChooser")) {
    const base::DictValue* dict = raw->GetIfDict();
    if (!dict) {
      if (error) *error = "fileChooser must be an object";
      return false;
    }
    if (const std::string* mode = dict->FindString("mode")) {
      if (*mode == "off") {
        next.file_chooser.mode = FileChooserPolicyMode::kOff;
        next.file_chooser.files.clear();
      } else if (*mode == "cancel") {
        next.file_chooser.mode = FileChooserPolicyMode::kCancel;
        next.file_chooser.files.clear();
      } else if (*mode == "files") {
        next.file_chooser.mode = FileChooserPolicyMode::kFiles;
      } else {
        if (error) *error = "fileChooser.mode must be off, cancel, or files";
        return false;
      }
    }
    if (std::optional<bool> once = dict->FindBool("once")) {
      next.file_chooser.once = *once;
    }
    if (const base::ListValue* list = dict->FindList("files")) {
      if (list->size() > kMaxInterceptorFiles) {
        if (error) *error = "too many fileChooser.files";
        return false;
      }
      std::vector<std::string> validated;
      validated.reserve(list->size());
      for (const base::Value& entry : *list) {
        if (!entry.is_string()) {
          if (error) *error = "fileChooser.files entries must be strings";
          return false;
        }
        const std::string& p = entry.GetString();
        const bool ok = check_disk ? ValidateInterceptorRegularFile(p, error)
                                   : ValidateInterceptorPathSyntax(p, error);
        if (!ok) {
          return false;
        }
        validated.push_back(p);
      }
      next.file_chooser.files = std::move(validated);
    }
    if (next.file_chooser.mode == FileChooserPolicyMode::kFiles &&
        next.file_chooser.files.empty()) {
      if (error) *error = "fileChooser.files must be non-empty when mode is files";
      return false;
    }
  }
  if (const base::Value* raw = args.Find("downloads")) {
    const base::DictValue* dict = raw->GetIfDict();
    if (!dict) {
      if (error) *error = "downloads must be an object";
      return false;
    }
    if (const std::string* mode = dict->FindString("mode")) {
      if (*mode == "off") {
        next.download.mode = DownloadPolicyMode::kOff;
        next.download.directory.clear();
      } else if (*mode == "record") {
        next.download.mode = DownloadPolicyMode::kRecord;
      } else if (*mode == "redirect") {
        next.download.mode = DownloadPolicyMode::kRedirect;
      } else if (*mode == "cancel") {
        next.download.mode = DownloadPolicyMode::kCancel;
      } else {
        if (error) *error = "downloads.mode must be off, record, redirect, or cancel";
        return false;
      }
    }
    if (const std::string* dir = dict->FindString("directory")) {
      const bool ok = check_disk ? ValidateInterceptorDirectory(*dir, error)
                                 : ValidateInterceptorPathSyntax(*dir, error);
      if (!ok) {
        return false;
      }
      next.download.directory = *dir;
    }
    if (next.download.mode == DownloadPolicyMode::kRedirect &&
        next.download.directory.empty()) {
      if (error) *error = "downloads.directory is required when mode is redirect";
      return false;
    }
  }
  if (const base::Value* raw = args.Find("permissions")) {
    const base::DictValue* dict = raw->GetIfDict();
    if (!dict) {
      if (error) *error = "permissions must be an object";
      return false;
    }
    if (const std::string* mode = dict->FindString("mode")) {
      if (*mode == "off") {
        next.permission.mode = PermissionPolicyMode::kOff;
        next.permission.allow.clear();
      } else if (*mode == "deny") {
        next.permission.mode = PermissionPolicyMode::kDeny;
        next.permission.allow.clear();
      } else if (*mode == "allowlist") {
        next.permission.mode = PermissionPolicyMode::kAllowlist;
      } else {
        if (error) *error = "permissions.mode must be off, deny, or allowlist";
        return false;
      }
    }
    if (const base::ListValue* list = dict->FindList("allow")) {
      std::set<std::string> allowed;
      for (const base::Value& entry : *list) {
        if (!entry.is_string() || !IsNonSensitivePermissionKind(entry.GetString())) {
          if (error) {
            *error = "permissions.allow only accepts non-sensitive permission kinds";
          }
          return false;
        }
        allowed.insert(entry.GetString());
      }
      next.permission.allow = std::move(allowed);
    }
  }
  *policy = std::move(next);
  return true;
}

inline base::DictValue SerializeInterceptorPolicy(
    const TabInterceptorPolicy& policy) {
  base::DictValue dialogs;
  dialogs.Set("mode", policy.dialog.mode == DialogPolicyMode::kAuto
                          ? "auto"
                          : policy.dialog.mode == DialogPolicyMode::kQueue
                                ? "queue"
                                : "off");
  dialogs.Set("accept", policy.dialog.accept);
  if (!policy.dialog.prompt_text.empty()) {
    dialogs.Set("promptText", policy.dialog.prompt_text);
  }
  dialogs.Set("timeoutMs", policy.dialog.timeout_ms);

  base::DictValue chooser;
  chooser.Set("mode", policy.file_chooser.mode == FileChooserPolicyMode::kFiles
                          ? "files"
                          : policy.file_chooser.mode ==
                                    FileChooserPolicyMode::kCancel
                                ? "cancel"
                                : "off");
  chooser.Set("once", policy.file_chooser.once);
  base::ListValue files;
  for (const std::string& p : policy.file_chooser.files) {
    files.Append(p);
  }
  chooser.Set("files", std::move(files));

  base::DictValue downloads;
  downloads.Set("mode", policy.download.mode == DownloadPolicyMode::kRecord
                            ? "record"
                            : policy.download.mode ==
                                      DownloadPolicyMode::kRedirect
                                  ? "redirect"
                                  : policy.download.mode ==
                                            DownloadPolicyMode::kCancel
                                        ? "cancel"
                                        : "off");
  if (!policy.download.directory.empty()) {
    downloads.Set("directory", policy.download.directory);
  }

  base::DictValue permissions;
  permissions.Set("mode", policy.permission.mode == PermissionPolicyMode::kDeny
                              ? "deny"
                              : policy.permission.mode ==
                                        PermissionPolicyMode::kAllowlist
                                    ? "allowlist"
                                    : "off");
  base::ListValue allow;
  for (const std::string& kind : policy.permission.allow) {
    allow.Append(kind);
  }
  permissions.Set("allow", std::move(allow));

  base::DictValue out;
  out.Set("dialogs", std::move(dialogs));
  out.Set("fileChooser", std::move(chooser));
  out.Set("downloads", std::move(downloads));
  out.Set("permissions", std::move(permissions));
  return out;
}

inline base::DictValue SerializeCapturedDialog(const CapturedDialog& dialog) {
  base::DictValue out;
  out.Set("id", static_cast<int>(dialog.id));
  out.Set("kind", dialog.kind);
  out.Set("message", dialog.message);
  if (!dialog.default_prompt.empty()) {
    out.Set("defaultPrompt", dialog.default_prompt);
  }
  out.Set("url", dialog.url);
  out.Set("answered", dialog.answered);
  if (dialog.answered) {
    out.Set("accepted", dialog.accepted);
    if (!dialog.prompt_text.empty()) {
      out.Set("promptText", dialog.prompt_text);
    }
    if (!dialog.resolution.empty()) {
      out.Set("resolution", dialog.resolution);
    }
  }
  return out;
}

inline base::DictValue SerializeCapturedDownload(const CapturedDownload& dl) {
  base::DictValue out;
  out.Set("guid", dl.guid);
  out.Set("url", dl.url);
  out.Set("filename", dl.filename);
  out.Set("state", dl.state);
  if (!dl.path.empty()) {
    out.Set("path", dl.path);
  }
  out.Set("bytesReceived", static_cast<double>(dl.bytes_received));
  if (!dl.error.empty()) {
    out.Set("error", dl.error);
  }
  return out;
}

}

#endif
