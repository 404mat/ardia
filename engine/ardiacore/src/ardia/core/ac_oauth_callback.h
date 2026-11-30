#ifndef ARDIA_CORE_AC_OAUTH_CALLBACK_H_
#define ARDIA_CORE_AC_OAUTH_CALLBACK_H_

namespace content {
class NavigationThrottleRegistry;
}

namespace ardiacore {

void AddOAuthCallbackThrottle(content::NavigationThrottleRegistry& registry);

}

#endif
