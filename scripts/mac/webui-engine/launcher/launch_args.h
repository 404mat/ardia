#ifndef ARDIA_MAC_WEBUI_LAUNCH_ARGS_H_
#define ARDIA_MAC_WEBUI_LAUNCH_ARGS_H_

#include <dirent.h>
#include <limits.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/stat.h>
#include <unistd.h>

enum { kArdiaLaunchExtraArgs = 5, kArdiaLaunchPathLimit = 4096, kArdiaLaunchRefused = -1, kArdiaSymbolicLinkHopLimit = 40 };

#define ARDIA_LAUNCH_DEFAULT_DATA_SUFFIX "/Library/Application Support/Ardia WebUI Dev"
#define ARDIA_LAUNCH_SUPPORT_SUFFIX "/Library/Application Support/"

static const char* const kArdiaLiveProfileNames[] = {"com.ardia.browser", "Ardia", "com.netnyahoo.browser"};

enum {
  kArdiaLiveProfileNameCount = (int)(sizeof(kArdiaLiveProfileNames) / sizeof(kArdiaLiveProfileNames[0])),
  kArdiaLiveHomeLimit = 2,
  kArdiaLiveRootLimit = 2 * kArdiaLiveHomeLimit * kArdiaLiveProfileNameCount
};

typedef struct {
  char path[kArdiaLaunchPathLimit];
  struct stat status;
  int exists;
  int fold_case;
} ArdiaLiveRoot;

typedef struct {
  char data[kArdiaLaunchPathLimit];
  char user_data[kArdiaLaunchPathLimit + 32];
  char ardia_data[kArdiaLaunchPathLimit + 32];
} ArdiaLaunchStorage;

static inline int ArdiaAsciiSpace(char c) {
  return c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '\v' || c == '\f';
}

static inline int ArdiaSwitchTerminator(const char* arg) {
  if (!arg) {
    return 0;
  }
  while (ArdiaAsciiSpace(*arg)) {
    ++arg;
  }
  if (strncmp(arg, "--", 2) != 0) {
    return 0;
  }
  for (arg += 2; *arg; ++arg) {
    if (!ArdiaAsciiSpace(*arg)) {
      return 0;
    }
  }
  return 1;
}

static inline int ArdiaSwitchEnd(int argc, const char* const argv[]) {
  for (int i = 1; i < argc; ++i) {
    if (ArdiaSwitchTerminator(argv[i])) {
      return i;
    }
  }
  return argc;
}

static inline int ArdiaHasSwitch(int argc, const char* const argv[], const char* prefix) {
  const size_t length = strlen(prefix);
  const int end = ArdiaSwitchEnd(argc, argv);
  for (int i = 1; i < end; ++i) {
    if (argv[i] && strncmp(argv[i], prefix, length) == 0) {
      return 1;
    }
  }
  return 0;
}

static inline int ArdiaBackgroundValue(const char* value) {
  return value && (strcmp(value, "1") == 0 || strcmp(value, "true") == 0);
}

static inline int ArdiaUsablePath(const char* path) {
  return path && *path && strlen(path) < kArdiaLaunchPathLimit;
}

static inline int ArdiaJoinPath(char* out, size_t size, const char* head, const char* tail) {
  const int written = snprintf(out, size, "%s/%s", head, tail);
  return written > 0 && (size_t)written < size;
}

static inline void ArdiaDropLastComponent(char* path) {
  char* slash = strrchr(path, '/');
  if (!slash) {
    return;
  }
  if (slash == path) {
    path[1] = '\0';
  } else {
    *slash = '\0';
  }
}

static inline int ArdiaIsSymbolicLink(const char* path) {
  struct stat link;
  return lstat(path, &link) == 0 && S_ISLNK(link.st_mode);
}

static inline int ArdiaFollowDanglingLink(char* out, const char* rest, char* pending, size_t pending_size) {
  char target[kArdiaLaunchPathLimit];
  const ssize_t length = readlink(out, target, sizeof(target) - 1);
  if (length <= 0 || (size_t)length >= sizeof(target) - 1) {
    return 0;
  }
  target[length] = '\0';
  ArdiaDropLastComponent(out);
  if (target[0] == '/') {
    out[0] = '/';
    out[1] = '\0';
  }
  char joined[2 * kArdiaLaunchPathLimit];
  const int written = snprintf(joined, sizeof(joined), "%s%s", target, rest);
  if (written <= 0 || (size_t)written >= sizeof(joined) || (size_t)written >= pending_size) {
    return 0;
  }
  memcpy(pending, joined, (size_t)written + 1);
  return 1;
}

