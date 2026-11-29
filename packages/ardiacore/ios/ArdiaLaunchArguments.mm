#import "ArdiaLaunchArguments.h"

#include <ctype.h>
#include <string.h>
#include <strings.h>

namespace {

BOOL AsciiSpace(char c) {
  return c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '\v' || c == '\f';
}

const char *_Nullable SwitchName(const char *_Nullable argument) {
  if (!argument) return nullptr;
  while (AsciiSpace(*argument)) argument++;
  if (argument[0] != '-') return nullptr;
  const char *name = argument + (argument[1] == '-' ? 2 : 1);
  return *name && !AsciiSpace(*name) ? name : nullptr;
}

}

BOOL ArdiaSwitchTerminator(const char *argument) {
  if (!argument) return NO;
  while (AsciiSpace(*argument)) argument++;
  if (strncmp(argument, "--", 2) != 0) return NO;
  for (const char *rest = argument + 2; *rest; rest++)
    if (!AsciiSpace(*rest)) return NO;
  return YES;
}

BOOL ArdiaSwitchNameHasPrefix(const char *argument, const char *prefix) {
  const char *name = SwitchName(argument);
  return name && prefix && strncasecmp(name, prefix, strlen(prefix)) == 0;
}

NSUInteger ArdiaUserDataDirectorySwitchSpan(const char *argument, const char *following) {
  static const char kSwitchName[] = "user-data-dir";
  const size_t length = sizeof(kSwitchName) - 1;
  const char *name = SwitchName(argument);
  if (!name || strncasecmp(name, kSwitchName, length) != 0) return 0;
  const unsigned char next = (unsigned char)name[length];
  if (next == '=' || isspace(next)) return 1;
  if (next != '\0') return 0;
  if (!following) return 1;
  while (AsciiSpace(*following)) following++;
  return following[0] != '-' ? 2 : 1;
}

BOOL ArdiaMediaAutoAcceptSwitch(const char *argument) {
  return ArdiaSwitchNameHasPrefix(argument, "use-fake-ui-for-media-stream") ||
         ArdiaSwitchNameHasPrefix(argument, "auto-accept-camera-and-microphone-capture");
}

NSUInteger ArdiaForwardedArguments(int argc, const char *const *argv, BOOL background, const char **out) {
  NSUInteger count = 0;
  for (int i = 1; argv && i < argc; i++) {
    const char *arg = argv[i];
    if (!arg) break;
    if (ArdiaSwitchTerminator(arg)) {
      for (int rest = i; rest < argc && argv[rest]; rest++) out[count++] = argv[rest];
      break;
    }
    if (const NSUInteger span = ArdiaUserDataDirectorySwitchSpan(arg, i + 1 < argc ? argv[i + 1] : nullptr)) {
      i += (int)span - 1;
      continue;
    }
    const BOOL cocoaDefault = arg[0] == '-' && arg[1] != '-' && isalpha((unsigned char)arg[1]) && strncmp(arg, "-psn_", 5) != 0 &&
                              i + 1 < argc && !ArdiaSwitchTerminator(argv[i + 1]);
    if (cocoaDefault) {
      i++;
      continue;
    }
    if ((background && ArdiaMediaAutoAcceptSwitch(arg)) || ArdiaSwitchNameHasPrefix(arg, "ardia-")) continue;
    out[count++] = arg;
  }
  return count;
}
