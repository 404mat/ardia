#ifndef ARDIA_DESKTOP_AC_DESKTOP_INPUT_HOOKS_H_
#define ARDIA_DESKTOP_AC_DESKTOP_INPUT_HOOKS_H_

#include "content/common/content_export.h"

namespace blink {
class WebInputEvent;
class WebMouseWheelEvent;
}

namespace content {
class RenderWidgetHost;

CONTENT_EXPORT extern bool (*g_ardia_desktop_page_wheel)(RenderWidgetHost*, const blink::WebMouseWheelEvent&);
CONTENT_EXPORT extern void (*g_ardia_desktop_page_scroll_ack)(RenderWidgetHost*, const blink::WebInputEvent&, bool);
CONTENT_EXPORT extern void (*g_ardia_desktop_page_overscroll)(RenderWidgetHost*, bool);
CONTENT_EXPORT void ArdiaForwardDesktopPageWheel(RenderWidgetHost* host, const blink::WebMouseWheelEvent& event);
CONTENT_EXPORT bool ArdiaSetDesktopHistoryReserved(RenderWidgetHost* host, bool reserved);
CONTENT_EXPORT bool ArdiaDesktopHistoryReserved(RenderWidgetHost* host);

}

#endif
