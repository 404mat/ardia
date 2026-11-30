#ifndef ARDIA_CORE_AC_ICON_POLICY_H_
#define ARDIA_CORE_AC_ICON_POLICY_H_

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <string>
#include <string_view>

namespace ardiacore::icon_policy {

inline constexpr int kMaxIconPixels = 512;
inline constexpr size_t kMaxIconBytes = 2 * 1024 * 1024;
inline constexpr int kMaxDecodedSide = 4096;
inline constexpr size_t kMaxIconURLBytes = 3 * 1024 * 1024;

inline bool IconURLLengthAllowed(size_t bytes) {
  return bytes > 0 && bytes <= kMaxIconURLBytes;
}

inline bool PublicIPv4(const std::array<uint8_t, 4>& a) {
  if (a[0] == 0 || a[0] == 10 || a[0] == 127) {
    return false;
  }
  if (a[0] == 100 && (a[1] & 0xC0) == 64) {
    return false;
  }
  if (a[0] == 169 && a[1] == 254) {
    return false;
  }
  if (a[0] == 172 && (a[1] & 0xF0) == 16) {
    return false;
  }
  if (a[0] == 192 && a[1] == 168) {
    return false;
  }
  if (a[0] == 192 && a[1] == 0 && (a[2] == 0 || a[2] == 2)) {
    return false;
  }
  if (a[0] == 192 && a[1] == 88 && a[2] == 99) {
    return false;
  }
  if (a[0] == 198 && (a[1] & 0xFE) == 18) {
    return false;
  }
  if (a[0] == 198 && a[1] == 51 && a[2] == 100) {
    return false;
  }
  if (a[0] == 203 && a[1] == 0 && a[2] == 113) {
    return false;
  }
  return a[0] < 224;
}

inline bool AllZero(const std::array<uint8_t, 16>& a, size_t from, size_t to) {
  for (size_t i = from; i < to; ++i) {
    if (a[i]) {
      return false;
    }
  }
  return true;
}

inline std::array<uint8_t, 4> EmbeddedIPv4(const std::array<uint8_t, 16>& a,
                                           size_t at) {
  return {a[at], a[at + 1], a[at + 2], a[at + 3]};
}

inline bool PublicIPv6(const std::array<uint8_t, 16>& a) {
  if (AllZero(a, 0, 10) && a[10] == 0xFF && a[11] == 0xFF) {
    return PublicIPv4(EmbeddedIPv4(a, 12));
  }
  if (AllZero(a, 0, 12)) {
    return false;
  }
  if (a[0] == 0x00 && a[1] == 0x64 && a[2] == 0xFF && a[3] == 0x9B) {
    return AllZero(a, 4, 12) && PublicIPv4(EmbeddedIPv4(a, 12));
  }
  if ((a[0] & 0xE0) != 0x20) {
    return false;
  }
  if (a[0] == 0x3F && a[1] == 0xFF && (a[2] & 0xF0) == 0x00) {
    return false;
  }
  if (a[0] == 0x20 && a[1] == 0x01 && a[2] == 0x0D && a[3] == 0xB8) {
    return false;
  }
  if (a[0] == 0x20 && a[1] == 0x01 && a[2] == 0x00 && a[3] == 0x00) {
    return false;
  }
  if (a[0] == 0x20 && a[1] == 0x01 && a[2] == 0x00 && (a[3] & 0xF0) == 0x10) {
    return false;
  }
  if (a[0] == 0x20 && a[1] == 0x02) {
    return PublicIPv4(EmbeddedIPv4(a, 2));
  }
  return true;
}

inline std::string LowerHost(std::string_view host) {
  std::string lower(host);
  for (char& c : lower) {
    if (c >= 'A' && c <= 'Z') {
      c = static_cast<char>(c - 'A' + 'a');
    }
  }
  while (!lower.empty() && lower.back() == '.') {
    lower.pop_back();
  }
  return lower;
}

inline bool EndsWithLabel(std::string_view host, std::string_view suffix) {
  return host == suffix.substr(1) ||
         (host.size() > suffix.size() &&
          host.substr(host.size() - suffix.size()) == suffix);
}

inline bool LocalHostName(std::string_view raw_host) {
  const std::string host = LowerHost(raw_host);
  if (host.empty() || host.find('.') == std::string::npos) {
    return true;
  }
  for (std::string_view suffix :
       {".localhost", ".local", ".localdomain", ".internal", ".intranet",
        ".lan", ".home", ".corp", ".home.arpa", ".in-addr.arpa",
        ".ip6.arpa"}) {
    if (EndsWithLabel(host, suffix)) {
      return true;
    }
  }
  return false;
}

inline bool NetworkSchemeAllowed(std::string_view scheme,
                                 bool has_username,
                                 bool has_password) {
  return (scheme == "https" || scheme == "http") && !has_username &&
         !has_password;
}

inline bool IconBodyLooksRaster(std::string_view body) {
  if (body.size() < 4) {
    return false;
  }
  const std::string_view head = body.substr(0, 4);
  if (head == std::string_view("\x00\x00\x01\x00", 4) ||
      head == std::string_view("\x00\x00\x02\x00", 4)) {
    return true;
  }
  if (body.size() >= 8 && body.substr(0, 8) == "\x89PNG\r\n\x1a\n") {
    return true;
  }
  if (body.size() >= 3 && body.substr(0, 3) == "\xFF\xD8\xFF") {
    return true;
  }
  if (body.size() >= 6 &&
      (body.substr(0, 6) == "GIF87a" || body.substr(0, 6) == "GIF89a")) {
    return true;
  }
  if (body.size() >= 12 && body.substr(0, 4) == "RIFF" &&
      body.substr(8, 4) == "WEBP") {
    return true;
  }
  if (body.size() >= 2 && body.substr(0, 2) == "BM") {
    return true;
  }
  if (body.size() >= 16 && body.substr(4, 4) == "ftyp") {
    const size_t box = std::min<size_t>(
        body.size(), (size_t{static_cast<uint8_t>(body[0])} << 24) |
                         (size_t{static_cast<uint8_t>(body[1])} << 16) |
                         (size_t{static_cast<uint8_t>(body[2])} << 8) |
                         size_t{static_cast<uint8_t>(body[3])});
    for (size_t at = 8; at + 4 <= box; at += at == 8 ? 8 : 4) {
      const std::string_view brand = body.substr(at, 4);
      if (brand == "avif" || brand == "avis") {
        return true;
      }
    }
  }
  return false;
}

inline bool RasterMimeType(std::string_view raw) {
  const std::string mime = LowerHost(raw);
  for (std::string_view allowed :
       {"image/png", "image/jpeg", "image/jpg", "image/gif", "image/webp",
        "image/bmp", "image/x-icon", "image/vnd.microsoft.icon",
        "image/avif"}) {
    if (mime == allowed) {
      return true;
    }
  }
  return false;
}

inline int ClampPixels(long long requested) {
  if (requested < 1) {
    return 0;
  }
  return requested > kMaxIconPixels ? kMaxIconPixels
                                    : static_cast<int>(requested);
}

inline bool DecodedSizeAllowed(int width, int height) {
  return width > 0 && height > 0 && width <= kMaxDecodedSide &&
         height <= kMaxDecodedSide;
}

}

#endif
