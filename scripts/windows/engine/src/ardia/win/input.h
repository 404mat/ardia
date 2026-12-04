#ifndef ARDIA_WIN_INPUT_H_
#define ARDIA_WIN_INPUT_H_

#include <string_view>

#include "base/values.h"

namespace content {
class WebContents;
}

namespace ardia_win {

void SetScrollObserver(bool enabled);
void ResetPageInput(content::WebContents* contents);
base::Value ForwardWheel(content::WebContents* contents, const base::DictValue& args);
base::Value PageViewQuery(content::WebContents* contents, std::string_view query);

}

#endif
