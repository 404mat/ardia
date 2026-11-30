#include "ardia/linux/ac_linux_oauth_callback.h"

#include <memory>
#include <optional>
#include <string>
#include <utility>

#include "ardia/core/ac_oauth_callback_policy.h"
#include "base/functional/bind.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/task/sequenced_task_runner.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/navigation_throttle.h"
#include "content/public/browser/navigation_throttle_registry.h"
#include "content/public/browser/web_contents.h"
#include "net/base/url_util.h"
#include "url/gurl.h"

namespace ardia {
namespace {

namespace policy = ardiacore::oauth_callback;

LinuxOAuthCallbackSink& Sink() {
  static base::NoDestructor<LinuxOAuthCallbackSink> sink;
  return *sink;
}

bool IsReservedCallback(const GURL& url) {
  return url.is_valid() && policy::Reserved(url.scheme(), url.host(), url.EffectiveIntPort(), url.path());
}

policy::Callback CallbackOf(const GURL& url) {
  policy::Callback callback;
  if (url.has_username() || url.has_password()) return callback;
  for (net::QueryIterator it(url); !it.IsAtEnd(); it.Advance()) callback.Add(it.GetKey(), it.GetUnescapedValue());
  return callback;
}

void Put(base::DictValue& fields, const char* key, const std::optional<std::string>& value) {
  if (value) fields.Set(key, *value);
}

void ReportCallback(base::WeakPtr<content::WebContents> contents, policy::Callback callback) {
  if (!contents || Sink().is_null()) return;
  base::DictValue fields;
  Put(fields, "code", callback.Get(policy::Field::kCode));
  Put(fields, "state", callback.Get(policy::Field::kState));
  Put(fields, "error", callback.Get(policy::Field::kError));
  Sink().Run(contents.get(), std::move(fields));
}

class OAuthCallbackThrottle : public content::NavigationThrottle {
 public:
  explicit OAuthCallbackThrottle(content::NavigationThrottleRegistry& registry)
      : content::NavigationThrottle(registry) {}

  ThrottleCheckResult WillStartRequest() override { return Check(); }
  ThrottleCheckResult WillRedirectRequest() override { return Check(); }
  const char* GetNameForLogging() override { return "ArdiaLinuxOAuthCallback"; }

 private:
  ThrottleCheckResult Check() {
    content::NavigationHandle* navigation = navigation_handle();
    if (!IsReservedCallback(navigation->GetURL())) return PROCEED;
    content::WebContents* contents = navigation->GetWebContents();
    if (contents && navigation->IsInPrimaryMainFrame()) {
      base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
          FROM_HERE, base::BindOnce(&ReportCallback, contents->GetWeakPtr(), CallbackOf(navigation->GetURL())));
    }
    return CANCEL_AND_IGNORE;
  }
};

}

void SetLinuxOAuthCallbackSink(LinuxOAuthCallbackSink sink) {
  Sink() = std::move(sink);
}

void AddLinuxOAuthCallbackThrottle(content::NavigationThrottleRegistry& registry) {
  registry.AddThrottle(std::make_unique<OAuthCallbackThrottle>(registry));
}

}
