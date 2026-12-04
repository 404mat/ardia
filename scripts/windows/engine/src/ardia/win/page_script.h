#ifndef ARDIA_WIN_PAGE_SCRIPT_H_
#define ARDIA_WIN_PAGE_SCRIPT_H_

#include <string>

namespace content {
class WebContents;
}

namespace ardia_win {

bool PageScriptAdapterAvailable();
void StartPageScripts();
void StopPageScripts();
void AttachPageScript(content::WebContents* contents);
bool CallPageScript(content::WebContents* contents, const std::string& kind,
                    const std::string& json, const std::string& frame);

}

#endif
