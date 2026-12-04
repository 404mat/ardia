#include "values.h"

#include <cassert>
#include <cmath>
#include <limits>
#include <optional>

namespace base {
struct TimeDelta {
  double seconds;
  double InSecondsF() const { return seconds; }
};
TimeDelta Seconds(double value) { return {value}; }
struct TimeTicks {
  double seconds = 0;
  TimeDelta since_origin() const { return {seconds}; }
  TimeTicks operator+(TimeDelta delta) const { return {seconds + delta.seconds}; }
};
}
namespace ui {
enum class ScrollGranularity { kScrollByPrecisePixel, kScrollByPixel };
struct MouseWheelEvent { static constexpr float kWheelDelta = 120; };
}
namespace blink {
struct WebInputEvent {
  enum class Type { kMouseWheel };
  static constexpr int kNoModifiers = 0;
};
struct WebMouseWheelEvent {
  enum Phase { kPhaseNone, kPhaseMayBegin, kPhaseBegan, kPhaseChanged,
               kPhaseStationary, kPhaseEnded, kPhaseCancelled };
  struct Point {
    float left, top;
    float x() const { return left; }
    float y() const { return top; }
  };
  Point point{0, 0};
  base::TimeTicks timestamp;
  Phase phase = kPhaseNone;
  Phase momentum_phase = kPhaseNone;
  ui::ScrollGranularity delta_units = ui::ScrollGranularity::kScrollByPixel;
  float delta_x = 0, delta_y = 0, wheel_ticks_x = 0, wheel_ticks_y = 0;
  int event_action = 0;
  WebMouseWheelEvent(WebInputEvent::Type, int, base::TimeTicks time) : timestamp(time) {}
  void SetPositionInWidget(float x, float y) { point = {x, y}; }
  Point PositionInWidget() const { return point; }
  base::TimeTicks TimeStamp() const { return timestamp; }
  static int GetPlatformSpecificDefaultEventAction(const WebMouseWheelEvent&) { return 0; }
};
}

ARDIA_WHEEL_HELPERS

base::DictValue Input(bool precise = true) {
  base::DictValue data;
  data.Set("x", 32.5);
  data.Set("y", 64.25);
  data.Set("dx", -3.5);
  data.Set("dy", 9.25);
  data.Set("time", 1234.5);
  data.Set("precise", precise);
  data.Set("phase", "began");
  data.Set("momentum", "none");
  return data;
}

base::DictValue CaptureInput() {
  base::DictValue data;
  data.Set("frame", "18446744073709551615");
  data.Set("x", 32.5);
  data.Set("y", 64.25);
  data.Set("backing", 2.0);
  data.Set("timeoutMs", 1000.0);
  return data;
}

int main() {
  for (bool precise : {true, false}) {
    for (const auto* phase : {"none", "mayBegin", "began", "changed", "stationary", "ended", "cancelled"}) {
      auto data = Input(precise);
      data.Set("phase", phase);
      data.Set("momentum", "changed");
      auto wheel = ParsePageWheel(data);
      assert(wheel);
      auto result = PageWheelData(*wheel);
      assert(result == data);
      assert(wheel->delta_x == -3.5f * (precise ? 1 : 120));
      assert(wheel->delta_y == 9.25f * (precise ? 1 : 120));
    }
  }
  assert(!ParsePageWheel(base::DictValue()));
  for (const auto* field : {"x", "y", "dx", "dy", "time"}) {
    for (double number : {std::numeric_limits<double>::infinity(),
                          -std::numeric_limits<double>::infinity(), std::numeric_limits<double>::quiet_NaN()}) {
      auto data = Input();
      data.Set(field, number);
      assert(!ParsePageWheel(data));
    }
    auto data = Input();
    data.Set(field, "4");
    assert(!ParsePageWheel(data));
  }
  for (const auto* field : {"x", "y"}) {
    auto data = Input();
    data.Set(field, -1.0);
    assert(!ParsePageWheel(data));
  }
  for (const auto* field : {"x", "y", "dx", "dy"}) {
    auto data = Input();
    data.Set(field, 100001.0);
    assert(!ParsePageWheel(data));
  }
  auto data = Input();
  data.Set("phase", "invalid");
  assert(!ParsePageWheel(data));
  data = Input();
  data.Set("precise", "true");
  assert(!ParsePageWheel(data));
  data = Input();
  data.Set("time", -1.0);
  assert(!ParsePageWheel(data));
  data = Input();
  data.Set("time", 1e18);
  assert(!ParsePageWheel(data));
  auto query = ParseCaptureBlockQuery(CaptureInput());
  assert(query && query->frame == std::numeric_limits<uint64_t>::max());
  assert(query->x == 32.5f && query->y == 64.25f && query->backing == 2 && query->timeout == 1000);
  for (const auto* frame : {"", "0", "01", "-1", "+1", "18446744073709551616", "1.0", " 1"}) {
    auto capture = CaptureInput();
    capture.Set("frame", frame);
    assert(!ParseCaptureBlockQuery(capture));
  }
  for (const auto* field : {"x", "y", "backing", "timeoutMs"}) {
    auto capture = CaptureInput();
    capture.Set(field, std::numeric_limits<double>::quiet_NaN());
    assert(!ParseCaptureBlockQuery(capture));
    capture.Set(field, std::numeric_limits<double>::infinity());
    assert(!ParseCaptureBlockQuery(capture));
    capture.Set(field, -1.0);
    assert(!ParseCaptureBlockQuery(capture));
    capture.Set(field, "3");
    assert(!ParseCaptureBlockQuery(capture));
  }
  auto capture = CaptureInput();
  capture.Set("backing", 0.0);
  assert(!ParseCaptureBlockQuery(capture));
  capture = CaptureInput();
  capture.Set("timeoutMs", 1.5);
  assert(!ParseCaptureBlockQuery(capture));
  capture.Set("timeoutMs", 1001.0);
  assert(!ParseCaptureBlockQuery(capture));
  assert(!ParseCaptureBlockQuery(base::DictValue()));

}
