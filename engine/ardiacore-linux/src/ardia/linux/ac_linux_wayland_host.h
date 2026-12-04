#ifndef ARDIA_LINUX_AC_LINUX_WAYLAND_HOST_H_
#define ARDIA_LINUX_AC_LINUX_WAYLAND_HOST_H_

#include <cstdint>

#include "ui/gfx/geometry/rect.h"

class BrowserWindowInterface;

namespace ui {
class WaylandToplevelExtension;
}

namespace ardiacore::linux_app {

uint64_t WaylandPageOf(BrowserWindowInterface* browser);
ui::WaylandToplevelExtension* WaylandPageExtension(BrowserWindowInterface* browser);
bool ClaimWaylandPage(BrowserWindowInterface* browser);
bool PlaceWaylandPage(BrowserWindowInterface* browser, uint64_t parent,
                      const gfx::Rect& bounds, float scale,
                      BrowserWindowInterface* above);
void HideWaylandPage(BrowserWindowInterface* browser);

}

#endif
