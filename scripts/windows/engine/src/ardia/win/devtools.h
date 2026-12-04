#ifndef ARDIA_WIN_DEVTOOLS_H_
#define ARDIA_WIN_DEVTOOLS_H_

#include <windows.h>

namespace content {
class WebContents;
}

namespace ardia_win {

void StartDevToolsHosting();
void StopDevToolsHosting();
HWND DockedDevToolsView(content::WebContents* inspected);
void ReleaseDevToolsView(content::WebContents* inspected);
void ReleaseDevToolsForParent(HWND parent);

}

#endif