static inline int ArdiaCanonicalPath(const char* path, char* out, size_t size) {
  char resolved[PATH_MAX];
  char pending[2 * kArdiaLaunchPathLimit];
  int hops = 0;
  if (!path || size < 2 || strlen(path) >= sizeof(pending)) {
    return 0;
  }
  out[0] = '/';
  out[1] = '\0';
  if (path[0] != '/') {
    if (!getcwd(resolved, sizeof(resolved)) || strlen(resolved) >= size) {
      return 0;
    }
    memcpy(out, resolved, strlen(resolved) + 1);
  }
  memcpy(pending, path, strlen(path) + 1);
  const char* cursor = pending;
  while (*cursor) {
    while (*cursor == '/') {
      ++cursor;
    }
    const char* end = cursor;
    while (*end && *end != '/') {
      ++end;
    }
    const size_t length = (size_t)(end - cursor);
    if (length == 0) {
      break;
    }
    if (length == 2 && cursor[0] == '.' && cursor[1] == '.') {
      ArdiaDropLastComponent(out);
    } else if (length != 1 || cursor[0] != '.') {
      const size_t used = strlen(out);
      const size_t slash = out[used - 1] == '/' ? 0 : 1;
      if (used + slash + length + 1 > size) {
        return 0;
      }
      if (slash) {
        out[used] = '/';
      }
      memcpy(out + used + slash, cursor, length);
      out[used + slash + length] = '\0';
      if (realpath(out, resolved)) {
        if (strlen(resolved) >= size) {
          return 0;
        }
        memcpy(out, resolved, strlen(resolved) + 1);
      } else if (ArdiaIsSymbolicLink(out)) {
        char rest[2 * kArdiaLaunchPathLimit];
        snprintf(rest, sizeof(rest), "%s", end);
        if (++hops > kArdiaSymbolicLinkHopLimit || !ArdiaFollowDanglingLink(out, rest, pending, sizeof(pending))) {
          return 0;
        }
        cursor = pending;
        continue;
      }
    }
    cursor = end;
  }
  return 1;
}

static inline int ArdiaFoldsCase(const char* path) {
#ifdef _PC_CASE_SENSITIVE
  char probe[kArdiaLaunchPathLimit];
  struct stat status;
  snprintf(probe, sizeof(probe), "%s", path);
  while (strlen(probe) > 1 && stat(probe, &status) != 0) {
    ArdiaDropLastComponent(probe);
  }
  return pathconf(probe, _PC_CASE_SENSITIVE) != 1;
#else
  (void)path;
  return 0;
#endif
}

static inline int ArdiaAddLiveRoot(const char* path, ArdiaLiveRoot* roots, int count) {
  if (count >= kArdiaLiveRootLimit) {
    return kArdiaLaunchRefused;
  }
  if (!ArdiaCanonicalPath(path, roots[count].path, sizeof(roots[count].path))) {
    const int written = snprintf(roots[count].path, sizeof(roots[count].path), "%s", path);
    if (written <= 0 || (size_t)written >= sizeof(roots[count].path)) {
      return kArdiaLaunchRefused;
    }
  }
  roots[count].exists = stat(roots[count].path, &roots[count].status) == 0;
  roots[count].fold_case = ArdiaFoldsCase(roots[count].path);
  return count + 1;
}

static inline int ArdiaHomeRoots(const char* home, ArdiaLiveRoot* roots, int count) {
  for (int i = 0; i < kArdiaLiveProfileNameCount; ++i) {
    char root[kArdiaLaunchPathLimit];
    char engine[kArdiaLaunchPathLimit];
    const int written = snprintf(root, sizeof(root), "%s%s%s", home, ARDIA_LAUNCH_SUPPORT_SUFFIX, kArdiaLiveProfileNames[i]);
    if (written <= 0 || (size_t)written >= sizeof(root) || !ArdiaJoinPath(engine, sizeof(engine), root, "Chromium")) {
      return kArdiaLaunchRefused;
    }
    count = ArdiaAddLiveRoot(root, roots, count);
    if (count >= 0 && ArdiaIsSymbolicLink(engine)) {
      count = ArdiaAddLiveRoot(engine, roots, count);
    }
    if (count < 0) {
      return kArdiaLaunchRefused;
    }
  }
  return count;
}

