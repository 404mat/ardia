#include "ardia/core/ac_oauth_callback.h"

#import <Foundation/Foundation.h>

#include <memory>
#include <string>
#include <utility>

#include "ardia/core/ac_browser.h"
#include "ardia/core/ac_oauth_callback_policy.h"
#import "ardia/core/ardiacore_internal.h"
#include "base/functional/bind.h"
#include "base/memory/weak_ptr.h"
#include "base/strings/sys_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/navigation_throttle.h"
#include "content/public/browser/navigation_throttle_registry.h"
#include "content/public/browser/web_contents.h"
#include "net/base/url_util.h"
#include "url/gurl.h"

namespace ardiacore {

namespace {

namespace policy = oauth_callback;

bool IsReservedCallback(const GURL& url) {
  return url.is_valid() && policy::Reserved(url.scheme(), url.host(), url.EffectiveIntPort(), url.path());
}

policy::Callback CallbackOf(const GURL& url) {
  policy::Callback callback;
  if (url.has_username() || url.has_password()) return callback;
  for (net::QueryIterator it(url); !it.IsAtEnd(); it.Advance()) {
    callback.Add(it.GetKey(), it.GetUnescapedValue());
  }
  return callback;
}

void Put(NSMutableDictionary<NSString*, NSString*>* fields, NSString* key, const std::optional<std::string>& value) {
  if (value) fields[key] = base::SysUTF8ToNSString(*value);
}

void ReportCallback(base::WeakPtr<content::WebContents> contents, policy::Callback callback) {
  if (!contents) return;
  ArdiaCoreTab* tab = TabBridge::GetOrCreate(contents.get())->tab();
  id<ArdiaCoreTabDelegate> delegate = tab.delegate;
  if (![delegate respondsToSelector:@selector(tab:didInterceptOAuthCallback:)]) return;
  NSMutableDictionary<NSString*, NSString*>* fields = [NSMutableDictionary dictionary];
  Put(fields, @"code", callback.Get(policy::Field::kCode));
  Put(fields, @"state", callback.Get(policy::Field::kState));
  Put(fields, @"error", callback.Get(policy::Field::kError));
  [delegate tab:tab didInterceptOAuthCallback:fields];
}

class OAuthCallbackThrottle : public content::NavigationThrottle {
 public:
  explicit OAuthCallbackThrottle(content::NavigationThrottleRegistry& registry)
      : content::NavigationThrottle(registry) {}

  ThrottleCheckResult WillStartRequest() override { return Check(); }
  ThrottleCheckResult WillRedirectRequest() override { return Check(); }
  const char* GetNameForLogging() override { return "ACOAuthCallbackThrottle"; }

 private:
  ThrottleCheckResult Check() {
    content::NavigationHandle* navigation = navigation_handle();
    if (!IsReservedCallback(navigation->GetURL())) {
      return PROCEED;
    }
    content::WebContents* contents = navigation->GetWebContents();
    if (contents && navigation->IsInPrimaryMainFrame()) {
      base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
          FROM_HERE, base::BindOnce(&ReportCallback, contents->GetWeakPtr(), CallbackOf(navigation->GetURL())));
    }
    return CANCEL_AND_IGNORE;
  }
};

}

void AddOAuthCallbackThrottle(content::NavigationThrottleRegistry& registry) {
  registry.AddThrottle(std::make_unique<OAuthCallbackThrottle>(registry));
}

}
