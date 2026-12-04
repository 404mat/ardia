#include "ardia/win/capture.h"

#include <windows.h>

#include <cmath>
#include <cstring>
#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "ardia/desktop/ac_desktop_capture_policy.h"
#include "ardia/desktop/ac_desktop_page_capture.h"
#include "ardia/win/host.h"
#include "ardia/win/page_script.h"
#include "ardia/linux/ac_linux_app_core.h"
#include "base/functional/bind.h"
#include "third_party/skia/include/core/SkColorSpace.h"
#include "third_party/skia/include/core/SkImageInfo.h"

namespace ardia_win {

namespace {

namespace capture = ardia::desktop_capture;

std::unique_ptr<capture::Service> g_capture;

bool CommitClipboard(const SkBitmap& bitmap, const gfx::SizeF& points) {
  if (!capture::ValidDimensions(bitmap.width(), bitmap.height()) ||
      !capture::ValidPoints(points.width(), points.height())) {
    return false;
  }
  const size_t stride = static_cast<size_t>(bitmap.width()) * 4;
  const size_t bytes = stride * bitmap.height();
  HGLOBAL storage = ::GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT,
                                  sizeof(BITMAPV5HEADER) + bytes);
  if (!storage) {
    return false;
  }
  auto* header = static_cast<BITMAPV5HEADER*>(::GlobalLock(storage));
  if (!header) {
    ::GlobalFree(storage);
    return false;
  }
  header->bV5Size = sizeof(BITMAPV5HEADER);
  header->bV5Width = bitmap.width();
  header->bV5Height = -bitmap.height();
  header->bV5Planes = 1;
  header->bV5BitCount = 32;
  header->bV5Compression = BI_BITFIELDS;
  header->bV5SizeImage = static_cast<DWORD>(bytes);
  header->bV5RedMask = 0x00ff0000;
  header->bV5GreenMask = 0x0000ff00;
  header->bV5BlueMask = 0x000000ff;
  header->bV5AlphaMask = 0xff000000;
  header->bV5CSType = LCS_sRGB;
  header->bV5Intent = LCS_GM_IMAGES;
  const SkImageInfo info = SkImageInfo::Make(
      bitmap.width(), bitmap.height(), kBGRA_8888_SkColorType,
      kUnpremul_SkAlphaType, bitmap.refColorSpace());
  const bool copied = bitmap.readPixels(info, header + 1, stride, 0, 0);
  ::GlobalUnlock(storage);
  HWND owner = Host::Get()->VisibleParent();
  if (!copied || !owner || !EngineWindowAttached(owner) || !::OpenClipboard(owner)) {
    ::GlobalFree(storage);
    return false;
  }
  const bool committed = ::EmptyClipboard() && ::SetClipboardData(CF_DIBV5, storage);
  ::CloseClipboard();
  if (!committed) {
    ::GlobalFree(storage);
  }
  return committed;
}

void Complete(ArdiaCaptureReply reply, uintptr_t context,
              capture::Status status, capture::Image image) {
  if (!reply) {
    return;
  }
  if (status != capture::Status::kOk) {
    reply(reinterpret_cast<void*>(context),
          status == capture::Status::kCancelled ? ARDIA_CAPTURE_CANCELLED : ARDIA_CAPTURE_FAILED,
          nullptr);
    return;
  }
  ArdiaCaptureImage wire = {};
  wire.size = sizeof(wire);
  wire.frame = image.frame;
  wire.width = image.bitmap.width();
  wire.height = image.bitmap.height();
  wire.pointsWidth = image.points.width();
  wire.pointsHeight = image.points.height();
  std::vector<uint8_t> bgra;
  if (!image.png.empty()) {
    if (image.png.size() > ARDIA_CAPTURE_MAX_ENCODED_BYTES) {
      return reply(reinterpret_cast<void*>(context), ARDIA_CAPTURE_FAILED, nullptr);
    }
    wire.format = ARDIA_CAPTURE_PNG;
    wire.bytes = image.png.data();
    wire.byteLength = image.png.size();
  } else {
    wire.format = ARDIA_CAPTURE_BGRA;
    wire.stride = wire.width * 4;
    wire.byteLength = static_cast<uint64_t>(wire.stride) * wire.height;
    if (!capture::ValidBitmap(wire.width, wire.height, wire.stride, wire.byteLength)) {
      if (g_capture && wire.frame) {
        g_capture->ReleaseFrame(wire.frame);
      }
      return reply(reinterpret_cast<void*>(context), ARDIA_CAPTURE_FAILED, nullptr);
    }
    bgra.resize(wire.byteLength);
    const SkImageInfo info = SkImageInfo::Make(
        wire.width, wire.height, kBGRA_8888_SkColorType, kPremul_SkAlphaType,
        image.bitmap.refColorSpace());
    if (!image.bitmap.readPixels(info, bgra.data(), wire.stride, 0, 0)) {
      if (g_capture && wire.frame) {
        g_capture->ReleaseFrame(wire.frame);
      }
      return reply(reinterpret_cast<void*>(context), ARDIA_CAPTURE_FAILED, nullptr);
    }
    wire.bytes = bgra.data();
  }
  reply(reinterpret_cast<void*>(context), ARDIA_ENGINE_OK, &wire);
}

capture::Service::Done Done(ArdiaCaptureReply reply, void* context) {
  return base::BindOnce(&Complete, reply, reinterpret_cast<uintptr_t>(context));
}

int32_t ARDIA_CALL TakeFrame(const char* key, ArdiaCaptureReply reply, void* context) {
  const int32_t status = EngineApiStatus();
  if (status != ARDIA_ENGINE_OK) {
    return status;
  }
  if (!g_capture || !key || !*key || !reply) {
    return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
  }
  return g_capture->TakeFrame(key, Done(reply, context))
      ? ARDIA_ENGINE_OK : ARDIA_CAPTURE_FAILED;
}

int32_t ARDIA_CALL CopyArea(uint64_t frame, const ArdiaCaptureRect* area,
                           ArdiaCaptureReply reply, void* context) {
  const int32_t status = EngineApiStatus();
  if (status != ARDIA_ENGINE_OK) {
    return status;
  }
  if (!g_capture || !frame || !area || !reply ||
      !capture::ValidPoints(area->pointsWidth, area->pointsHeight) ||
      !std::isfinite(area->x) || !std::isfinite(area->y) ||
      !std::isfinite(area->width) || !std::isfinite(area->height) ||
      std::abs(area->x) > 32768 || std::abs(area->y) > 32768 ||
      area->width <= 0 || area->height <= 0 ||
      area->width > ARDIA_CAPTURE_MAX_DIMENSION || area->height > ARDIA_CAPTURE_MAX_DIMENSION) {
    return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
  }
  return g_capture->CopyArea(frame,
      gfx::RectF(area->x, area->y, area->width, area->height),
      gfx::SizeF(area->pointsWidth, area->pointsHeight), Done(reply, context))
      ? ARDIA_ENGINE_OK : ARDIA_CAPTURE_FAILED;
}

void ARDIA_CALL ReleaseFrame(uint64_t frame) {
  if (EngineApiStatus() == ARDIA_ENGINE_OK && g_capture) {
    g_capture->ReleaseFrame(frame);
  }
}

int32_t ARDIA_CALL CopyFullPage(const char* key, uint64_t attempt,
                               ArdiaCaptureReply reply, void* context) {
  const int32_t status = EngineApiStatus();
  if (status != ARDIA_ENGINE_OK) {
    return status;
  }
  if (!g_capture || !key || !*key || !attempt || !reply) {
    return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
  }
  return g_capture->CopyFullPage(key, attempt, Done(reply, context))
      ? ARDIA_ENGINE_OK : ARDIA_CAPTURE_FAILED;
}

void ARDIA_CALL CancelFullPage(uint64_t attempt) {
  if (EngineApiStatus() == ARDIA_ENGINE_OK && g_capture) {
    g_capture->CancelFullPage(attempt);
  }
}

const ArdiaCaptureApi kCapture = {
    sizeof(ArdiaCaptureApi), 0, &TakeFrame, &CopyArea, &ReleaseFrame,
    &CopyFullPage, &CancelFullPage};

}

