#pragma once
#include <string>
#include <string_view>
class GURL {
 public:
  GURL() = default;
  explicit GURL(std::string spec) : spec_(std::move(spec)) {
    std::string_view rest = spec_;
    if (rest.starts_with("https://")) {
      rest.remove_prefix(8);
    } else if (rest.starts_with("http://")) {
      rest.remove_prefix(7);
    } else {
      return;
    }
    const size_t end = rest.find_first_of(":/");
    host_ = std::string(rest.substr(0, end));
    valid_ = !host_.empty();
  }
  bool is_valid() const { return valid_; }
  const std::string& host() const { return host_; }
  const std::string& spec() const { return spec_; }

 private:
  std::string spec_;
  std::string host_;
  bool valid_ = false;
};
