#pragma once
#include <cmath>
#include <cstdint>
namespace base {
class TimeDelta {
 public:
  constexpr TimeDelta() = default;
  static constexpr TimeDelta FromUs(int64_t us) {
    TimeDelta delta;
    delta.us_ = us;
    return delta;
  }
  constexpr TimeDelta magnitude() const { return FromUs(us_ < 0 ? -us_ : us_); }
  constexpr bool operator<(const TimeDelta& other) const { return us_ < other.us_; }

 private:
  int64_t us_ = 0;
};
constexpr TimeDelta Microseconds(int64_t us) { return TimeDelta::FromUs(us); }
constexpr TimeDelta Milliseconds(int64_t ms) { return TimeDelta::FromUs(ms * 1000); }
constexpr TimeDelta Seconds(int64_t seconds) { return TimeDelta::FromUs(seconds * 1000000); }
class Time {
 public:
  static inline int64_t now = 1000;
  static Time Now() {
    Time time;
    time.us_ = (++now) * 1000;
    return time;
  }
  static Time FromMillisecondsSinceUnixEpoch(double ms) {
    Time time;
    time.us_ = static_cast<int64_t>(std::llround(ms * 1000));
    return time;
  }
  static Time FromMicroseconds(int64_t us) {
    Time time;
    time.us_ = us;
    return time;
  }
  bool is_null() const { return us_ == 0; }
  bool operator==(const Time&) const = default;
  TimeDelta operator-(const Time& other) const { return TimeDelta::FromUs(us_ - other.us_); }

 private:
  int64_t us_ = 0;
};
}
