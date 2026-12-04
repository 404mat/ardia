#ifndef ARDIA_WIN_EXTENSION_VIEWS_H_
#define ARDIA_WIN_EXTENSION_VIEWS_H_

#include <windows.h>

#include <string>
#include <vector>

#include "base/memory/weak_ptr.h"

class Browser;
class Profile;
class GURL;
namespace content {
class WebContents;
}

namespace ardia_win {

void StartExtensionViews();
void StopExtensionViews();
content::WebContents* OpenExtensionView(Browser* browser, HWND parent, const std::string& key,
                                        const GURL& url, bool popup);
void StartExtensionView(content::WebContents* contents);
bool FocusExtensionView(content::WebContents* contents);
bool IsExtensionView(content::WebContents* contents);
HWND ExtensionViewWindow(content::WebContents* contents);
HWND ExtensionViewParent(content::WebContents* contents);
bool CloseExtensionView(content::WebContents* contents);
void CloseExtensionViewsForParent(HWND parent);
void CloseExtensionViewsForBrowser(Browser* browser);
std::vector<base::WeakPtr<content::WebContents>> ExtensionProfileViews(Profile* original);

}

#endif
