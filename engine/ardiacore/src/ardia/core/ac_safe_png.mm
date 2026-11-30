#include "ardia/core/ac_safe_png.h"

#include <algorithm>
#include <cmath>
#include <string>

#include "ardia/core/ac_icon_policy.h"
#include "base/strings/sys_string_conversions.h"
#include "skia/ext/image_operations.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "third_party/skia/include/core/SkColorSpace.h"
#include "third_party/skia/include/core/SkImageInfo.h"
#include "ui/gfx/codec/png_codec.h"
#include "url/gurl.h"

namespace ardiacore {

namespace {

std::optional<SkBitmap> AsN32(const SkBitmap& source) {
  if (source.colorType() == kN32_SkColorType &&
      (source.alphaType() == kPremul_SkAlphaType ||
       source.alphaType() == kOpaque_SkAlphaType)) {
    return source;
  }
  SkBitmap converted;
  const SkImageInfo info = SkImageInfo::MakeN32Premul(
      source.width(), source.height(), source.refColorSpace());
  if (!converted.tryAllocPixels(info) ||
      !source.readPixels(info, converted.getPixels(), converted.rowBytes(), 0,
                         0)) {
    return std::nullopt;
  }
  return converted;
}

}

std::optional<SafePNG> EncodeSafePNG(const SkBitmap& source, int max_side) {
  const int side = icon_policy::ClampPixels(max_side);
  if (!side || source.drawsNothing() ||
      !icon_policy::DecodedSizeAllowed(source.width(), source.height())) {
    return std::nullopt;
  }
  std::optional<SkBitmap> bitmap = AsN32(source);
  if (!bitmap) {
    return std::nullopt;
  }
  const int longest = std::max(bitmap->width(), bitmap->height());
  if (longest > side) {
    const double scale = static_cast<double>(side) / longest;
    const int width = std::max(1, static_cast<int>(std::lround(bitmap->width() * scale)));
    const int height = std::max(1, static_cast<int>(std::lround(bitmap->height() * scale)));
    SkBitmap resized = skia::ImageOperations::Resize(
        *bitmap, skia::ImageOperations::RESIZE_BEST, width, height);
    if (resized.drawsNothing()) {
      return std::nullopt;
    }
    bitmap = std::move(resized);
  }
  std::optional<std::vector<uint8_t>> png =
      gfx::PNGCodec::EncodeBGRASkBitmap(*bitmap, false);
  if (!png || png->empty()) {
    return std::nullopt;
  }
  return SafePNG{std::move(*png), bitmap->width(), bitmap->height()};
}

std::optional<GURL> BoundedImageURL(NSString* url) {
  if (!url.length || url.length > icon_policy::kMaxIconURLBytes) {
    return std::nullopt;
  }
  const std::string utf8 = base::SysNSStringToUTF8(url);
  if (!icon_policy::IconURLLengthAllowed(utf8.size())) {
    return std::nullopt;
  }
  return GURL(utf8);
}

void DeliverSafePNG(std::optional<SafePNG> png,
                    ArdiaCoreImageCompletion completion) {
  NSData* data = png ? [NSData dataWithBytes:png->bytes.data()
                                      length:png->bytes.size()]
                     : nil;
  const NSInteger width = png ? png->width : 0;
  const NSInteger height = png ? png->height : 0;
  dispatch_async(dispatch_get_main_queue(), ^{
    completion(data, width, height);
  });
}

}
