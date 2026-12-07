// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_CLI_TAB_INTERCEPTORS_FS_H_
#define CHROME_BROWSER_ARDIA_AC_CLI_TAB_INTERCEPTORS_FS_H_

#include <cstring>
#include <filesystem>
#include <fstream>
#include <string>
#include <string_view>
#include <system_error>

#if defined(_WIN32)
#include <windows.h>
#else
#include <cerrno>
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>
#endif

namespace ardia {

inline constexpr size_t kMaxInterceptorPathBytes = 4096;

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
    std::string_view seg = next == std::string_view::npos
                               ? path.substr(pos)
                               : path.substr(pos, next - pos);
    if (seg == "..") {
      if (error) *error = "path must not contain parent traversal (..)";
      return false;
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
    const std::filesystem::path target =
        std::filesystem::read_symlink(prefix, ec);
    if (!ec && (target == "private/tmp" || target == "private/var")) {
      return true;
    }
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
    if (prefix == fs_path.root_path() || part == "/" || part == "\\") {
      continue;
    }
    const std::filesystem::file_status st =
        std::filesystem::symlink_status(prefix, ec);
    if (ec) {
      if (error) *error = "path component could not be inspected";
      return true;
    }
    if (std::filesystem::is_symlink(st)) {
      if (prefix != fs_path && IsAllowedPlatformRootSymlink(prefix)) {
        continue;
      }
      if (error) *error = "symlinks are not allowed in path";
      return true;
    }
  }
  return false;
}

inline bool ValidateInterceptorRegularFile(const std::string& path,
                                           std::string* error) {
  if (!ValidateInterceptorPathSyntax(path, error)) {
    return false;
  }
  const std::filesystem::path fs_path(path);
  if (HasDisallowedSymlinkInPath(fs_path, error)) {
    return false;
  }
  std::error_code ec;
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
  const std::filesystem::path fs_path(path);
  if (HasDisallowedSymlinkInPath(fs_path, error)) {
    return false;
  }
  std::error_code ec;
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
  std::string_view base =
      sep == std::string_view::npos ? raw : raw.substr(sep + 1);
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
  if (!ValidateInterceptorDirectory(dst_dir_path, &out.error)) {
    return out;
  }
  const std::filesystem::path src(src_path);
  std::error_code ec;
  const std::filesystem::path dst_dir =
      std::filesystem::canonical(std::filesystem::path(dst_dir_path), ec);
  if (ec) {
    out.error = ec.message();
    return out;
  }
  const std::string safe_name = SanitizeDownloadFilename(
      suggested_name.empty() ? src.filename().string() : suggested_name);
  for (int attempt = 0; attempt < 1000; ++attempt) {
    const std::string candidate_name =
        attempt == 0 ? safe_name : (std::to_string(attempt) + "-" + safe_name);
    const std::filesystem::path dst = dst_dir / candidate_name;
#if !defined(_WIN32)
    if (::link(src.c_str(), dst.c_str()) == 0) {
      ::unlink(src.c_str());
      out.ok = true;
      out.final_path = dst.string();
      return out;
    }
    if (errno == EEXIST) {
      continue;
    }
    const int dst_fd =
        ::open(dst.c_str(), O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0600);
    if (dst_fd < 0) {
      if (errno == EEXIST) continue;
      out.error = std::strerror(errno);
      return out;
    }
    const int src_fd = ::open(src.c_str(), O_RDONLY | O_NOFOLLOW);
    if (src_fd < 0) {
      const int saved = errno;
      ::close(dst_fd);
      ::unlink(dst.c_str());
      out.error = std::strerror(saved);
      return out;
    }
    char buf[65536];
    bool write_ok = true;
    ssize_t n = 0;
    while ((n = ::read(src_fd, buf, sizeof(buf))) > 0) {
      ssize_t off = 0;
      while (off < n) {
        const ssize_t w =
            ::write(dst_fd, buf + off, static_cast<size_t>(n - off));
        if (w <= 0) {
          write_ok = false;
          out.error = std::strerror(errno);
          break;
        }
        off += w;
      }
      if (!write_ok) break;
    }
    if (n < 0) {
      write_ok = false;
      out.error = std::strerror(errno);
    }
    ::close(src_fd);
    ::close(dst_fd);
    if (!write_ok) {
      ::unlink(dst.c_str());
      return out;
    }
    ::unlink(src.c_str());
    out.ok = true;
    out.final_path = dst.string();
    return out;
#else
    HANDLE h = ::CreateFileW(dst.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_NEW,
                             FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) {
      if (::GetLastError() == ERROR_FILE_EXISTS) continue;
      out.error = "could not create redirected download file";
      return out;
    }
    std::ifstream in(src, std::ios::binary);
    if (!in) {
      ::CloseHandle(h);
      ::DeleteFileW(dst.c_str());
      out.error = "could not open downloaded source file";
      return out;
    }
    char buf[65536];
    bool write_ok = true;
    while (in) {
      in.read(buf, sizeof(buf));
      const std::streamsize got = in.gcount();
      if (got <= 0) break;
      DWORD written = 0;
      if (!::WriteFile(h, buf, static_cast<DWORD>(got), &written, nullptr) ||
          written != static_cast<DWORD>(got)) {
        write_ok = false;
        out.error = "write failed";
        break;
      }
    }
    in.close();
    ::CloseHandle(h);
    if (!write_ok) {
      ::DeleteFileW(dst.c_str());
      return out;
    }
    std::error_code rm_ec;
    std::filesystem::remove(src, rm_ec);
    out.ok = true;
    out.final_path = dst.string();
    return out;
#endif
  }
  out.error = "too many colliding filenames in download directory";
  return out;
}

}

#endif
