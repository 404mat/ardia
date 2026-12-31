#include <algorithm>
#include <cassert>
#include <map>
#include <optional>
#include <vector>

namespace extension_misc { constexpr int kCurrentWindowId = -2; }
namespace content { struct WebContents { int tab; }; }
struct BrowserWindowInterface { int tab; };
struct WindowController { int tab; };
struct BrowserExtensionWindowController {
  static WindowController* From(BrowserWindowInterface* browser) {
    static std::map<int, WindowController> made;
    WindowController& controller = made[browser->tab];
    controller.tab = browser->tab;
    return &controller;
  }
};
namespace tabs {
struct TabInterface {
  BrowserWindowInterface browser;
  static TabInterface* MaybeGetFromContents(content::WebContents* contents) {
    static std::map<int, TabInterface> made;
    TabInterface& tab = made[contents->tab];
    tab.browser.tab = contents->tab;
    return &tab;
  }
  BrowserWindowInterface* GetBrowserWindowInterface() { return &browser; }
};
}
namespace policy { constexpr int kNoTab = -1; }
struct Profile { Profile* get() const { return const_cast<Profile*>(this); } };
struct ExtensionFunction { std::optional<int> current; };

Profile regular;
Profile private_one;

struct Contents {
  explicit operator bool() const { return true; }
  content::WebContents* get() const { return const_cast<content::WebContents*>(&page); }
  content::WebContents page;
};
struct WindowRecord {
  WindowRecord(int window, const Profile& owner, std::vector<int> listed)
      : id(window), profile(owner), tabs(std::move(listed)), app_window(window) {}
  int id;
  const Profile& profile;
  std::vector<int> tabs;
  int app_window;
  int active = policy::kNoTab;
};
struct Model {
  const WindowRecord* Find(int id) const {
    for (const WindowRecord& window : windows) {
      if (window.id == id) return &window;
    }
    return nullptr;
  }
  std::vector<WindowRecord> windows{{1, regular, {10, 11}}, {2, regular, {}}, {3, regular, {30}}, {8, private_one, {}}, {9, private_one, {90}}};
  std::map<int, Contents> contents{{10, {{10}}}, {11, {{11}}}, {30, {{30}}}, {90, {{90}}}};
};
struct Registry {
  const Model& Current() { return model; }
  size_t FocusRank(int app_window) const {
    return static_cast<size_t>(std::find(focus_order.begin(), focus_order.end(), app_window) - focus_order.begin());
  }
  Model model;
  std::vector<int> focus_order;
};
Registry& TheRegistry() { static Registry registry; return registry; }
bool Active() { return true; }
bool VisibleTo(ExtensionFunction*, const Profile* profile) { return profile == &regular; }
std::optional<int> CurrentWindowId(ExtensionFunction* function) { return function->current; }
std::optional<int> WindowOfTab(int tab) {
  for (const WindowRecord& window : TheRegistry().Current().windows) {
    for (int listed : window.tabs) {
      if (listed == tab) return window.id;
    }
  }
  return std::nullopt;
}

@@CHECKS@@

int main() {
  constexpr int kCurrent = extension_misc::kCurrentWindowId;
  ExtensionFunction in_full{1}, in_empty{2}, nowhere{std::nullopt};

  assert(SeenWindowId(&in_full, kCurrent) == 1 && SeenWindowId(&in_empty, kCurrent) == 2);
  assert(!SeenWindowId(&nowhere, kCurrent) && !SeenWindowId(&in_full, 9) && !SeenWindowId(&in_full, 404));
  assert(HasNoWebTab(&in_full, 2) && HasNoWebTab(&in_empty, kCurrent));
  for (int window : {kCurrent, 1, 3, 9, 404}) assert(!HasNoWebTab(&in_full, window));
  assert(!HasNoWebTab(&nowhere, kCurrent));
  assert(SeenWindowOfTab(&in_full, 30) == 3);
  assert(!SeenWindowOfTab(&in_full, 90) && !SeenWindowOfTab(&in_full, 404));

  Registry& registry = TheRegistry();
  assert(AnchorOf(1)->tab == 10 && AnchorOf(3)->tab == 30);
  registry.focus_order = {9, 2, 3, 1};
  assert(AnchorOf(2)->tab == 30 && AnchorOf(8)->tab == 90);
  registry.focus_order = {2, 1, 9};
  assert(AnchorOf(2)->tab == 10);
  registry.model.windows.pop_back();
  assert(!AnchorOf(8) && !AnchorOf(404));
}
