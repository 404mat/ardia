// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_CLI_TAB_INTERCEPTORS_RELOCATE_H_
#define CHROME_BROWSER_ARDIA_AC_CLI_TAB_INTERCEPTORS_RELOCATE_H_

#include <atomic>
#include <cstdint>
#include <cstring>
#include <filesystem>
#include <random>
#include <string>

#if defined(__APPLE__)
#include <stdio.h>
#elif defined(__linux__)
#include <linux/fs.h>
#include <sys/syscall.h>
#endif

#include "chrome/browser/ardia/ac_cli_tab_interceptors_fs.h"

namespace ardia {

struct DownloadRelocateResult {
  bool ok = false;
  std::string final_path;
  std::string error;
};

#if !defined(_WIN32)
inline bool CopyVerifyAndSyncFd(int src_fd,
                                uint64_t src_size,
                                int dst_fd,
                                std::string* error) {
  if (::lseek(src_fd, 0, SEEK_SET) < 0) {
    return FailFs(error, std::strerror(errno));
  }
  char buf[65536];
  uint64_t total_written = 0;
  ssize_t n = 0;
  while ((n = ::read(src_fd, buf, sizeof(buf))) > 0) {
    for (ssize_t off = 0; off < n;) {
      const ssize_t w = ::write(dst_fd, buf + off, static_cast<size_t>(n - off));
      if (w <= 0) {
        return FailFs(error, std::strerror(errno));
      }
      off += w;
      total_written += static_cast<uint64_t>(w);
    }
  }
  if (n < 0) {
    return FailFs(error, std::strerror(errno));
  }
  if (total_written != src_size) {
    return FailFs(error, "incomplete download copy");
  }
  if (!PreservePosixXattrs(src_fd, dst_fd, error)) {
    return false;
  }
  if (::fsync(dst_fd) != 0) {
    return FailFs(error, std::strerror(errno));
  }
  struct stat dst_st;
  if (::fstat(dst_fd, &dst_st) != 0 ||
      static_cast<uint64_t>(dst_st.st_size) != src_size) {
    return FailFs(error, "staged download verification failed");
  }
  return true;
}

inline int PublishStagedFileNoOverwrite(int stage_fd,
                                        int dir_fd,
                                        const char* candidate) {
#if defined(__APPLE__)
  if (::renameatx_np(stage_fd, "payload", dir_fd, candidate, RENAME_EXCL) == 0) {
    return 0;
  }
  if (errno == ENOTSUP || errno == EINVAL || errno == ENOSYS) {
    if (::linkat(stage_fd, "payload", dir_fd, candidate, 0) == 0) {
      ::unlinkat(stage_fd, "payload", 0);
      return 0;
    }
  }
  return -1;
#elif defined(__linux__) && defined(SYS_renameat2)
#ifndef RENAME_NOREPLACE
  constexpr unsigned int kRenameNoReplace = 1u << 0;
#else
  constexpr unsigned int kRenameNoReplace = RENAME_NOREPLACE;
#endif
  if (::syscall(SYS_renameat2, stage_fd, "payload", dir_fd, candidate,
                kRenameNoReplace) == 0) {
    return 0;
  }
  if (errno == ENOSYS || errno == EINVAL || errno == ENOTSUP) {
    if (::linkat(stage_fd, "payload", dir_fd, candidate, 0) == 0) {
      ::unlinkat(stage_fd, "payload", 0);
      return 0;
    }
  }
  return -1;
#else
  if (::linkat(stage_fd, "payload", dir_fd, candidate, 0) == 0) {
    ::unlinkat(stage_fd, "payload", 0);
    return 0;
  }
  return -1;
#endif
}
#else
inline bool VerifyWindowsHandleParent(
    HANDLE target_h,
    const std::wstring& dir_prefix,
    const BY_HANDLE_FILE_INFORMATION& dir_info,
    BY_HANDLE_FILE_INFORMATION* out_info,
    std::wstring* out_final) {
  if (!::GetFileInformationByHandle(target_h, out_info) ||
      (out_info->dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 ||
      !QueryFinalPathFromHandle(target_h, out_final) ||
      out_final->rfind(dir_prefix, 0) != 0) {
    return false;
  }
  const std::wstring parent_w = WindowsParentDirectory(*out_final);
  HANDLE par_h = ::CreateFileW(
      parent_w.c_str(), FILE_LIST_DIRECTORY,
      FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING,
      FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
  if (par_h == INVALID_HANDLE_VALUE) {
    return false;
  }
  BY_HANDLE_FILE_INFORMATION par_info;
  const bool matched =
      ::GetFileInformationByHandle(par_h, &par_info) != 0 &&
      par_info.dwVolumeSerialNumber == dir_info.dwVolumeSerialNumber &&
      par_info.nFileIndexHigh == dir_info.nFileIndexHigh &&
      par_info.nFileIndexLow == dir_info.nFileIndexLow;
  ::CloseHandle(par_h);
  return matched;
}

inline bool CopyWindowsZoneIdentifier(const std::wstring& src_final,
                                      const std::wstring& dst_final,
                                      std::string* error) {
  const std::wstring src_ads = src_final + L":Zone.Identifier";
  HANDLE in = ::CreateFileW(src_ads.c_str(), GENERIC_READ,
                            FILE_SHARE_READ | FILE_SHARE_DELETE, nullptr,
                            OPEN_EXISTING, 0, nullptr);
  if (in == INVALID_HANDLE_VALUE) {
    const DWORD err = ::GetLastError();
    if (err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND) return true;
    return FailFs(error, "could not read Zone.Identifier metadata");
  }
  const std::wstring dst_ads = dst_final + L":Zone.Identifier";
  HANDLE out = ::CreateFileW(
      dst_ads.c_str(), GENERIC_WRITE,
      FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr,
      CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
  if (out == INVALID_HANDLE_VALUE) {
    ::CloseHandle(in);
    return FailFs(error, "could not write Zone.Identifier metadata");
  }
  char buf[16384];
  bool ok = true;
  for (;;) {
    DWORD got = 0;
    if (!::ReadFile(in, buf, sizeof(buf), &got, nullptr)) {
      ok = false;
      break;
    }
    if (got == 0) break;
    DWORD written = 0;
    if (!::WriteFile(out, buf, got, &written, nullptr) || written != got) {
      ok = false;
      break;
    }
  }
  if (ok && !::FlushFileBuffers(out)) ok = false;
  ::CloseHandle(out);
  ::CloseHandle(in);
  return ok ? true : FailFs(error, "could not preserve Zone.Identifier metadata");
}
#endif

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
  struct stat dir_st;
  if (::fstat(dir_fd, &dir_st) != 0) {
    out.error = std::strerror(errno);
    ::close(dir_fd);
    return out;
  }
  int src_fd = ::open(src_path.c_str(),
                      O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC);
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

#if defined(__linux__) && defined(O_TMPFILE)
  int tmp_fd = ::openat(dir_fd, ".", O_TMPFILE | O_RDWR | O_CLOEXEC, 0600);
  if (tmp_fd >= 0) {
    if (!CopyVerifyAndSyncFd(src_fd, static_cast<uint64_t>(src_st.st_size),
                             tmp_fd, &out.error)) {
      ::close(tmp_fd);
      ::close(src_fd);
      ::close(dir_fd);
      return out;
    }
    const std::string proc_fd = "/proc/self/fd/" + std::to_string(tmp_fd);
    bool fallback_to_stage = false;
    for (int attempt = 0; attempt < 1000; ++attempt) {
      const std::string candidate =
          attempt == 0 ? safe_name : (std::to_string(attempt) + "-" + safe_name);
      if (::linkat(AT_FDCWD, proc_fd.c_str(), dir_fd, candidate.c_str(),
                   AT_SYMLINK_FOLLOW) == 0) {
        ::close(tmp_fd);
        ::close(src_fd);
        ::close(dir_fd);
        out.ok = true;
        out.final_path =
            (std::filesystem::path(canonical_dir) / candidate).string();
        return out;
      }
      const int err = errno;
      if (err == EEXIST) continue;
      if (err == ENOENT || err == EPERM || err == EACCES || err == EXDEV ||
          err == EOPNOTSUPP || err == ENOTSUP) {
        fallback_to_stage = true;
      } else {
        out.error = std::strerror(err);
      }
      break;
    }
    ::close(tmp_fd);
    if (!fallback_to_stage) {
      ::close(src_fd);
      ::close(dir_fd);
      if (out.error.empty()) {
        out.error = "too many colliding filenames in download directory";
      }
      return out;
    }
  } else if (errno != EOPNOTSUPP && errno != ENOTSUP && errno != EINVAL &&
             errno != EISDIR) {
    out.error = std::strerror(errno);
    ::close(src_fd);
    ::close(dir_fd);
    return out;
  }
#endif

  if (!VerifySafeDownloadStagingDir(dir_fd, dir_st, &out.error)) {
    ::close(src_fd);
    ::close(dir_fd);
    return out;
  }

  static std::atomic<uint64_t> g_stage_seq{0};
  std::random_device rd;
  int stage_fd = -1;
  std::string stage_name;
  for (int attempt = 0; attempt < 64; ++attempt) {
    const uint64_t seq = g_stage_seq.fetch_add(1, std::memory_order_relaxed);
    const uint64_t rnd =
        (static_cast<uint64_t>(rd()) << 32) ^ static_cast<uint64_t>(rd());
    stage_name = ".ardia-dl-stage-" + std::to_string(::getpid()) + "-" +
                 std::to_string(seq) + "-" + std::to_string(rnd);
    if (::mkdirat(dir_fd, stage_name.c_str(), 0700) == 0) {
      stage_fd = ::openat(dir_fd, stage_name.c_str(),
                          O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
      if (stage_fd < 0) {
        out.error = std::strerror(errno);
        ::unlinkat(dir_fd, stage_name.c_str(), AT_REMOVEDIR);
        break;
      }
      struct stat stage_st;
      const bool stage_ok =
          StripAndVerifyPrivateStageAcl(stage_fd, &out.error) &&
          ::fstat(stage_fd, &stage_st) == 0 && S_ISDIR(stage_st.st_mode) &&
          stage_st.st_dev == dir_st.st_dev && stage_st.st_uid == ::geteuid() &&
          (stage_st.st_mode & 0077) == 0;
      if (!stage_ok) {
        ::close(stage_fd);
        stage_fd = -1;
        if (out.error.empty()) out.error = "staging directory validation failed";
        ::unlinkat(dir_fd, stage_name.c_str(), AT_REMOVEDIR);
        break;
      }
      break;
    }
    if (errno != EEXIST) {
      out.error = std::strerror(errno);
      break;
    }
  }
  if (stage_fd < 0) {
    ::close(src_fd);
    ::close(dir_fd);
    if (out.error.empty()) out.error = "could not create staging directory";
    return out;
  }

  int dst_fd = ::openat(stage_fd, "payload",
                        O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC,
                        0600);
  if (dst_fd < 0) {
    out.error = std::strerror(errno);
    ::close(stage_fd);
    ::unlinkat(dir_fd, stage_name.c_str(), AT_REMOVEDIR);
    ::close(src_fd);
    ::close(dir_fd);
    return out;
  }
  bool write_ok = CopyVerifyAndSyncFd(
      src_fd, static_cast<uint64_t>(src_st.st_size), dst_fd, &out.error);
  const int close_rc = ::close(dst_fd);
  if (write_ok && close_rc != 0) {
    write_ok = false;
    out.error = std::strerror(errno);
  }
  if (!write_ok) {
    ::unlinkat(stage_fd, "payload", 0);
    ::close(stage_fd);
    ::unlinkat(dir_fd, stage_name.c_str(), AT_REMOVEDIR);
    ::close(src_fd);
    ::close(dir_fd);
    return out;
  }

  for (int attempt = 0; attempt < 1000; ++attempt) {
    const std::string candidate =
        attempt == 0 ? safe_name : (std::to_string(attempt) + "-" + safe_name);
    if (PublishStagedFileNoOverwrite(stage_fd, dir_fd, candidate.c_str()) == 0) {
      ::close(stage_fd);
      ::unlinkat(dir_fd, stage_name.c_str(), AT_REMOVEDIR);
      ::close(src_fd);
      ::close(dir_fd);
      out.ok = true;
      out.final_path = (std::filesystem::path(canonical_dir) / candidate).string();
      return out;
    }
    if (errno == EEXIST) continue;
    out.error = std::strerror(errno);
    break;
  }
  ::unlinkat(stage_fd, "payload", 0);
  ::close(stage_fd);
  ::unlinkat(dir_fd, stage_name.c_str(), AT_REMOVEDIR);
  ::close(src_fd);
  ::close(dir_fd);
  if (out.error.empty()) {
    out.error = "too many colliding filenames in download directory";
  }
  return out;
#else
  if (!ValidateInterceptorPathSyntax(dst_dir_path, &out.error)) return out;
  const std::filesystem::path raw_dir(dst_dir_path);
  if (HasDisallowedSymlinkInPath(raw_dir, &out.error)) return out;
  HANDLE dir_h = ::CreateFileW(
      raw_dir.c_str(), FILE_LIST_DIRECTORY,
      FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING,
      FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
  if (dir_h == INVALID_HANDLE_VALUE) {
    out.error = "directory does not exist";
    return out;
  }
  BY_HANDLE_FILE_INFORMATION dir_info;
  std::wstring verified_dir;
  const bool dir_ok =
      ::GetFileInformationByHandle(dir_h, &dir_info) != 0 &&
      (dir_info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 &&
      (dir_info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0 &&
      QueryFinalPathFromHandle(dir_h, &verified_dir);
  if (!dir_ok) {
    ::CloseHandle(dir_h);
    out.error = "invalid download directory";
    return out;
  }
  HANDLE src_h = ::CreateFileW(src.c_str(), GENERIC_READ | DELETE,
                               FILE_SHARE_READ, nullptr, OPEN_EXISTING,
                               FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
  if (src_h == INVALID_HANDLE_VALUE) {
    ::CloseHandle(dir_h);
    out.error = "could not open downloaded source file";
    return out;
  }
  BY_HANDLE_FILE_INFORMATION src_info;
  std::wstring src_final;
  const bool src_ok =
      ::GetFileInformationByHandle(src_h, &src_info) != 0 &&
      (src_info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0 &&
      (src_info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0 &&
      QueryFinalPathFromHandle(src_h, &src_final);
  if (!src_ok) {
    ::CloseHandle(src_h);
    ::CloseHandle(dir_h);
    out.error = "downloaded source must be a regular file";
    return out;
  }
  const uint64_t src_size =
      (static_cast<uint64_t>(src_info.nFileSizeHigh) << 32) |
      static_cast<uint64_t>(src_info.nFileSizeLow);
  const std::wstring dir_prefix =
      verified_dir.back() == L'\\' ? verified_dir : (verified_dir + L"\\");
  for (int attempt = 0; attempt < 1000; ++attempt) {
    const std::string candidate =
        attempt == 0 ? safe_name : (std::to_string(attempt) + "-" + safe_name);
    const std::filesystem::path dst =
        std::filesystem::path(verified_dir) / candidate;
    HANDLE dst_h = ::CreateFileW(
        dst.c_str(), GENERIC_READ | GENERIC_WRITE | DELETE, FILE_SHARE_READ,
        nullptr, CREATE_NEW,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    if (dst_h == INVALID_HANDLE_VALUE) {
      if (::GetLastError() == ERROR_FILE_EXISTS) continue;
      out.error = "could not create redirected download file";
      break;
    }
    BY_HANDLE_FILE_INFORMATION dst_info;
    std::wstring dst_final;
    bool ok = VerifyWindowsHandleParent(dst_h, dir_prefix, dir_info, &dst_info,
                                        &dst_final);
    if (!ok) {
      out.error = "destination directory changed during relocation";
    }
    LARGE_INTEGER zero = {};
    if (ok && !::SetFilePointerEx(src_h, zero, nullptr, FILE_BEGIN)) {
      ok = false;
      out.error = "could not seek source download file";
    }
    char buf[65536];
    uint64_t total_written = 0;
    while (ok) {
      DWORD got = 0;
      if (!::ReadFile(src_h, buf, sizeof(buf), &got, nullptr)) {
        ok = false;
        out.error = "read failed";
        break;
      }
      if (got == 0) break;
      DWORD written = 0;
      if (!::WriteFile(dst_h, buf, got, &written, nullptr) || written != got) {
        ok = false;
        out.error = "write failed";
        break;
      }
      total_written += static_cast<uint64_t>(written);
    }
    if (ok && total_written != src_size) {
      ok = false;
      out.error = "incomplete download copy";
    }
    if (ok && !::FlushFileBuffers(dst_h)) {
      ok = false;
      out.error = "flush failed";
    }
    if (ok && !CopyWindowsZoneIdentifier(src_final, dst_final, &out.error)) {
      ok = false;
    }
    if (ok) {
      BY_HANDLE_FILE_INFORMATION post_info;
      std::wstring post_final;
      const bool post_ok = VerifyWindowsHandleParent(
          dst_h, dir_prefix, dir_info, &post_info, &post_final);
      const uint64_t post_size =
          post_ok ? ((static_cast<uint64_t>(post_info.nFileSizeHigh) << 32) |
                     static_cast<uint64_t>(post_info.nFileSizeLow))
                  : 0;
      if (!post_ok ||
          post_info.dwVolumeSerialNumber != dst_info.dwVolumeSerialNumber ||
          post_info.nFileIndexHigh != dst_info.nFileIndexHigh ||
          post_info.nFileIndexLow != dst_info.nFileIndexLow ||
          post_size != src_size) {
        ok = false;
        out.error = "redirected download verification failed";
      }
    }
    if (ok) {
      FILE_DISPOSITION_INFO disp = {TRUE};
      if (!::SetFileInformationByHandle(src_h, FileDispositionInfo, &disp,
                                        sizeof(disp))) {
        ok = false;
        out.error = "could not delete source download file";
      }
    }
    if (!ok) {
      FILE_DISPOSITION_INFO disp = {TRUE};
      ::SetFileInformationByHandle(dst_h, FileDispositionInfo, &disp,
                                   sizeof(disp));
      ::CloseHandle(dst_h);
      break;
    }
    ::CloseHandle(src_h);
    ::CloseHandle(dst_h);
    ::CloseHandle(dir_h);
    out.ok = true;
    out.final_path =
        std::filesystem::path(StripWinExtendedPrefix(dst_final)).string();
    return out;
  }
  ::CloseHandle(src_h);
  ::CloseHandle(dir_h);
  if (out.error.empty()) {
    out.error = "too many colliding filenames in download directory";
  }
  return out;
#endif
}

}

#endif
