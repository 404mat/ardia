#ifndef ARDIA_DESKTOP_AC_DESKTOP_PAGE_SCRIPT_H_
#define ARDIA_DESKTOP_AC_DESKTOP_PAGE_SCRIPT_H_

#include <string>

namespace content {
class RenderProcessHost;
}

namespace ardia::desktop_page {

void SetPageScript(const std::string& script);
void SendPageScript(content::RenderProcessHost* host);

}

#endif
