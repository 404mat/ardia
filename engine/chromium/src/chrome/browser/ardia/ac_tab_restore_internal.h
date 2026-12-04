// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_TAB_RESTORE_INTERNAL_H_
#define CHROME_BROWSER_ARDIA_AC_TAB_RESTORE_INTERNAL_H_

#include <optional>
#include <string>
#include <vector>

#include "base/containers/span.h"
#include "components/sessions/core/serialized_navigation_entry.h"

namespace ardia {
namespace tab_restore_internal {

inline constexpr char kTabKey[] = "ac_tab";

struct SavedNavigations {
  int selected = 0;
  std::vector<sessions::SerializedNavigationEntry> entries;
};

std::optional<SavedNavigations> UnpackNavigations(const std::string& state);

std::string PackNavigations(
    int selected,
    base::span<const sessions::SerializedNavigationEntry> navigations);

}
}

#endif
