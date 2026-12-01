#pragma once
#include <optional>
#include <string>
#include "base/types/expected.h"
namespace net {
class CookiePartitionKey {
 public:
  static base::expected<std::optional<CookiePartitionKey>, std::string> FromStorage(const std::string& site,
                                                                                     bool cross_site) {
    if (site.empty()) return std::optional<CookiePartitionKey>();
    CookiePartitionKey key;
    key.site = site;
    key.cross_site = cross_site;
    return std::optional<CookiePartitionKey>(key);
  }
  bool operator==(const CookiePartitionKey&) const = default;
  std::string site;
  bool cross_site = false;
};
}
