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
  if (q_len >= 0) {
    std::vector<char> q_buf(static_cast<size_t>(q_len));
    const ssize_t got =
        q_len == 0
            ? 0
            : ::fgetxattr(src_fd, "com.apple.quarantine", q_buf.data(),
                          q_buf.size(), 0, 0);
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
  if (got < 0) return FailFs(error, std::strerror(errno));
  size_t off = 0;
  while (off < static_cast<size_t>(got)) {
    const char* name = names.data() + off;
    const size_t name_len = std::strlen(name);
    off += name_len + 1;
    if (name_len == 0) continue;
    const ssize_t val_len = ::fgetxattr(src_fd, name, nullptr, 0);
    if (val_len < 0) return FailFs(error, std::strerror(errno));
    std::vector<char> val(static_cast<size_t>(val_len));
    if (val_len > 0 && ::fgetxattr(src_fd, name, val.data(), val.size()) < 0) {
      return FailFs(error, std::strerror(errno));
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
  return upper.size() == 4 &&
         (upper.rfind("COM", 0) == 0 || upper.rfind("LPT", 0) == 0) &&
         upper[3] >= '0' && upper[3] <= '9';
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

struct DownloadRelocateResult {
  bool ok = false;
  std::string final_path;
  std::string error;
};

inline DownloadRelocateResult RelocateDownloadFileNoOverwrite(
    const std::string& src_path,
    const std::string& dst_dir_path,
    const std::string& suggested_name) {
  DownloadRelocateResult out;
  const std::filesystem::path src(src_path);
  const std::string safe_name = SanitizeDownloadFilename(
      suggested_name.empty() ? src.filename().string() : suggested_name);
#if !defined(_WIN32)
  int dir_fd = OpenValidatedDirectoryFd(dst_dir_path, false, &out.error);
  if (dir_fd < 0) return out;
  int src_fd =
      ::open(src.c_str(), O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC);
  if (src_fd < 0) {
    out.error = std::strerror(errno);
    ::close(dir_fd);
    return out;
  }
  struct stat src_st;
  if (::fstat(src_fd, &src_st) != 0 || !S_ISREG(src_st.st_mode)) {
    out.error = "downloaded source must be a regular file";
    ::close(src_fd);
    ::close(dir_fd);
    return out;
  }
  const int src_flags = ::fcntl(src_fd, F_GETFL, 0);
  if (src_flags >= 0) ::fcntl(src_fd, F_SETFL, src_flags & ~O_NONBLOCK);
  const std::string canonical_dir = FdToCanonicalPath(dir_fd, dst_dir_path);
  for (int attempt = 0; attempt < 1000; ++attempt) {
    const std::string candidate =
        attempt == 0 ? safe_name : (std::to_string(attempt) + "-" + safe_name);
    if (::linkat(AT_FDCWD, src.c_str(), dir_fd, candidate.c_str(), 0) == 0) {
      ::close(src_fd);
      ::close(dir_fd);
      ::unlink(src.c_str());
      out.ok = true;
      out.final_path = (std::filesystem::path(canonical_dir) / candidate).string();
      return out;
    }
    if (errno == EEXIST) continue;
    int dst_fd = ::openat(dir_fd, candidate.c_str(),
                          O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC,
                          0600);
    if (dst_fd < 0) {
      if (errno == EEXIST) continue;
      out.error = std::strerror(errno);
      break;
    }
    bool write_ok = ::lseek(src_fd, 0, SEEK_SET) >= 0;
    if (!write_ok) out.error = std::strerror(errno);
    char buf[65536];
    uint64_t total_written = 0;
    ssize_t n = 0;
    while (write_ok && (n = ::read(src_fd, buf, sizeof(buf))) > 0) {
      for (ssize_t off = 0; off < n;) {
        const ssize_t w = ::write(dst_fd, buf + off, static_cast<size_t>(n - off));
        if (w <= 0) { write_ok = false; out.error = std::strerror(errno); break; }
        off += w;
        total_written += static_cast<uint64_t>(w);
      }
    }
    if (write_ok && n < 0) { write_ok = false; out.error = std::strerror(errno); }
    else if (write_ok && total_written != static_cast<uint64_t>(src_st.st_size)) {
      write_ok = false;
      out.error = "incomplete download copy";
    }
    if (write_ok && !PreservePosixXattrs(src_fd, dst_fd, &out.error)) write_ok = false;
    const int close_rc = ::close(dst_fd);
    if (write_ok && close_rc != 0) { write_ok = false; out.error = std::strerror(errno); }
    if (!write_ok) {
      ::unlinkat(dir_fd, candidate.c_str(), 0);
      break;
    }
    ::close(src_fd);
    ::close(dir_fd);
    ::unlink(src.c_str());
    out.ok = true;
    out.final_path = (std::filesystem::path(canonical_dir) / candidate).string();
    return out;
  }
  ::close(src_fd);
  ::close(dir_fd);
  if (out.error.empty()) out.error = "too many colliding filenames in download directory";
  return out;
#else
  if (!ValidateInterceptorPathSyntax(dst_dir_path, &out.error)) return out;
  const std::filesystem::path raw_dir(dst_dir_path);
  if (HasDisallowedSymlinkInPath(raw_dir, &out.error)) return out;
  HANDLE dir_h = ::CreateFileW(
      raw_dir.c_str(), FILE_LIST_DIRECTORY,
      FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING,
      FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
  if (dir_h == INVALID_HANDLE_VALUE) { out.error = "directory does not exist"; return out; }
  BY_HANDLE_FILE_INFORMATION dir_info;
  std::wstring verified_dir;
  const bool dir_ok =
      ::GetFileInformationByHandle(dir_h, &dir_info) != 0 &&
      (dir_info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 &&
      (dir_info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0 &&
      QueryFinalPathFromHandle(dir_h, &verified_dir);
  if (!dir_ok) { ::CloseHandle(dir_h); out.error = "invalid download directory"; return out; }
  const std::wstring dir_prefix =
      verified_dir.back() == L'\\' ? verified_dir : (verified_dir + L"\\");
  for (int attempt = 0; attempt < 1000; ++attempt) {
    const std::string candidate =
        attempt == 0 ? safe_name : (std::to_string(attempt) + "-" + safe_name);
    const std::filesystem::path dst = std::filesystem::path(verified_dir) / candidate;
    if (!::CopyFileExW(src.c_str(), dst.c_str(), nullptr, nullptr, nullptr,
                       COPY_FILE_FAIL_IF_EXISTS)) {
      if (::GetLastError() == ERROR_FILE_EXISTS) continue;
      out.error = "could not copy download to destination directory";
      break;
    }
    HANDLE dst_h = ::CreateFileW(
        dst.c_str(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE,
        nullptr, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    std::wstring dst_final;
    BY_HANDLE_FILE_INFORMATION dst_info;
    bool dst_verified =
        dst_h != INVALID_HANDLE_VALUE &&
        ::GetFileInformationByHandle(dst_h, &dst_info) != 0 &&
        (dst_info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0 &&
        QueryFinalPathFromHandle(dst_h, &dst_final) &&
        dst_final.rfind(dir_prefix, 0) == 0;
    if (dst_h != INVALID_HANDLE_VALUE) ::CloseHandle(dst_h);
    if (dst_verified) {
      const auto parent_path = std::filesystem::path(dst_final).parent_path();
      HANDLE par_h = ::CreateFileW(
          parent_path.c_str(), FILE_LIST_DIRECTORY,
          FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING,
          FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
      BY_HANDLE_FILE_INFORMATION par_info;
      dst_verified =
          par_h != INVALID_HANDLE_VALUE &&
          ::GetFileInformationByHandle(par_h, &par_info) != 0 &&
          par_info.dwVolumeSerialNumber == dir_info.dwVolumeSerialNumber &&
          par_info.nFileIndexHigh == dir_info.nFileIndexHigh &&
          par_info.nFileIndexLow == dir_info.nFileIndexLow;
      if (par_h != INVALID_HANDLE_VALUE) ::CloseHandle(par_h);
    }
    if (!dst_verified) {
      ::DeleteFileW(dst.c_str());
      out.error = "destination directory changed during relocation";
      break;
    }
    ::CloseHandle(dir_h);
    ::DeleteFileW(src.c_str());
    out.ok = true;
    out.final_path = std::filesystem::path(StripWinExtendedPrefix(dst_final)).string();
    return out;
  }
  ::CloseHandle(dir_h);
  if (out.error.empty()) out.error = "too many colliding filenames in download directory";
  return out;
#endif
}

}

#endif