static inline int ArdiaUsableHome(const char* home) {
  return ArdiaUsablePath(home) && home[0] == '/';
}

static inline int ArdiaLiveRoots(const char* home, const char* account_home, ArdiaLiveRoot* roots) {
  if (!ArdiaUsableHome(home) || (account_home && *account_home && !ArdiaUsableHome(account_home))) {
    return kArdiaLaunchRefused;
  }
  int count = ArdiaHomeRoots(home, roots, 0);
  if (count >= 0 && account_home && *account_home && strcmp(account_home, home) != 0) {
    count = ArdiaHomeRoots(account_home, roots, count);
  }
  return count;
}

static inline int ArdiaWithinRoot(const char* canonical, const ArdiaLiveRoot* root) {
  const size_t length = strlen(root->path);
  const int same = root->fold_case ? strncasecmp(canonical, root->path, length) == 0 : strncmp(canonical, root->path, length) == 0;
  if (same && (canonical[length] == '\0' || canonical[length] == '/')) {
    return 1;
  }
  if (!root->exists) {
    return 0;
  }
  char ancestor[kArdiaLaunchPathLimit];
  snprintf(ancestor, sizeof(ancestor), "%s", canonical);
  while (strlen(ancestor) > 1) {
    struct stat status;
    if (stat(ancestor, &status) == 0 && status.st_dev == root->status.st_dev && status.st_ino == root->status.st_ino) {
      return 1;
    }
    ArdiaDropLastComponent(ancestor);
  }
  return 0;
}

static inline int ArdiaCandidateInside(const char* candidate, const ArdiaLiveRoot* roots, int count) {
  char canonical[kArdiaLaunchPathLimit];
  if (!ArdiaCanonicalPath(candidate, canonical, sizeof(canonical))) {
    return 1;
  }
  for (int i = 0; i < count; ++i) {
    if (ArdiaWithinRoot(canonical, &roots[i])) {
      return 1;
    }
  }
  return 0;
}

static inline int ArdiaLinkedChildInside(const char* folder, const ArdiaLiveRoot* roots, int count) {
  DIR* directory = opendir(folder);
  if (!directory) {
    return 0;
  }
  int inside = 0;
  for (struct dirent* entry = readdir(directory); entry && !inside; entry = readdir(directory)) {
    char child[kArdiaLaunchPathLimit];
    if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0) {
      continue;
    }
    if (!ArdiaJoinPath(child, sizeof(child), folder, entry->d_name)) {
      inside = 1;
    } else if (ArdiaIsSymbolicLink(child)) {
      inside = ArdiaCandidateInside(child, roots, count);
    }
  }
  closedir(directory);
  return inside;
}

static inline int ArdiaDataDirInsideLiveProfile(const char* data, const char* home, const char* account_home) {
  if (!ArdiaUsablePath(data)) {
    return 1;
  }
  ArdiaLiveRoot roots[kArdiaLiveRootLimit];
  const int count = ArdiaLiveRoots(home, account_home, roots);
  char engine[kArdiaLaunchPathLimit];
  if (count < 0 || !ArdiaJoinPath(engine, sizeof(engine), data, "Chromium")) {
    return 1;
  }
  return ArdiaCandidateInside(data, roots, count) || ArdiaCandidateInside(engine, roots, count) ||
         ArdiaLinkedChildInside(data, roots, count) || ArdiaLinkedChildInside(engine, roots, count);
}

static inline const char* ArdiaResolveDataDir(const char* data, const char* home, ArdiaLaunchStorage* storage) {
  if (ArdiaUsablePath(data)) {
    return data;
  }
  if (!ArdiaUsablePath(home) || home[0] != '/') {
    return NULL;
  }
  const int written = snprintf(storage->data, sizeof(storage->data), "%s%s", home, ARDIA_LAUNCH_DEFAULT_DATA_SUFFIX);
  if (written <= 0 || (size_t)written >= sizeof(storage->data)) {
    return NULL;
  }
  return storage->data;
}

