#ifndef ARDIA_WIN_WEBUI_WEBUI_VIEWPORT_POLICY_H_
#define ARDIA_WIN_WEBUI_WEBUI_VIEWPORT_POLICY_H_

#include <algorithm>
#include <array>
#include <optional>
#include <string_view>

#include "ardia/desktop/ac_desktop_window_corners.h"
#include "ardia/win/webui/webui_window_policy.h"

namespace ardia_win::webui_viewport {

namespace window_corners = ardia::desktop_window_corners;

inline constexpr std::string_view kViewportClipCapability = "tab.viewportClip";

struct GivenBox {
  bool present = false;
  std::optional<window_corners::BoxF> box;
};

struct GivenRadii {
  bool present = false;
  std::optional<std::array<double, 4>> radii;
};

enum class Refusal { kNone, kRect, kContentRect, kRadii };

struct Placement {
  window_corners::Box pane;
  window_corners::Box content;
  std::optional<window_corners::Corners> radii;

  bool ClipsContent() const { return content != pane; }
};

struct Decision {
  Refusal refusal = Refusal::kNone;
  std::optional<Placement> placement;
};

inline std::string_view RefusalMessage(Refusal refusal) {
  switch (refusal) {
    case Refusal::kRect:
      return "Viewport coordinates must be finite and nonnegative in size";
    case Refusal::kContentRect:
      return "Viewport contentRect must be a finite, nonnegative rectangle "
             "beside a viewport rect";
    case Refusal::kRadii:
      return "Viewport radii must be four finite, nonnegative corners";
    case Refusal::kNone:
      return "";
  }
  return "";
}

inline bool BoundedBox(const window_corners::BoxF& box) {
  return webui_window::ValidRect(box.x, box.y, box.width, box.height);
}

inline Decision DecideViewport(const GivenBox& rect,
                               const GivenBox& content,
                               const GivenRadii& radii,
                               std::optional<window_corners::Box> prior_content,
                               int host_width,
                               int host_height) {
  if (rect.present && (!rect.box || !BoundedBox(*rect.box))) {
    return {.refusal = Refusal::kRect};
  }
  std::optional<window_corners::Corners> corners;
  if (radii.present) {
    if (radii.radii) {
      const std::array<double, 4>& given = *radii.radii;
      corners = window_corners::PageRadiiInDip(given[0], given[1], given[2],
                                               given[3], 1.0);
    }
    if (!corners) {
      return {.refusal = Refusal::kRadii};
    }
  }
  if (content.present &&
      (!rect.present || !content.box || !BoundedBox(*content.box))) {
    return {.refusal = Refusal::kContentRect};
  }
  if (!rect.present) {
    return {};
  }
  const window_corners::BoxF& visible = *rect.box;
  const double width = std::max(0, host_width);
  const double height = std::max(0, host_height);
  const double left = std::clamp(visible.x, 0.0, width);
  const double top = std::clamp(visible.y, 0.0, height);
  const double right = std::clamp(visible.x + visible.width, left, width);
  const double bottom = std::clamp(visible.y + visible.height, top, height);
  const window_corners::Box pane =
      window_corners::EnclosingBox(left, top, right, bottom);
  if (pane.width == 0 || pane.height == 0) {
    return {.placement = Placement{
                .pane = pane, .content = pane, .radii = corners}};
  }
  const window_corners::BoxF shown{
      .x = left, .y = top, .width = right - left, .height = bottom - top};
  const std::optional<window_corners::Box> fitted =
      window_corners::ContentBoxInDip(content.present ? *content.box : visible,
                                      shown, 1.0, pane, prior_content);
  if (!fitted || fitted->width > window_corners::kMaxViewportExtent ||
      fitted->height > window_corners::kMaxViewportExtent) {
    return {.refusal = content.present ? Refusal::kContentRect : Refusal::kRect};
  }
  return {.placement = Placement{
              .pane = pane, .content = *fitted, .radii = corners}};
}

}

#endif
