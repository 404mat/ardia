#ifndef ARDIA_WIN_AUTOPLAY_H_
#define ARDIA_WIN_AUTOPLAY_H_

#include <string>

#include "base/functional/callback.h"
#include "base/values.h"

class GURL;

namespace content {
class WebContents;
class BrowserContext;
}

namespace ardia_win {

void InstallAutoplayPolicy();
void WatchAutoplay(content::WebContents* contents, base::RepeatingClosure changed = {});
bool AutoplayBlocked(const GURL& url, content::BrowserContext* context);
bool SetBlockAutoplay(bool enabled);
base::DictValue SetBlockAutoplayEverywhere(const base::DictValue& args);
void RunMediaCommand(content::WebContents* contents, const std::string& script);

}

#endif
