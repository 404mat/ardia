#include "ardia/win/webui/webui_viewport_policy.h"

#include <array>
#include <cassert>
#include <cmath>
#include <cstdlib>
#include <fstream>
#include <iostream>
#include <limits>
#include <optional>
#include <set>
#include <string>
#include <vector>

namespace {

using namespace ardia_win::webui_viewport;
using ardia::desktop_window_corners::Box;
using ardia::desktop_window_corners::BoxF;

constexpr double kNan = std::numeric_limits<double>::quiet_NaN();
constexpr int kHostWidth = 1216;
constexpr int kHostHeight = 746;

GivenBox Given(double x, double y, double width, double height) {
  return {.present = true, .box = BoxF{.x = x, .y = y, .width = width, .height = height}};
}

GivenRadii GivenCorners(double upper_left, double upper_right, double lower_right, double lower_left) {
  return {.present = true, .radii = std::array<double, 4>{upper_left, upper_right, lower_right, lower_left}};
}

void TestCapabilityName() {
  assert(kViewportClipCapability == "tab.viewportClip");
}

void TestNoRectHides() {
  const Decision decision = DecideViewport({}, {}, {}, std::nullopt, kHostWidth, kHostHeight);
  assert(decision.refusal == Refusal::kNone);
  assert(!decision.placement);
}

void TestPlainRectKeepsThePageAtItsPane() {
  const Decision decision = DecideViewport(Given(8.25, 48.5, 1199.5, 690.25), {}, {}, std::nullopt, kHostWidth, kHostHeight);
  assert(decision.refusal == Refusal::kNone && decision.placement);
  assert((decision.placement->pane == Box{.x = 8, .y = 48, .width = 1200, .height = 691}));
  assert(decision.placement->content == decision.placement->pane);
  assert(!decision.placement->ClipsContent());
  assert(!decision.placement->radii);
}

void TestContentInsideTheRectIsNotClipped() {
  const Decision decision =
      DecideViewport(Given(8, 48, 1200, 690), Given(8, 48, 1200, 690), {}, std::nullopt, kHostWidth, kHostHeight);
  assert(decision.placement && !decision.placement->ClipsContent());
}

void TestASlideKeepsOnePageSize() {
  std::set<int> heights;
  std::set<int> widths;
  std::optional<Box> prior;
  int clipped_frames = 0;
  for (int frame = 0; frame <= 30; ++frame) {
    const double offset = frame * 0.71;
    const double top = 48 + offset;
    const GivenBox content = Given(8, top, 1200, 711);
    const GivenBox rect = Given(8, top, 1200, 738 - top);
    const Decision decision = DecideViewport(rect, content, {}, prior, kHostWidth, kHostHeight);
    assert(decision.refusal == Refusal::kNone && decision.placement);
    const Placement& placement = *decision.placement;
    assert(placement.content.y <= placement.pane.y);
    assert(placement.content.y + placement.content.height >= placement.pane.y + placement.pane.height);
    clipped_frames += placement.ClipsContent() ? 1 : 0;
    heights.insert(placement.content.height);
    widths.insert(placement.content.width);
    prior = placement.content;
  }
  assert(clipped_frames == 31);
  assert(heights.size() == 1 && *heights.begin() == 711);
  assert(widths.size() == 1 && *widths.begin() == 1200);

  std::set<int> unclipped_heights;
  for (int frame = 0; frame <= 30; ++frame) {
    const double top = 48 + frame * 0.71;
    const Decision decision = DecideViewport(Given(8, top, 1200, 738 - top), {}, {}, std::nullopt, kHostWidth, kHostHeight);
    unclipped_heights.insert(decision.placement->content.height);
  }
  assert(unclipped_heights.size() > 10);
}

void TestATopOverflowStartsAboveThePane() {
  const Decision decision =
      DecideViewport(Given(8, 48, 1200, 690), Given(8, 27.5, 1200, 711), {}, std::nullopt, kHostWidth, kHostHeight);
  assert(decision.placement && decision.placement->ClipsContent());
  assert(decision.placement->content.y == 27);
  assert(decision.placement->content.height == 711);
  assert(decision.placement->pane.y == 48);
}

void TestThePaneStaysInsideTheWindow() {
  const Decision decision =
      DecideViewport(Given(-20, 700, 2000, 200), {}, {}, std::nullopt, kHostWidth, kHostHeight);
  assert(decision.placement);
  assert((decision.placement->pane == Box{.x = 0, .y = 700, .width = kHostWidth, .height = 46}));
  const Decision outside = DecideViewport(Given(5000, 5000, 10, 10), {}, {}, std::nullopt, kHostWidth, kHostHeight);
  assert(outside.placement && outside.placement->pane.width == 0 && outside.placement->pane.height == 0);
  const Decision unsized = DecideViewport(Given(8, 48, 1200, 690), {}, {}, std::nullopt, 0, 0);
  assert(unsized.placement && unsized.placement->pane.width == 0);
}

void TestAPagePartlyOutsideTheWindowKeepsItsSize() {
  const Decision edge = DecideViewport(Given(-10, 20, 120, 80), Given(-10, 0, 120, 100), {}, std::nullopt, 100, 200);
  assert(edge.placement && edge.placement->ClipsContent());
  assert((edge.placement->pane == Box{.x = 0, .y = 20, .width = 100, .height = 80}));
  assert((edge.placement->content == Box{.x = -10, .y = 0, .width = 120, .height = 100}));
  const Decision plain = DecideViewport(Given(-30, 20, 120, 80), {}, {}, std::nullopt, 100, 200);
  assert(plain.placement && plain.placement->pane.width == 90);
  assert((plain.placement->content == Box{.x = -30, .y = 20, .width = 120, .height = 80}));
  std::optional<Box> prior;
  int changes = 0;
  for (int frame = 0; frame <= 20; ++frame) {
    const double x = -frame * 3.3;
    const Decision sliding = DecideViewport(Given(x, 20, 120, 80), {}, {}, prior, 100, 200);
    assert(sliding.placement);
    const int width = sliding.placement->content.width;
    assert(width == 120 || width == 121);
    changes += prior && prior->width != width ? 1 : 0;
    prior = sliding.placement->content;
  }
  assert(changes <= 1);
}

void TestARectOutsideTheWindowHides() {
  for (const GivenBox& rect : {Given(40000, 20, 120, 80), Given(-32000, 20, 10, 80), Given(20, 900, 120, 80)}) {
    const Decision plain = DecideViewport(rect, {}, {}, std::nullopt, kHostWidth, kHostHeight);
    assert(plain.refusal == Refusal::kNone && plain.placement);
    assert(plain.placement->pane.width == 0 || plain.placement->pane.height == 0);
    assert(plain.placement->content == plain.placement->pane);
    const Decision clipped =
        DecideViewport(rect, Given(rect.box->x, 0, rect.box->width, 100), {}, std::nullopt, kHostWidth, kHostHeight);
    assert(clipped.refusal == Refusal::kNone && clipped.placement);
    assert(clipped.placement->content == clipped.placement->pane);
  }
}

void TestAFarDisplacedContentRectIsRefused() {
  const Decision far =
      DecideViewport(Given(8, 48, 1200, 690), Given(-32000, 48, 100, 690), {}, std::nullopt, kHostWidth, kHostHeight);
  assert(far.refusal == Refusal::kContentRect && !far.placement);
  const Decision near =
      DecideViewport(Given(8, 48, 1200, 690), Given(-400, 48, 1608, 690), {}, std::nullopt, kHostWidth, kHostHeight);
  assert(near.placement && near.placement->content.x == -400 && near.placement->content.width == 1608);
}

void TestRadii() {
  const Decision decision = DecideViewport(Given(0, 0, 100, 100), {}, GivenCorners(12, 12, 0, 9999), std::nullopt, kHostWidth, kHostHeight);
  assert(decision.placement && decision.placement->radii);
  assert(decision.placement->radii->upper_left == 12);
  assert(decision.placement->radii->lower_right == 0);
  assert(decision.placement->radii->lower_left == 4096);
  const Decision hidden = DecideViewport({}, {}, GivenCorners(12, 12, 12, 12), std::nullopt, kHostWidth, kHostHeight);
  assert(hidden.refusal == Refusal::kNone && !hidden.placement);
}

void TestRefusals() {
  assert(DecideViewport({.present = true}, {}, {}, std::nullopt, kHostWidth, kHostHeight).refusal == Refusal::kRect);
  assert(DecideViewport(Given(kNan, 0, 10, 10), {}, {}, std::nullopt, kHostWidth, kHostHeight).refusal == Refusal::kRect);
  assert(DecideViewport(Given(0, 0, -1, 10), {}, {}, std::nullopt, kHostWidth, kHostHeight).refusal == Refusal::kRect);
  assert(DecideViewport(Given(0, 0, 2e6, 10), {}, {}, std::nullopt, kHostWidth, kHostHeight).refusal == Refusal::kRect);
  assert(DecideViewport({}, Given(0, 0, 10, 10), {}, std::nullopt, kHostWidth, kHostHeight).refusal == Refusal::kContentRect);
  assert(DecideViewport(Given(0, 0, 10, 10), {.present = true}, {}, std::nullopt, kHostWidth, kHostHeight).refusal == Refusal::kContentRect);
  assert(DecideViewport(Given(0, 0, 10, 10), Given(0, kNan, 10, 10), {}, std::nullopt, kHostWidth, kHostHeight).refusal ==
         Refusal::kContentRect);
  assert(DecideViewport(Given(0, 0, 10, 10), Given(0, 0, 10, -5), {}, std::nullopt, kHostWidth, kHostHeight).refusal ==
         Refusal::kContentRect);
  assert(DecideViewport(Given(0, 0, 10, 10), Given(0, 0, 10, 40000), {}, std::nullopt, kHostWidth, kHostHeight).refusal ==
         Refusal::kContentRect);
  assert(DecideViewport(Given(0, 0, 10, 10), Given(-2e6, 0, 10, 10), {}, std::nullopt, kHostWidth, kHostHeight).refusal ==
         Refusal::kContentRect);
  assert(DecideViewport(Given(0, 0, 10, 10), {}, {.present = true}, std::nullopt, kHostWidth, kHostHeight).refusal == Refusal::kRadii);
  assert(DecideViewport(Given(0, 0, 10, 10), {}, GivenCorners(1, -1, 1, 1), std::nullopt, kHostWidth, kHostHeight).refusal ==
         Refusal::kRadii);
  assert(DecideViewport(Given(0, 0, 10, 10), {}, GivenCorners(1, 1, kNan, 1), std::nullopt, kHostWidth, kHostHeight).refusal ==
         Refusal::kRadii);
  for (Refusal refusal : {Refusal::kRect, Refusal::kContentRect, Refusal::kRadii}) {
    assert(!RefusalMessage(refusal).empty());
  }
  assert(RefusalMessage(Refusal::kNone).empty());
}

void CheckPlacement(const Placement& placement) {
  const Box& pane = placement.pane;
  const Box& content = placement.content;
  assert(pane.width >= 0 && pane.height >= 0);
  assert(content.width >= 0 && content.height >= 0);
  assert(content.x <= pane.x && content.y <= pane.y);
  assert(static_cast<long long>(content.x) + content.width >= static_cast<long long>(pane.x) + pane.width);
  assert(static_cast<long long>(content.y) + content.height >= static_cast<long long>(pane.y) + pane.height);
  assert(pane.x >= 0 && pane.y >= 0 && pane.x + pane.width <= kHostWidth && pane.y + pane.height <= kHostHeight);
  assert(content.width <= 32768 && content.height <= 32768);
  if (placement.radii) {
    for (float radius : {placement.radii->upper_left, placement.radii->upper_right, placement.radii->lower_right,
                         placement.radii->lower_left}) {
      assert(std::isfinite(radius) && radius >= 0 && radius <= 4096);
    }
  }
}

int RunHostileCorpus(const char* path) {
  std::ifstream in(path);
  std::string line;
  size_t values = 0;
  size_t requests = 0;
  size_t refused = 0;
  size_t placed = 0;
  const std::array<double, 4> rect_base{8, 48, 1200, 690};
  const std::array<double, 4> content_base{8, 48, 1200, 711};
  const std::array<double, 4> radii_base{12, 12, 12, 12};
  {
    const Decision control =
        DecideViewport(Given(8, 48, 1200, 690), Given(8, 48, 1200, 711), GivenCorners(12, 12, 12, 12), std::nullopt, kHostWidth, kHostHeight);
    assert(control.refusal == Refusal::kNone && control.placement && control.placement->ClipsContent());
    assert(control.placement->content.height == 711 && control.placement->radii);
  }
  while (std::getline(in, line)) {
    ++values;
    const bool number = line.rfind("d:", 0) == 0 || line.rfind("i:", 0) == 0;
    const double value = number ? std::strtod(line.c_str() + 2, nullptr) : kNan;
    for (int field = 0; field < 12; ++field) {
      std::array<double, 4> rect = rect_base;
      std::array<double, 4> content = content_base;
      std::array<double, 4> radii = radii_base;
      std::array<double, 4>& target = field < 4 ? rect : field < 8 ? content : radii;
      target[field % 4] = value;
      const Decision decision = DecideViewport(Given(rect[0], rect[1], rect[2], rect[3]),
                                               Given(content[0], content[1], content[2], content[3]),
                                               GivenCorners(radii[0], radii[1], radii[2], radii[3]), std::nullopt,
                                               kHostWidth, kHostHeight);
      ++requests;
      if (!number || !std::isfinite(value)) {
        assert(decision.refusal != Refusal::kNone && !decision.placement);
      }
      if (decision.refusal != Refusal::kNone) {
        assert(!decision.placement);
        ++refused;
        continue;
      }
      assert(decision.placement);
      CheckPlacement(*decision.placement);
      ++placed;
    }
  }
  std::cout << "hostile: " << values << " values, " << requests << " requests, " << refused << " refused, "
            << placed << " placed within bounds\n";
  return values > 0 && refused > 0 ? 0 : 1;
}

}

int main(int argc, char** argv) {
  if (argc == 3 && std::string(argv[1]) == "--hostile") {
    return RunHostileCorpus(argv[2]);
  }
  TestCapabilityName();
  TestNoRectHides();
  TestPlainRectKeepsThePageAtItsPane();
  TestContentInsideTheRectIsNotClipped();
  TestASlideKeepsOnePageSize();
  TestATopOverflowStartsAboveThePane();
  TestThePaneStaysInsideTheWindow();
  TestAPagePartlyOutsideTheWindowKeepsItsSize();
  TestARectOutsideTheWindowHides();
  TestAFarDisplacedContentRectIsRefused();
  TestRadii();
  TestRefusals();
  std::cout << "webui_viewport_policy_test: all assertions passed\n";
  return 0;
}