const ArdiaCaptureApi* CaptureApi() {
  return &kCapture;
}

void StartCapture() {
  g_capture = std::make_unique<capture::Service>(
      base::BindRepeating([](std::string_view key) {
        return Host::Get()->CaptureTab(key);
      }), base::BindRepeating(&CommitClipboard));
}

base::Value CaptureCapabilities() {
  return base::Value(base::DictValue().Set("version", 1)
      .Set("blockLookup", g_capture && EngineUsesV2() && PageScriptAdapterAvailable()).Set("forwardWheel", EngineUsesV2())
      .Set("pageAgent", PageScriptAdapterAvailable()));
}

void CaptureBlocks(const base::DictValue& args, ValueReply reply) {
  auto frame = ardiacore::linux_app::ParseDecimalUint64(args.FindString("frame") ? *args.FindString("frame") : "");
  const auto x = args.FindDouble("x"), y = args.FindDouble("y"), backing = args.FindDouble("backing");
  const auto timeout = args.FindInt("timeoutMs");
  const auto* key = args.FindString("key");
  if (!g_capture || !frame || !*frame || !key || key->empty() || !x || !y || !backing || !timeout ||
      !std::isfinite(*x) || !std::isfinite(*y) || !std::isfinite(*backing) ||
      *x < 0 || *y < 0 || *x > 100000 || *y > 100000 || *backing <= 0 || *backing > 64 ||
      *timeout < 1 || *timeout > 1000) {
    return std::move(reply).Run(base::Value(Error("invalid capture block request")));
  }
  auto pending = std::make_shared<ValueReply>(std::move(reply));
  const bool accepted = g_capture->CaptureBlocks(*key, *frame, static_cast<float>(*x), static_cast<float>(*y),
      static_cast<float>(*backing), base::Milliseconds(*timeout),
      base::BindOnce([](std::shared_ptr<ValueReply> pending, capture::Status status, base::DictValue answer) {
        if (!*pending) return;
        if (status == capture::Status::kCancelled) answer = Error("the capture frame is no longer current");
        if (status == capture::Status::kFailed && !answer.contains("error")) answer = Error("capture block lookup failed");
        std::move(*pending).Run(base::Value(std::move(answer)));
      }, pending));
  if (!accepted && *pending) std::move(*pending).Run(base::Value(Error("the capture frame is unavailable")));
}

void StopCapture() {
  if (g_capture) {
    g_capture->Stop();
    g_capture.reset();
  }
}

}
