#include "ardia/linux/ac_linux_page_prompts_internal.h"

#include <utility>

#include "ardia/win/api.h"
#include "ardia/win/host.h"
#include "ardia/win/tab_state.h"
#include "base/strings/string_number_conversions.h"
#include "content/public/browser/web_contents.h"

namespace ardiacore::linux_page_prompts {

LinuxPromptTab TabFor(content::WebContents* contents) {
  auto* state = contents ? ardia_win::TabState::FromWebContents(contents) : nullptr;
  HWND parent = contents ? ardia_win::Host::Get()->ParentFor(contents) : nullptr;
  if (!state || state->key().empty() || !ardia_win::EngineWindowAttached(parent)) {
    return {};
  }
  return {1, state->key(), ardia_win::Host::Get()->Shows(state->key()) ? 1 : 0};
}

bool PageEvent(content::WebContents* contents, std::string_view name,
               base::Value data) {
  const auto tab = TabFor(contents);
  if (tab.key.empty()) {
    return false;
  }
  HWND parent = ardia_win::Host::Get()->ParentFor(contents);
  ardia_win::Emit("bridge", base::DictValue()
      .Set("event", name).Set("key", tab.key)
      .Set("windowHandle", base::NumberToString(static_cast<uint64_t>(reinterpret_cast<uintptr_t>(parent))))
      .Set("prompt", std::move(data)));
  return true;
}

}
