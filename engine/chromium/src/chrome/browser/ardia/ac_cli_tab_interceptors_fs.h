// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_CLI_TAB_INTERCEPTORS_FS_H_
#define CHROME_BROWSER_ARDIA_AC_CLI_TAB_INTERCEPTORS_FS_H_

#include <cstdint>
#include <cstring>
#include <filesystem>
#include <string>
#include <string_view>
#include <system_error>
#include <vector>

#if defined(_WIN32)
#include <windows.h>
#else
#include <cerrno>
#include <fcntl.h>
#include <limits.h>
#include <sys/stat.h>
#include <unistd.h>
#if defined(__APPLE__)
#include <copyfile.h>
#include <membership.h>
#include <sys/acl.h>
#include <sys/xattr.h>
#elif defined(__linux__)
#include <sys/xattr.h>
#endif
#endif

namespace ardia {

inline constexpr size_t kMaxInterceptorPathBytes = 4096;

inline bool FailFs(std::string* error, std::string_view msg) {
  if (error) *error = std::string(msg);
  return false;
}

inline std::wstring WindowsParentDirectory(std::wstring_view ext_path) {
  while (ext_path.size() > 1 &&
         (ext_path.back() == L'\\' || ext_path.back() == L'/')) {
    ext_path.remove_suffix(1);
  }
  const size_t sep = ext_path.find_last_of(L"\\/");
  if (sep == std::wstring_view::npos) return std::wstring();
  std::wstring parent(ext_path.substr(0, sep));
  if (!parent.empty() && parent.back() == L':') parent.push_back(L'\\');
  return parent;
}

inline bool ValidateInterceptorPathSyntax(std::string_view path,
                                          std::string* error) {
  if (path.empty() || path.size() > kMaxInterceptorPathBytes) {
    return FailFs(error, "path must be a non-empty absolute path");
  }
  for (char ch : path) {
    if (ch == '\0' || ch == '\r' || ch == '\n') {
      return FailFs(error, "path contains control characters");
    }
  }
  const bool posix_abs = path[0] == '/';
  const bool win_abs =
      path.size() >= 3 &&
      ((path[0] >= 'A' && path[0] <= 'Z') ||
       (path[0] >= 'a' && path[0] <= 'z')) &&
      path[1] == ':' && (path[2] == '\\' || path[2] == '/');
  if (!posix_abs && !win_abs) return FailFs(error, "path must be absolute");
  size_t pos = 0;
  while (pos < path.size()) {
    size_t next = path.find_first_of("/\\", pos);
    std::string_view seg = next == std::string_view::npos
                               ? path.substr(pos)
                               : path.substr(pos, next - pos);
    if (seg == "..") {
      return FailFs(error, "path must not contain parent traversal (..)");
    }
    if (next == std::string_view::npos) break;
    pos = next + 1;
  }
  return true;
}

inline bool IsAllowedPlatformRootSymlink(const std::filesystem::path& prefix) {
#if defined(__APPLE__)
  const std::string p = prefix.string();
  if (p == "/tmp" || p == "/var") {
    std::error_code ec;
    const auto target = std::filesystem::read_symlink(prefix, ec);
    return !ec && (target == "private/tmp" || target == "private/var");
  }
#else
  (void)prefix;
#endif
  return false;
}

inline bool HasDisallowedSymlinkInPath(const std::filesystem::path& fs_path,
                                       std::string* error) {
  std::filesystem::path prefix;
  std::error_code ec;
  for (const auto& part : fs_path) {
    prefix /= part;
    if (prefix == fs_path.root_path() || part == "/" || part == "\\") continue;
    const auto st = std::filesystem::symlink_status(prefix, ec);
    if (ec) return !FailFs(error, "path component could not be inspected");
    if (std::filesystem::is_symlink(st)) {
      if (prefix != fs_path && IsAllowedPlatformRootSymlink(prefix)) continue;
      return !FailFs(error, "symlinks are not allowed in path");
    }
  }
  return false;
}

#if !defined(_WIN32)
inline std::vector<std::string> SplitPosixPathComponents(std::string_view p) {
  std::vector<std::string> parts;
  size_t pos = 0;
  while (pos < p.size()) {
    while (pos < p.size() && p[pos] == '/') ++pos;
    if (pos >= p.size()) break;
    size_t end = p.find('/', pos);
    std::string_view seg = end == std::string_view::npos
                               ? p.substr(pos)
                               : p.substr(pos, end - pos);
    if (!seg.empty() && seg != ".") parts.emplace_back(seg);
    if (end == std::string_view::npos) break;
    pos = end + 1;
  }
  return parts;
}

inline int OpenValidatedDirectoryFd(const std::string& path,
                                    bool allow_root_symlink_for_final,
                                    std::string* error) {
  if (!ValidateInterceptorPathSyntax(path, error)) return -1;
  int dir_fd = ::open("/", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
  if (dir_fd < 0) {
    FailFs(error, std::strerror(errno));
    return -1;
  }
  const std::vector<std::string> parts = SplitPosixPathComponents(path);
  for (size_t i = 0; i < parts.size(); ++i) {
    const std::string& seg = parts[i];
    if (seg == "..") {
      ::close(dir_fd);
      FailFs(error, "path must not contain parent traversal (..)");
      return -1;
    }
    const bool is_final = i + 1 == parts.size();
    int next_fd = ::openat(dir_fd, seg.c_str(),
                           O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
#if defined(__APPLE__)
    if (next_fd < 0 && (errno == ELOOP || errno == ENOTDIR) && i == 0 &&
        (!is_final || allow_root_symlink_for_final) &&
        (seg == "tmp" || seg == "var")) {
      char link_buf[64];
      const ssize_t n =
          ::readlinkat(dir_fd, seg.c_str(), link_buf, sizeof(link_buf) - 1);
      if (n > 0) {
        const std::string_view target(link_buf, static_cast<size_t>(n));
        if ((seg == "tmp" && target == "private/tmp") ||
            (seg == "var" && target == "private/var")) {
          int priv_fd = ::openat(
              dir_fd, "private",
              O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
          if (priv_fd >= 0) {
            next_fd = ::openat(priv_fd, seg.c_str(),
                               O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
            ::close(priv_fd);
          }
        }
      }
    }
#else
    (void)is_final;
    (void)allow_root_symlink_for_final;
#endif
    if (next_fd < 0) {
      const int saved = errno;
      ::close(dir_fd);
      if (saved == ELOOP) FailFs(error, "symlinks are not allowed in path");
      else if (saved == ENOTDIR) FailFs(error, "path must be a directory");
      else if (saved == ENOENT) FailFs(error, "directory does not exist");
      else FailFs(error, std::strerror(saved));
      return -1;
    }
    ::close(dir_fd);
    dir_fd = next_fd;
  }
  return dir_fd;
}

inline std::string FdToCanonicalPath(int fd, const std::string& fallback) {
#if defined(__APPLE__)
  char buf[PATH_MAX];
  if (::fcntl(fd, F_GETPATH, buf) == 0) return std::string(buf);
#elif defined(__linux__)
  char buf[PATH_MAX];
  const std::string proc = "/proc/self/fd/" + std::to_string(fd);
  const ssize_t n = ::readlink(proc.c_str(), buf, sizeof(buf) - 1);
  if (n > 0) return std::string(buf, static_cast<size_t>(n));
#else
  (void)fd;
#endif
  return fallback;
}

inline bool PreservePosixXattrs(int src_fd, int dst_fd, std::string* error) {
#if defined(__APPLE__)
  const ssize_t q_len =
      ::fgetxattr(src_fd, "com.apple.quarantine", nullptr, 0, 0, 0);
  if (q_len < 0 && errno != ENOATTR && errno != ENOTSUP) {
    return FailFs(error, std::strerror(errno));
  }
  const ssize_t list_len = ::flistxattr(src_fd, nullptr, 0, 0);
  if (list_len < 0 && errno != ENOTSUP) {
    return FailFs(error, std::strerror(errno));
  }
  if (list_len > 0 &&
      ::fcopyfile(src_fd, dst_fd, nullptr, COPYFILE_XATTR) != 0) {
    return FailFs(error, "could not preserve extended attributes");
  }
  if (q_len == 0) {
    if (::fsetxattr(dst_fd, "com.apple.quarantine", nullptr, 0, 0, 0) != 0) {
      return FailFs(error, "could not preserve quarantine metadata");
    }
  } else if (q_len > 0) {
    std::vector<char> q_buf(static_cast<size_t>(q_len));
    const ssize_t got = ::fgetxattr(src_fd, "com.apple.quarantine",
                                    q_buf.data(), q_buf.size(), 0, 0);
    if (got != q_len ||
        ::fsetxattr(dst_fd, "com.apple.quarantine", q_buf.data(), q_buf.size(),
                    0, 0) != 0) {
      return FailFs(error, "could not preserve quarantine metadata");
    }
  }
  return true;
#elif defined(__linux__)
  const ssize_t list_len = ::flistxattr(src_fd, nullptr, 0);
  if (list_len < 0) {
    if (errno == ENOTSUP || errno == EOPNOTSUPP || errno == ENODATA) return true;
    return FailFs(error, std::strerror(errno));
  }
  if (list_len == 0) return true;
  std::vector<char> names(static_cast<size_t>(list_len));
  const ssize_t got = ::flistxattr(src_fd, names.data(), names.size());
  if (got < 0 || got != list_len) {
    return FailFs(error, got < 0 ? std::strerror(errno)
                                 : "extended attribute list changed");
  }
  size_t off = 0;
  while (off < static_cast<size_t>(got)) {
    const char* name = names.data() + off;
    const size_t name_len = std::strlen(name);
    off += name_len + 1;
    if (name_len == 0) continue;
    const ssize_t val_len = ::fgetxattr(src_fd, name, nullptr, 0);
    if (val_len < 0) return FailFs(error, std::strerror(errno));
    if (val_len == 0) {
      if (::fsetxattr(dst_fd, name, nullptr, 0, 0) != 0) {
        return FailFs(error, std::strerror(errno));
      }
      continue;
    }
    std::vector<char> val(static_cast<size_t>(val_len));
    const ssize_t read_len = ::fgetxattr(src_fd, name, val.data(), val.size());
    if (read_len != val_len) {
      return FailFs(error, read_len < 0 ? std::strerror(errno)
                                        : "extended attribute size changed");
    }
    if (::fsetxattr(dst_fd, name, val.data(), val.size(), 0) != 0) {
      return FailFs(error, std::strerror(errno));
    }
  }
  return true;
#else
  (void)src_fd;
  (void)dst_fd;
  (void)error;
  return true;
#endif
}
#else
inline std::wstring StripWinExtendedPrefix(std::wstring s) {
  if (s.rfind(L"\\\\?\\UNC\\", 0) == 0) return L"\\\\" + s.substr(8);
  if (s.rfind(L"\\\\?\\", 0) == 0) return s.substr(4);
  return s;
}

inline bool QueryFinalPathFromHandle(HANDLE h, std::wstring* out) {
  const DWORD needed =
      ::GetFinalPathNameByHandleW(h, nullptr, 0, FILE_NAME_NORMALIZED);
  if (needed == 0 || needed > kMaxInterceptorPathBytes) return false;
  std::wstring buf(needed, L'\0');
  const DWORD written =
      ::GetFinalPathNameByHandleW(h, buf.data(), needed, FILE_NAME_NORMALIZED);
  if (written == 0 || written >= needed) return false;
  buf.resize(written);
  *out = std::move(buf);
  return true;
}
#endif

inline bool ResolveValidatedInterceptorRegularFile(const std::string& path,
                                                   std::string* canonical_out,
                                                   std::string* error) {
  if (!ValidateInterceptorPathSyntax(path, error)) return false;
#if !defined(_WIN32)
  const std::vector<std::string> parts = SplitPosixPathComponents(path);
  if (parts.empty()) return FailFs(error, "path must be a regular file");
  std::string parent = "/";
  for (size_t i = 0; i + 1 < parts.size(); ++i) {
    if (i > 0) parent.push_back('/');
    parent += parts[i];
  }
  int dir_fd = OpenValidatedDirectoryFd(parent, true, error);
  if (dir_fd < 0) return false;
  int fd = ::openat(dir_fd, parts.back().c_str(),
                    O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC);
  if (fd < 0) {
    const int saved = errno;
    ::close(dir_fd);
    if (saved == ELOOP) return FailFs(error, "symlinks are not allowed");
    if (saved == ENOENT) return FailFs(error, "file does not exist");
    return FailFs(error, std::strerror(saved));
  }
  struct stat st;
  const bool ok = ::fstat(fd, &st) == 0 && S_ISREG(st.st_mode);
  if (ok && canonical_out) {
    *canonical_out =
        (std::filesystem::path(FdToCanonicalPath(dir_fd, parent)) /
         parts.back())
            .string();
  }
  ::close(fd);
  ::close(dir_fd);
  return ok ? true : FailFs(error, "path must be a regular file");
#else
  const std::filesystem::path fs_path(path);
  if (HasDisallowedSymlinkInPath(fs_path, error)) return false;
  HANDLE h = ::CreateFileW(
      fs_path.c_str(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
      nullptr, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
  if (h == INVALID_HANDLE_VALUE) return FailFs(error, "file does not exist");
  BY_HANDLE_FILE_INFORMATION info;
  const bool info_ok = ::GetFileInformationByHandle(h, &info) != 0;
  std::wstring final_w;
  const bool path_ok = info_ok && QueryFinalPathFromHandle(h, &final_w);
  ::CloseHandle(h);
  if (!info_ok || (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) {
    return FailFs(error, "symlinks are not allowed");
  }
  if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) {
    return FailFs(error, "path must be a regular file");
  }
  if (!path_ok) return FailFs(error, "path could not be resolved");
  if (canonical_out) {
    *canonical_out =
        std::filesystem::path(StripWinExtendedPrefix(final_w)).string();
  }
  return true;
#endif
}

inline bool ValidateInterceptorRegularFile(const std::string& path,
                                           std::string* error) {
  return ResolveValidatedInterceptorRegularFile(path, nullptr, error);
}

inline bool ValidateInterceptorDirectory(const std::string& path,
                                         std::string* error) {
  if (!ValidateInterceptorPathSyntax(path, error)) return false;
#if !defined(_WIN32)
  int dir_fd = OpenValidatedDirectoryFd(path, false, error);
  if (dir_fd < 0) return false;
  ::close(dir_fd);
  return true;
#else
  const std::filesystem::path fs_path(path);
  if (HasDisallowedSymlinkInPath(fs_path, error)) return false;
  HANDLE h = ::CreateFileW(
      fs_path.c_str(), FILE_LIST_DIRECTORY,
      FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr,
      OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
      nullptr);
  if (h == INVALID_HANDLE_VALUE) return FailFs(error, "directory does not exist");
  BY_HANDLE_FILE_INFORMATION info;
  const bool info_ok = ::GetFileInformationByHandle(h, &info) != 0;
  ::CloseHandle(h);
  if (!info_ok || (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) {
    return FailFs(error, "symlinks are not allowed for download directory");
  }
  if (!(info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY)) {
    return FailFs(error, "path must be a directory");
  }
  return true;
#endif
}

inline bool IsWindowsReservedDeviceName(std::string_view stem) {
  while (!stem.empty() && stem.back() == ' ') stem.remove_suffix(1);
  if (stem.empty() || stem.size() > 7) return false;
  std::string upper;
  upper.reserve(stem.size());
  for (char ch : stem) {
    upper.push_back(ch >= 'a' && ch <= 'z' ? static_cast<char>(ch - 32) : ch);
  }
  if (upper == "CON" || upper == "PRN" || upper == "AUX" || upper == "NUL" ||
      upper == "CONIN$" || upper == "CONOUT$") {
    return true;
  }
  if (upper.rfind("COM", 0) == 0 || upper.rfind("LPT", 0) == 0) {
    const std::string_view rest = std::string_view(upper).substr(3);
    if (rest.size() == 1 && rest[0] >= '0' && rest[0] <= '9') return true;
    if (rest == "\xC2\xB9" || rest == "\xC2\xB2" || rest == "\xC2\xB3") {
      return true;
    }
  }
  return false;
}

inline std::string SanitizeDownloadFilename(std::string_view raw) {
  size_t sep = raw.find_last_of("/\\");
  std::string_view base =
      sep == std::string_view::npos ? raw : raw.substr(sep + 1);
  std::string clean;
  clean.reserve(base.size());
  for (unsigned char ch : base) {
    if (ch < 0x20 || ch == '/' || ch == '\\' || ch == ':' || ch == '*' ||
        ch == '?' || ch == '"' || ch == '<' || ch == '>' || ch == '|') {
      continue;
    }
    clean.push_back(static_cast<char>(ch));
  }
  while (!clean.empty() && (clean.front() == '.' || clean.front() == ' ')) {
    clean.erase(clean.begin());
  }
  while (!clean.empty() && (clean.back() == '.' || clean.back() == ' ')) {
    clean.pop_back();
  }
  if (clean.empty()) clean = "download";
  const size_t dot = clean.find('.');
  const std::string_view stem =
      dot == std::string::npos ? std::string_view(clean)
                               : std::string_view(clean).substr(0, dot);
  if (IsWindowsReservedDeviceName(stem)) clean = "download-" + clean;
  if (clean.size() > 180) clean.resize(180);
  return clean;
}

#if !defined(_WIN32)
inline bool HasPosixExtendedAclEntries(int fd, bool* has_entries, std::string* error) {
  *has_entries = false;
#if defined(__APPLE__)
  acl_t cur = ::acl_get_fd_np(fd, ACL_TYPE_EXTENDED);
  if (!cur) {
    if (errno == ENOENT || errno == ENOTSUP) return true;
    return FailFs(error, std::strerror(errno));
  }
  acl_entry_t entry = nullptr;
  *has_entries = (::acl_get_entry(cur, ACL_FIRST_ENTRY, &entry) == 0);
  ::acl_free(cur);
  return true;
#elif defined(__linux__)
  for (const char* attr : {"system.posix_acl_access", "system.posix_acl_default"}) {
    const ssize_t sz = ::fgetxattr(fd, attr, nullptr, 0);
    if (sz >= 0) {
      *has_entries = true;
      return true;
    }
    if (errno != ENODATA && errno != ENOTSUP && errno != EOPNOTSUPP) {
      return FailFs(error, std::strerror(errno));
    }
  }
  return true;
#else
  (void)fd;
  (void)error;
  return true;
#endif
}

inline bool StripAndVerifyPrivateStageAcl(int stage_fd, std::string* error) {
#if defined(__APPLE__)
  acl_t empty_acl = ::acl_init(0);
  if (!empty_acl) return FailFs(error, "could not initialize empty ACL");
  const int set_rc = ::acl_set_fd_np(stage_fd, empty_acl, ACL_TYPE_EXTENDED);
  const int set_err = errno;
  ::acl_free(empty_acl);
  if (set_rc != 0 && set_err != ENOTSUP) {
    return FailFs(error, std::strerror(set_err));
  }
#elif defined(__linux__)
  for (const char* attr : {"system.posix_acl_access", "system.posix_acl_default"}) {
    if (::fremovexattr(stage_fd, attr) != 0 && errno != ENODATA &&
        errno != ENOTSUP && errno != EOPNOTSUPP) {
      return FailFs(error, std::strerror(errno));
    }
  }
#endif
  if (::fchmod(stage_fd, 0700) != 0) return FailFs(error, std::strerror(errno));
  bool has_entries = false;
  if (!HasPosixExtendedAclEntries(stage_fd, &has_entries, error)) return false;
  if (has_entries) {
    return FailFs(error, "staging directory retained inherited ACL entries");
  }
  return true;
}

inline bool VerifySafeDownloadStagingDir(int dir_fd,
                                         const struct stat& dir_st,
                                         std::string* error) {
  if ((dir_st.st_mode & S_ISVTX) != 0) return true;
  if (dir_st.st_uid != ::geteuid() || (dir_st.st_mode & 0022) != 0) {
    return FailFs(
        error,
        "download directory must not be shared writable without sticky bit");
  }
#if defined(__APPLE__)
  acl_t cur = ::acl_get_fd_np(dir_fd, ACL_TYPE_EXTENDED);
  if (!cur) {
    if (errno == ENOENT || errno == ENOTSUP) return true;
    return FailFs(error, std::strerror(errno));
  }
  uuid_t self_uuid = {};
  const bool have_self_uuid = (::mbr_uid_to_uuid(::geteuid(), self_uuid) == 0);
  acl_entry_t entry = nullptr;
  for (int id = ACL_FIRST_ENTRY; ::acl_get_entry(cur, id, &entry) == 0;
       id = ACL_NEXT_ENTRY) {
    acl_tag_t tag = ACL_UNDEFINED_TAG;
    if (::acl_get_tag_type(entry, &tag) != 0 || tag != ACL_EXTENDED_ALLOW) continue;
    acl_permset_t perms = nullptr;
    if (::acl_get_permset(entry, &perms) != 0 || !perms) continue;
    const bool grants_dir_mutate =
        ::acl_get_perm_np(perms, ACL_DELETE_CHILD) == 1 ||
        ::acl_get_perm_np(perms, ACL_ADD_SUBDIRECTORY) == 1 ||
        ::acl_get_perm_np(perms, ACL_ADD_FILE) == 1;
    if (!grants_dir_mutate) continue;
    void* qual = ::acl_get_qualifier(entry);
    const bool is_self =
        have_self_uuid && qual &&
        std::memcmp(qual, self_uuid, sizeof(uuid_t)) == 0;
    if (qual) ::acl_free(qual);
    if (!is_self) {
      ::acl_free(cur);
      return FailFs(
          error,
          "download directory ACL grants write access to another principal");
    }
  }
  ::acl_free(cur);
#else
  (void)dir_fd;
#endif
  return true;
}
#endif

}

#endif