static inline int ArdiaSwitchValue(const char* arg, const char* name, char* value, size_t size, int* exact_case) {
  if (exact_case) {
    *exact_case = 0;
  }
  if (!arg) {
    return 0;
  }
  while (ArdiaAsciiSpace(*arg)) {
    ++arg;
  }
  if (arg[0] != '-') {
    return 0;
  }
  arg += arg[1] == '-' ? 2 : 1;
  const size_t length = strlen(name);
  if (strncasecmp(arg, name, length) != 0) {
    return 0;
  }
  const int is_exact = strncmp(arg, name, length) == 0;
  const char* rest = arg + length;
  const char* end = rest + strlen(rest);
  while (end > rest && ArdiaAsciiSpace(end[-1])) {
    --end;
  }
  if (rest == end) {
    value[0] = '\0';
    if (exact_case) {
      *exact_case = is_exact;
    }
    return 1;
  }
  if (*rest != '=') {
    return ArdiaAsciiSpace(*rest) ? -1 : 0;
  }
  ++rest;
  const size_t used = (size_t)(end - rest);
  if (used >= size) {
    return -1;
  }
  memcpy(value, rest, used);
  value[used] = '\0';
  if (exact_case) {
    *exact_case = is_exact;
  }
  return 1;
}

static inline int ArdiaHasNonEmptyProcessType(int argc, const char* const argv[]) {
  const int end = ArdiaSwitchEnd(argc, argv);
  for (int i = 1; i < end; ++i) {
    char value[kArdiaLaunchPathLimit];
    int exact = 0;
    const int matched = ArdiaSwitchValue(argv[i], "type", value, sizeof(value), &exact);
    if (matched == 1 && exact && value[0] != '\0') {
      return 1;
    }
  }
  return 0;
}

static inline int ArdiaExplicitDirsRefused(int argc, const char* const argv[], const char* name, const char* home,
                                           const char* account_home, int* found) {
  const int end = ArdiaSwitchEnd(argc, argv);
  for (int i = 1; i < end; ++i) {
    char value[kArdiaLaunchPathLimit];
    int exact = 0;
    const int matched = ArdiaSwitchValue(argv[i], name, value, sizeof(value), &exact);
    if (matched == 0) {
      continue;
    }
    if (exact) {
      *found = 1;
    }
    if (matched < 0 || ArdiaDataDirInsideLiveProfile(value, home, account_home)) {
      return 1;
    }
  }
  return 0;
}

static inline int ArdiaBuildLaunchArgs(int argc,
                                       const char* const argv[],
                                       const char* data,
                                       const char* home,
                                       const char* account_home,
                                       const char* background,
                                       ArdiaLaunchStorage* storage,
                                       const char** out) {
  int count = 0;
  const int end = ArdiaSwitchEnd(argc, argv);
  for (int i = 0; i < end; ++i) {
    out[count++] = argv[i];
  }
  int explicit_user_data = 0;
  int explicit_ardia_data = 0;
  if (ArdiaExplicitDirsRefused(argc, argv, "user-data-dir", home, account_home, &explicit_user_data) ||
      ArdiaExplicitDirsRefused(argc, argv, "ardia-data-dir", home, account_home, &explicit_ardia_data)) {
    return kArdiaLaunchRefused;
  }
  if (ArdiaHasNonEmptyProcessType(argc, argv)) {
    for (int i = end; i < argc; ++i) {
      out[count++] = argv[i];
    }
    return count;
  }
  if (explicit_user_data && data && *data && ArdiaDataDirInsideLiveProfile(data, home, account_home)) {
    return kArdiaLaunchRefused;
  }
  if (!explicit_user_data) {
    const char* resolved = ArdiaResolveDataDir(data, home, storage);
    if (resolved && ArdiaDataDirInsideLiveProfile(resolved, home, account_home)) {
      return kArdiaLaunchRefused;
    }
    if (resolved) {
      snprintf(storage->user_data, sizeof(storage->user_data), "--user-data-dir=%s/Chromium", resolved);
      snprintf(storage->ardia_data, sizeof(storage->ardia_data), "--ardia-data-dir=%s", resolved);
      out[count++] = storage->user_data;
      out[count++] = storage->ardia_data;
      out[count++] = "--use-mock-keychain";
    }
  }
  if (!ArdiaHasSwitch(argc, argv, "--ardia-shell=")) {
    out[count++] = "--ardia-shell=webui";
  }
  if (ArdiaBackgroundValue(background) && !ArdiaHasSwitch(argc, argv, "--ardia-background")) {
    out[count++] = "--ardia-background";
  }
  for (int i = end; i < argc; ++i) {
    out[count++] = argv[i];
  }
  return count;
}

#endif
