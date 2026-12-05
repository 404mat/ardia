#include "ardia/win/input.h"

#include <cmath>
#include <map>
#include <optional>
#include <string>

#include "ardia/desktop/ac_desktop_input_hooks.h"
#include "ardia/win/api.h"
#include "ardia/win/host.h"
#include "ardia/win/tab_state.h"
#include "base/memory/weak_ptr.h"
#include "base/strings/string_number_conversions.h"
#include "base/time/time.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_view_host.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/web_contents.h"
#include "third_party/blink/public/common/input/web_gesture_event.h"
#include "third_party/blink/public/common/input/web_mouse_wheel_event.h"
#include "ui/events/event.h"

namespace ardia_win {
namespace {

using Wheel = blink::WebMouseWheelEvent;
constexpr double kPixelsPerLine = 100.0 / 3.0;
bool g_observer = false;
std::map<content::RenderWidgetHost*, base::WeakPtr<content::WebContents>> g_reserved;
std::map<content::WebContents*, uint64_t> g_documents;

content::RenderWidgetHost* Widget(content::WebContents* contents) {
  auto* frame = contents ? contents->GetPrimaryMainFrame() : nullptr;
  return frame && frame->IsRenderFrameLive() ? frame->GetRenderWidgetHost() : nullptr;
}

content::WebContents* Page(content::RenderWidgetHost* widget) {
  auto* view = widget ? content::RenderViewHost::From(widget) : nullptr;
  auto* contents = view ? content::WebContents::FromRenderViewHost(view) : nullptr;
  return contents && Widget(contents) == widget && Host::Get()->PageViewFor(contents) ? contents : nullptr;
}

std::string View(content::WebContents* contents) {
  return base::NumberToString(Host::Get()->PageViewFor(contents));
}

bool CurrentDocument(content::WebContents* contents) {
  auto* state = contents ? TabState::FromWebContents(contents) : nullptr;
  auto found = g_documents.find(contents);
  return state && found != g_documents.end() && found->second == state->document_generation();
}

void NoteDocument(content::WebContents* contents) {
  if (auto* state = TabState::FromWebContents(contents)) g_documents[contents] = state->document_generation();
}

bool Reserve(content::WebContents* contents) {
  auto* widget = Widget(contents);
  if (!g_observer || !EngineQuestionHandlerAvailable() || !widget || !content::ArdiaSetDesktopHistoryReserved(widget, true)) return false;
  g_reserved[widget] = contents->GetWeakPtr();
  return content::ArdiaDesktopHistoryReserved(widget);
}

const char* PhaseName(Wheel::Phase phase) {
  switch (phase) {
    case Wheel::kPhaseMayBegin: return "mayBegin";
    case Wheel::kPhaseBegan: return "began";
    case Wheel::kPhaseChanged: return "changed";
    case Wheel::kPhaseStationary: return "stationary";
    case Wheel::kPhaseEnded: return "ended";
    case Wheel::kPhaseCancelled: return "cancelled";
    default: return "none";
  }
}

std::optional<Wheel::Phase> Phase(const std::string* text) {
  if (!text) return std::nullopt;
  for (auto phase : {Wheel::kPhaseNone, Wheel::kPhaseMayBegin, Wheel::kPhaseBegan,
                     Wheel::kPhaseChanged, Wheel::kPhaseStationary, Wheel::kPhaseEnded,
                     Wheel::kPhaseCancelled}) {
    if (*text == PhaseName(phase)) return phase;
  }
  return std::nullopt;
}

Wheel::Phase DirectPhase(const Wheel& event) {
  if (event.has_synthetic_phase) return Wheel::kPhaseNone;
  if (event.phase == Wheel::kPhaseNone &&
      event.momentum_phase == Wheel::kPhaseBegan &&
      event.delta_units == ui::ScrollGranularity::kScrollByPrecisePixel) {
    return Wheel::kPhaseEnded;
  }
  return event.phase;
}

bool Intercept(content::RenderWidgetHost* widget, const Wheel& event) {
  auto* contents = Page(widget);
  if (!g_observer || !contents || event.delta_units == ui::ScrollGranularity::kScrollByPage) return false;
  NoteDocument(contents);
  const bool precise = event.delta_units == ui::ScrollGranularity::kScrollByPrecisePixel;
  const auto phase = DirectPhase(event);
  const bool began = phase == Wheel::kPhaseBegan || phase == Wheel::kPhaseMayBegin;
  const bool reserved = began ? Reserve(contents) : content::ArdiaDesktopHistoryReserved(widget);
  const auto point = event.PositionInWidget();
  if (point.x() < 0 || point.y() < 0) return false;
  auto wheel = base::DictValue().Set("x", point.x()).Set("y", point.y())
      .Set("dx", event.delta_x / (precise ? 1 : kPixelsPerLine))
      .Set("dy", event.delta_y / (precise ? 1 : kPixelsPerLine))
      .Set("precise", precise).Set("phase", PhaseName(phase))
      .Set("momentum", PhaseName(event.momentum_phase))
      .Set("time", event.TimeStamp().since_origin().InSecondsF());
  auto answer = AskEngineQuestion(base::DictValue().Set("question", "pageScrollInput")
      .Set("view", View(contents)).Set("takesSwipes", reserved).Set("wheel", std::move(wheel)));
  return answer && answer->FindBool("handled").value_or(false);
}

void ScrollAck(content::RenderWidgetHost* widget, const blink::WebInputEvent& event, bool consumed) {
  auto* contents = Page(widget);
  if (!g_observer || !contents || !CurrentDocument(contents)) return;
  using Type = blink::WebInputEvent::Type;
  const auto type = event.GetType();
  if (type != Type::kGestureScrollBegin && type != Type::kGestureScrollUpdate) return;
  const auto& gesture = static_cast<const blink::WebGestureEvent&>(event);
  if (gesture.SourceDevice() != blink::mojom::GestureDevice::kTouchpad) return;
  Emit("bridge", base::DictValue().Set("event", "scrollAck").Set("view", View(contents))
      .Set("ack", type == Type::kGestureScrollBegin ? 0 : 1).Set("consumed", consumed));
}

void Overscroll(content::RenderWidgetHost* widget, bool allowed) {
  auto* contents = Page(widget);
  if (!g_observer || !contents || !CurrentDocument(contents)) return;
  Emit("bridge", base::DictValue().Set("event", "overscroll").Set("view", View(contents))
      .Set("allowed", allowed));
}

base::Value Failed(std::string_view message) {
  return base::Value(Error(message));
}

}

void SetScrollObserver(bool enabled) {
  g_observer = enabled;
  content::g_ardia_desktop_page_wheel = enabled ? &Intercept : nullptr;
  content::g_ardia_desktop_page_scroll_ack = enabled ? &ScrollAck : nullptr;
  content::g_ardia_desktop_page_overscroll = enabled ? &Overscroll : nullptr;
  if (!enabled) {
    for (const auto& [widget, contents] : g_reserved) {
      if (contents && Widget(contents.get()) == widget) content::ArdiaSetDesktopHistoryReserved(widget, false);
    }
    g_reserved.clear();
    g_documents.clear();
  }
}

void ResetPageInput(content::WebContents* contents) {
  g_documents.erase(contents);
  for (auto it = g_reserved.begin(); it != g_reserved.end();) {
    if (!it->second || it->second.get() == contents) {
      if (it->second && Widget(contents) == it->first) content::ArdiaSetDesktopHistoryReserved(it->first, false);
      it = g_reserved.erase(it);
    } else {
      ++it;
    }
  }
}

base::Value PageViewQuery(content::WebContents* contents, std::string_view query) {
  if (!contents || !Host::Get()->PageViewFor(contents)) return Failed("the page view is unavailable");
  bool value;
  if (query == "isPageView") value = true;
  else if (query == "isEditingText") value = contents->IsFocusedElementEditable();
  else if (query == "takeSwipes") value = Reserve(contents);
  else if (query == "takesSwipes") value = g_observer && content::ArdiaDesktopHistoryReserved(Widget(contents));
  else return Failed("unsupported");
  return base::Value(base::DictValue().Set("value", value));
}

base::Value ForwardWheel(content::WebContents* contents, const base::DictValue& args) {
  auto* widget = Widget(contents);
  const auto* wheel = args.FindDict("wheel");
  if (!widget || !wheel || !Host::Get()->PageViewFor(contents)) return Failed("the page has no live wheel target");
  auto number = [&](const char* name) -> std::optional<double> {
    const auto* value = wheel->Find(name);
    if (!value || (!value->is_double() && !value->is_int())) return std::nullopt;
    const double result = value->GetDouble();
    return std::isfinite(result) ? std::optional<double>(result) : std::nullopt;
  };
  const auto x = number("x"), y = number("y"), dx = number("dx"), dy = number("dy"), time = number("time");
  const auto precise = wheel->FindBool("precise");
  const auto phase = Phase(wheel->FindString("phase")), momentum = Phase(wheel->FindString("momentum"));
  if (!x || !y || !dx || !dy || !time || !precise || !phase || !momentum ||
      *x < 0 || *y < 0 || *x > 100000 || *y > 100000 || std::abs(*dx) > 100000 ||
      std::abs(*dy) > 100000 || *time < 0 || *time > base::TimeDelta::Max().InSecondsF() / 2) {
    return Failed("invalid wheel event");
  }
  Wheel event(blink::WebInputEvent::Type::kMouseWheel, blink::WebInputEvent::kNoModifiers,
              base::TimeTicks() + base::Seconds(*time));
  event.SetPositionInWidget(*x, *y);
  event.delta_x = *dx * (*precise ? 1 : kPixelsPerLine);
  event.delta_y = *dy * (*precise ? 1 : kPixelsPerLine);
  if (*precise) {
    event.wheel_ticks_x = event.delta_x / ui::MouseWheelEvent::kWheelDelta;
    event.wheel_ticks_y = event.delta_y / ui::MouseWheelEvent::kWheelDelta;
  } else {
    UINT chars = 3, lines = 3;
    ::SystemParametersInfoW(SPI_GETWHEELSCROLLCHARS, 0, &chars, 0);
    ::SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &lines, 0);
    event.wheel_ticks_x = chars ? *dx / chars : 0;
    event.wheel_ticks_y = lines && lines != WHEEL_PAGESCROLL ? *dy / lines : 0;
  }
  event.delta_units = *precise ? ui::ScrollGranularity::kScrollByPrecisePixel : ui::ScrollGranularity::kScrollByPixel;
  event.phase = *phase;
  event.momentum_phase = *momentum;
  event.event_action = Wheel::GetPlatformSpecificDefaultEventAction(event);
  NoteDocument(contents);
  content::ArdiaForwardDesktopPageWheel(widget, event);
  return base::Value(base::DictValue().Set("forwarded", true));
}

}
