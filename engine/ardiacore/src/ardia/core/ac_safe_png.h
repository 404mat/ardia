#ifndef ARDIA_CORE_AC_SAFE_PNG_H_
#define ARDIA_CORE_AC_SAFE_PNG_H_

#import "ardia/core/public/ArdiaCore.h"

#include <cstdint>
#include <optional>
#include <vector>

#include "url/gurl.h"

class SkBitmap;

namespace ardiacore {

struct SafePNG {
  std::vector<uint8_t> bytes;
  int width = 0;
  int height = 0;
};

std::optional<SafePNG> EncodeSafePNG(const SkBitmap& bitmap, int max_side);

std::optional<GURL> BoundedImageURL(NSString* url);

void DeliverSafePNG(std::optional<SafePNG> png,
                    ArdiaCoreImageCompletion completion);

}

#endif
