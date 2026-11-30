#pragma once
namespace net {
class CookieInclusionStatus {
 public:
  bool IsInclude() const { return include; }
  bool include = true;
};
}
