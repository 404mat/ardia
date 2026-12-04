#include "ardia/linux/ac_linux_wayland_host.h"

#include <string_view>

#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "ui/aura/window.h"
#include "ui/aura/window_tree_host_platform.h"
#include "ui/base/base_window.h"
#include "ui/ozone/platform_selection.h"
#include "ui/platform_window/extensions/wayland_extension.h"
#include "ui/views/widget/widget.h"

namespace ardiacore::linux_app {

ui::WaylandToplevelExtension* WaylandPageExtension(BrowserWindowInterface* browser) {
  const char* platform_name = ui::GetOzonePlatformName();
  if (!platform_name || std::string_view(platform_name) != "wayland" || !browser) {
    return nullptr;
  }
  ui::BaseWindow* window = browser->GetWindow();
  aura::Window* native = window ? window->GetNativeWindow() : nullptr;
  auto* host = native ? static_cast<aura::WindowTreeHostPlatform*>(native->GetHost()) : nullptr;
  const ui::PlatformWindow* platform = host ? host->platform_window() : nullptr;
  return platform ? ui::GetWaylandToplevelExtension(*platform) : nullptr;
}

uint64_t WaylandPageOf(BrowserWindowInterface* browser) {
  if (!WaylandPageExtension(browser)) {
    return 0;
  }
  return static_cast<uint64_t>(browser->GetWindow()->GetNativeWindow()->GetHost()->GetAcceleratedWidget());
}

bool ClaimWaylandPage(BrowserWindowInterface* browser) {
  auto* extension = WaylandPageExtension(browser);
  return extension && extension->ClaimEmbeddedPage();
}

bool PlaceWaylandPage(BrowserWindowInterface* browser, uint64_t parent,
                      const gfx::Rect& bounds, float scale,
                      BrowserWindowInterface* above) {
  auto* extension = WaylandPageExtension(browser);
  auto* sibling = WaylandPageExtension(above);
  void* sibling_surface = sibling ? sibling->EmbeddedPageSurface() : nullptr;
  ui::BaseWindow* window = browser ? browser->GetWindow() : nullptr;
  auto* widget = window ? views::Widget::GetWidgetForNativeWindow(window->GetNativeWindow()) : nullptr;
  if (!extension || !widget) {
    return false;
  }
  auto alive = widget->GetWeakPtr();
  ui::BaseWindow* sibling_window = above ? above->GetWindow() : nullptr;
  auto* sibling_widget = sibling_window ? views::Widget::GetWidgetForNativeWindow(sibling_window->GetNativeWindow()) : nullptr;
  base::WeakPtr<views::Widget> sibling_alive = sibling_widget ? sibling_widget->GetWeakPtr() : nullptr;
  window->ShowInactive();
  return alive && (!above || sibling_alive) && extension->PlaceEmbeddedPage(
      reinterpret_cast<void*>(static_cast<uintptr_t>(parent)), bounds,
      scale, sibling_surface);
}

void HideWaylandPage(BrowserWindowInterface* browser) {
  if (auto* extension = WaylandPageExtension(browser)) {
    extension->HideEmbeddedPage();
  }
}

}
