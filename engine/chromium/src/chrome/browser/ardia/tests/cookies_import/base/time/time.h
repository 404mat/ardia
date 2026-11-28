#pragma once
#include <compare>
#include <cstdint>
namespace base {
class Time {
 public:
  static inline double now_ms = 2'000'000'000'000.0;
  static Time Now() { return FromMillisecondsSinceUnixEpoch(now_ms); }
  static Time FromMillisecondsSinceUnixEpoch(double ms) {
    Time time;
    time.ms_ = ms;
    return time;
  }
  bool is_null() const { return ms_ == 0; }
  auto operator<=>(const Time&) const = default;

 private:
  double ms_ = 0;
};
}
