#ifndef ARDIA_LINUX_AC_LINUX_SYNC_SERVICE_H_
#define ARDIA_LINUX_AC_LINUX_SYNC_SERVICE_H_

#include <string>
#include <string_view>

#include "base/functional/callback.h"
#include "base/values.h"

class Profile;

namespace ardia {

class LinuxShellWebView;

struct LinuxSyncCaller {
  std::string key;
  bool private_window = false;
  bool utility = false;
};

using LinuxSyncNotifier = base::RepeatingCallback<bool(const std::string& caller, std::string_view event, base::Value payload)>;

void InitLinuxSync(LinuxSyncNotifier notifier);
void LinuxSyncCallerGone(const std::string& caller);
bool LinuxSyncInvokes(std::string_view method);
void AppendLinuxSyncCapabilities(base::ListValue& capabilities);
void LinuxSyncInvoke(const LinuxSyncCaller& caller, Profile* app_profile, LinuxShellWebView* shell,
                     const std::string& method, const base::ListValue& values,
                     base::OnceCallback<void(bool, base::Value)> done);

}

#endif
