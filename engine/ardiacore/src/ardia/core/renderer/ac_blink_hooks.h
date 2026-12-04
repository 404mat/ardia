#ifndef ARDIA_CORE_RENDERER_AC_BLINK_HOOKS_H_
#define ARDIA_CORE_RENDERER_AC_BLINK_HOOKS_H_

#include "third_party/blink/public/platform/web_common.h"
#include "third_party/blink/public/web/web_document.h"
#include "third_party/blink/public/web/web_node.h"
#include "v8/include/v8-forward.h"
#include "v8/include/v8-isolate.h"
#include "v8/include/v8-local-handle.h"

namespace blink {
BLINK_EXPORT bool ArdiaAllowsPageWindowDrag(const WebNode& hit,
                                            v8::Isolate* isolate,
                                            int app_script_id,
                                            double x,
                                            double y);
BLINK_EXPORT void ArdiaGrantPictureInPictureRequest(
    const WebDocument& document);
BLINK_EXPORT void ArdiaRevokePictureInPictureRequest(
    const WebDocument& document);
BLINK_EXPORT int ArdiaPictureInPictureWindowPlayer(v8::Isolate* isolate,
                                                   v8::Local<v8::Value> window);
}

#endif
