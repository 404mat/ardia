#ifndef ARDIA_DESKTOP_AC_DESKTOP_PAGE_CAPTURE_H_
#define ARDIA_DESKTOP_AC_DESKTOP_PAGE_CAPTURE_H_

#include <cstdint>
#include <memory>
#include <string>
#include <string_view>
#include <vector>

#include "base/functional/callback.h"
#include "base/time/time.h"
#include "base/values.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/gfx/geometry/rect_f.h"
#include "ui/gfx/geometry/size_f.h"

namespace content {
class WebContents;
}

namespace ardia::desktop_capture {

enum class Status { kOk, kCancelled, kFailed };

struct Image {
  uint64_t frame = 0;
  SkBitmap bitmap;
  gfx::SizeF points;
  std::vector<uint8_t> png;
};

class Service {
 public:
  using Lookup = base::RepeatingCallback<content::WebContents*(std::string_view)>;
  using Clipboard = base::RepeatingCallback<bool(const SkBitmap&, const gfx::SizeF&)>;
  using Done = base::OnceCallback<void(Status, Image)>;
  using BlocksDone = base::OnceCallback<void(Status, base::DictValue)>;

  Service(Lookup lookup, Clipboard clipboard);
  ~Service();
  Service(const Service&) = delete;
  Service& operator=(const Service&) = delete;

  bool TakeFrame(std::string key, Done done);
  bool CaptureBlocks(std::string key, uint64_t frame, float x, float y,
                     float backing, base::TimeDelta timeout, BlocksDone done);
  bool CopyArea(uint64_t frame, const gfx::RectF& pixels,
                const gfx::SizeF& points, Done done);
  void ReleaseFrame(uint64_t frame);
  bool CopyFullPage(std::string key, uint64_t attempt, Done done);
  void CancelFullPage(uint64_t attempt);
  void Stop();

 private:
  class Impl;
  std::unique_ptr<Impl> impl_;
};

}

#endif
