#pragma once
#include <string>
#include <string_view>
namespace base {
inline std::string ToLowerASCII(std::string_view text) {
  std::string lower(text);
  for (char& c : lower) {
    if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
  }
  return lower;
}
}
