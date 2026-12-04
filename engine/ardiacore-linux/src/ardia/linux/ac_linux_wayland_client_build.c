#include "wayland-util.h"
#include "wayland-version.h"

WL_EXPORT const char* ArdiaWaylandClientBuild(void);

WL_EXPORT const char* ArdiaWaylandClientBuild(void) {
  return WAYLAND_VERSION;
}
