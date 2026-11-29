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

enum { kArdiaLaunchExtraArgs = 5, kArdiaLaunchPathLimit = 4096, kArdiaLaunchRefused = -1 };

#define ARDIA_LAUNCH_DEFAULT_DATA_SUFFIX "/Library/Application Support/Ardia WebUI Dev"
#define ARDIA_LAUNCH_SUPPORT_SUFFIX "/Library/Application Support/"

static const char* const kArdiaLiveProfileNames[] = {"com.ardia.browser", "Ardia", "com.netnyahoo.browser"};

enum {
  kArdiaLiveProfileNameCount = (int)(sizeof(kArdiaLiveProfileNames) / sizeof(kArdiaLiveProfileNames[0])),
  kArdiaLiveRootLimit = 2 * kArdiaLiveProfileNameCount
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

static inline int ArdiaSwitchEnd(int argc, const char* const argv[]) {
  for (int i = 1; i < argc; ++i) {
    if (argv[i] && strcmp(argv[i], "--") == 0) {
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

static inline int ArdiaCanonicalPath(const char* path, char* out, size_t size) {
  char resolved[PATH_MAX];
  if (!path || size < 2) {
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
  const char* cursor = path;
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
      }
    }
    cursor = end;
  }
  return 1;
}

static inline int ArdiaIsSymbolicLink(const char* path) {
  struct stat link;
  return lstat(path, &link) == 0 && S_ISLNK(link.st_mode);
}

static inline int ArdiaFoldsCase(const char* path) {
  char probe[kArdiaLaunchPathLimit];
  struct stat status;
  snprintf(probe, sizeof(probe), "%s", path);
  while (strlen(probe) > 1 && stat(probe, &status) != 0) {
    ArdiaDropLastComponent(probe);
  }
  return pathconf(probe, _PC_CASE_SENSITIVE) != 1;
}

static inline int ArdiaAddLiveRoot(const char* path, ArdiaLiveRoot* roots, int count) {
  if (count >= kArdiaLiveRootLimit || !ArdiaCanonicalPath(path, roots[count].path, sizeof(roots[count].path))) {
    return kArdiaLaunchRefused;
  }
  roots[count].exists = stat(roots[count].path, &roots[count].status) == 0;
  roots[count].fold_case = ArdiaFoldsCase(roots[count].path);
  return count + 1;
}

static inline int ArdiaLiveRoots(const char* home, ArdiaLiveRoot* roots) {
  int count = 0;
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

static inline int ArdiaDataDirInsideLiveProfile(const char* data, const char* home) {
  if (!ArdiaUsablePath(data) || !ArdiaUsablePath(home) || home[0] != '/') {
    return 1;
  }
  ArdiaLiveRoot roots[kArdiaLiveRootLimit];
  const int count = ArdiaLiveRoots(home, roots);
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

static inline int ArdiaBuildLaunchArgs(int argc,
                                       const char* const argv[],
                                       const char* data,
                                       const char* home,
                                       const char* background,
                                       ArdiaLaunchStorage* storage,
                                       const char** out) {
  int count = 0;
  const int end = ArdiaSwitchEnd(argc, argv);
  for (int i = 0; i < end; ++i) {
    out[count++] = argv[i];
  }
  if (ArdiaHasSwitch(argc, argv, "--type=")) {
    for (int i = end; i < argc; ++i) {
      out[count++] = argv[i];
    }
    return count;
  }
  if (!ArdiaHasSwitch(argc, argv, "--user-data-dir=")) {
    const char* resolved = ArdiaResolveDataDir(data, home, storage);
    if (resolved && ArdiaDataDirInsideLiveProfile(resolved, home)) {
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
