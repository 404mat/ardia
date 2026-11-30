#ifndef ARDIA_LINUX_AC_LINUX_OAUTH_CALLBACK_H_
#define ARDIA_LINUX_AC_LINUX_OAUTH_CALLBACK_H_

#include "base/functional/callback.h"
#include "base/values.h"

namespace content {
class NavigationThrottleRegistry;
class WebContents;
}

namespace ardia {

using LinuxOAuthCallbackSink = base::RepeatingCallback<void(content::WebContents*, base::DictValue)>;

void SetLinuxOAuthCallbackSink(LinuxOAuthCallbackSink sink);
void AddLinuxOAuthCallbackThrottle(content::NavigationThrottleRegistry& registry);

}

#endif
