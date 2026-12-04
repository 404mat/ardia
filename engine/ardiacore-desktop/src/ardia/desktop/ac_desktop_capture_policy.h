#ifndef ARDIA_DESKTOP_AC_DESKTOP_CAPTURE_POLICY_H_
#define ARDIA_DESKTOP_AC_DESKTOP_CAPTURE_POLICY_H_

#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <optional>

namespace ardia::desktop_capture {

inline constexpr int kMaxDimension = 16384;
inline constexpr size_t kMaxPixelBytes = 128 * 1024 * 1024;
inline constexpr size_t kMaxEncodedBytes = 64 * 1024 * 1024;
inline constexpr size_t kMaxJobs = 8;

inline bool ValidDimensions(int width, int height) {
  return width > 0 && height > 0 && width <= kMaxDimension &&
         height <= kMaxDimension &&
         static_cast<uint64_t>(width) * height * 4 <= kMaxPixelBytes;
}

inline bool ValidBitmap(int width, int height, size_t stride, size_t bytes) {
  return ValidDimensions(width, height) &&
         stride >= static_cast<size_t>(width) * 4 &&
         stride <= kMaxPixelBytes / static_cast<size_t>(height) &&
         bytes == stride * static_cast<size_t>(height);
}

inline bool ValidPoints(double width, double height) {
  return std::isfinite(width) && std::isfinite(height) && width > 0 &&
         height > 0 && width <= kMaxDimension && height <= kMaxDimension;
}

struct PixelArea {
  int x;
  int y;
  int width;
  int height;
};

inline std::optional<PixelArea> CropArea(double x, double y, double width,
                                       double height, int image_width,
                                       int image_height) {
  if (!ValidDimensions(image_width, image_height) || !std::isfinite(x) ||
      !std::isfinite(y) || !std::isfinite(width) || !std::isfinite(height) ||
      width <= 0 || height <= 0 || !std::isfinite(x + width) ||
      !std::isfinite(y + height)) {
    return std::nullopt;
  }
  const double left = std::max(0.0, std::floor(x));
  const double top = std::max(0.0, std::floor(y));
  const double right = std::min<double>(image_width, std::ceil(x + width));
  const double bottom = std::min<double>(image_height, std::ceil(y + height));
  if (right <= left || bottom <= top) {
    return std::nullopt;
  }
  return PixelArea{static_cast<int>(left), static_cast<int>(top),
                   static_cast<int>(right - left),
                   static_cast<int>(bottom - top)};
}

}

#endif
