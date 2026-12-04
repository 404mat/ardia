#include "ardia/desktop/ac_desktop_capture_policy.h"

#include <cassert>
#include <limits>

int main() {
  using namespace ardia::desktop_capture;
  assert(ValidDimensions(8192, 4096));
  assert(ValidDimensions(kMaxDimension, 1));
  assert(!ValidDimensions(kMaxDimension + 1, 1));
  assert(!ValidDimensions(8192, 4097));
  assert(!ValidDimensions(-1, 100));
  assert(!ValidDimensions(100, 0));
  assert(ValidBitmap(400, 300, 1600, 480000));
  assert(ValidBitmap(400, 300, 2048, 614400));
  assert(!ValidBitmap(400, 300, 1599, 479700));
  assert(!ValidBitmap(400, 300, 1600, 479999));
  assert(!ValidBitmap(400, 300, std::numeric_limits<size_t>::max(), 0));
  assert(ValidPoints(1, 0.5));
  assert(!ValidPoints(std::numeric_limits<double>::infinity(), 300));
  assert(!ValidPoints(300, std::numeric_limits<double>::quiet_NaN()));
  auto crop = CropArea(1.25, 2.75, 10.5, 20.5, 400, 300);
  assert(crop && crop->x == 1 && crop->y == 2 && crop->width == 11 && crop->height == 22);
  crop = CropArea(-10, -20, 30, 40, 400, 300);
  assert(crop && crop->x == 0 && crop->y == 0 && crop->width == 20 && crop->height == 20);
  crop = CropArea(390, 290, 100, 100, 400, 300);
  assert(crop && crop->x == 390 && crop->y == 290 && crop->width == 10 && crop->height == 10);
  assert(!CropArea(400, 300, 1, 1, 400, 300));
  assert(!CropArea(10, 10, -1, 100, 400, 300));
  assert(!CropArea(std::numeric_limits<double>::infinity(), 0, 100, 100, 400, 300));
  assert(!CropArea(0, 0, std::numeric_limits<double>::quiet_NaN(), 100, 400, 300));
  assert(!CropArea(std::numeric_limits<double>::max(), 0, std::numeric_limits<double>::max(), 100, 400, 300));
}
