#ifndef ARDIA_DESKTOP_AC_DESKTOP_RENDERER_PAGE_CONFIG_H_
#define ARDIA_DESKTOP_AC_DESKTOP_RENDERER_PAGE_CONFIG_H_

#include <optional>
#include <string_view>

namespace ardia::desktop_page {

void InstallRendererConfig();
std::optional<std::string_view> ConfiguredPageScript();

}

#endif
