#include <dlfcn.h>
#include <libgen.h>
#include <limits.h>
#include <mach-o/dyld.h>
#include <pwd.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "launch_args.h"

static const char* ArdiaAccountHomeDirectory(void) {
  static char account_home[kArdiaLaunchPathLimit];
  const struct passwd* account = getpwuid(getuid());
  if (!account || !account->pw_dir || !*account->pw_dir) {
    return NULL;
  }
  if (strlen(account->pw_dir) >= sizeof(account_home)) {
    return account->pw_dir;
  }
  memcpy(account_home, account->pw_dir, strlen(account->pw_dir) + 1);
  return account_home;
}

static const char* ArdiaHomeDirectory(const char* account_home) {
  const char* home = getenv("HOME");
  return home && *home ? home : account_home;
}

int main(int argc, const char* argv[]) {
  const char** args = calloc((size_t)argc + kArdiaLaunchExtraArgs + 1, sizeof(char*));
  static ArdiaLaunchStorage storage;
  if (!args) {
    return 1;
  }
  const char* account_home = ArdiaAccountHomeDirectory();
  const int count = ArdiaBuildLaunchArgs(argc, argv, getenv("ARDIA_DATA_DIR"), ArdiaHomeDirectory(account_home), account_home,
                                         getenv("ARDIA_BACKGROUND"), &storage, args);
  if (count == kArdiaLaunchRefused) {
    fprintf(stderr, "Ardia WebUI Dev: the data dir (ARDIA_DATA_DIR, --user-data-dir or --ardia-data-dir) points into the installed app's profile; refusing to start. Pass a copy in a scratch directory\n");
    return 1;
  }
  char executable[PATH_MAX];
  uint32_t size = sizeof(executable);
  if (_NSGetExecutablePath(executable, &size) != 0) {
    return 1;
  }
  char framework[PATH_MAX];
  snprintf(framework, sizeof(framework),
           "%s/../Frameworks/Chromium Framework.framework/Chromium Framework",
           dirname(executable));
  void* library = dlopen(framework, RTLD_LAZY | RTLD_LOCAL | RTLD_FIRST);
  if (!library) {
    fprintf(stderr, "Ardia WebUI Dev: %s\n", dlerror());
    return 1;
  }
  int (*chrome_main)(int, const char**) =
      (int (*)(int, const char**))dlsym(library, "ChromeMain");
  if (!chrome_main) {
    fprintf(stderr, "Ardia WebUI Dev: no ChromeMain in %s\n", framework);
    return 1;
  }
  return chrome_main(count, args);
}
