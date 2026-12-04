#include "ardia/desktop/ac_desktop_page_capture.h"

#include <cmath>
#include <limits>
#include <map>
#include <optional>
#include <set>
#include <utility>

#include "ardia/desktop/ac_desktop_capture_policy.h"
#include "ardia/desktop/generated/ac_desktop_capture_scripts.h"
#include "base/base64.h"
#include "base/containers/span.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/location.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/sequenced_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "chrome/common/chrome_isolated_world_ids.h"
#include "components/viz/common/frame_sinks/copy_output_result.h"
#include "content/public/browser/browser_thread.h"
#include "content/public/browser/devtools_agent_host.h"
#include "content/public/browser/devtools_agent_host_client.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/weak_document_ptr.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "third_party/skia/include/codec/SkCodec.h"
#include "third_party/skia/include/core/SkColorSpace.h"
#include "third_party/skia/include/core/SkData.h"
#include "third_party/skia/include/core/SkImageInfo.h"
#include "third_party/skia/include/core/SkRect.h"
#include "ui/gfx/codec/png_codec.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/gfx/geometry/size.h"
#include "url/gurl.h"

namespace ardia::desktop_capture {
namespace {

constexpr base::TimeDelta kCaptureDeadline = base::Seconds(15);
constexpr base::TimeDelta kGeometryDeadline = base::Milliseconds(250);
constexpr size_t kMaxGeometryBytes = 512 * 1024;

std::optional<std::string> Geometry(const base::Value& value) {
  if (!value.is_string() || value.GetString().empty() ||
      value.GetString().size() > kMaxGeometryBytes) return std::nullopt;
  return value.GetString();
}

bool ValidBlocks(const base::DictValue& blocks, const gfx::SizeF& points) {
  const auto* candidates = blocks.FindList("candidates");
  const auto best = blocks.FindInt("best");
  if (!candidates || candidates->size() > 12 || !best || *best < -1 ||
      *best >= static_cast<int>(candidates->size())) return false;
  for (const auto& value : *candidates) {
    if (!value.is_list() || value.GetList().size() != 4) return false;
    double box[4];
    for (size_t i = 0; i < 4; ++i) {
      const auto number = value.GetList()[i].GetIfDouble();
      if (!number || !std::isfinite(*number)) return false;
      box[i] = *number;
    }
    if (box[0] < 0 || box[1] < 0 || box[2] <= 0 || box[3] <= 0 ||
        box[0] + box[2] > points.width() + 1 ||
        box[1] + box[3] > points.height() + 1) return false;
  }
  return true;
}

SkBitmap Normalize(SkBitmap source) {
  SkBitmap bitmap;
  if (!ValidDimensions(source.width(), source.height()) ||
      !bitmap.tryAllocPixels(SkImageInfo::Make(
          source.width(), source.height(), kBGRA_8888_SkColorType,
          kPremul_SkAlphaType, SkColorSpace::MakeSRGB())) ||
      !source.readPixels(bitmap.pixmap())) {
    return SkBitmap();
  }
  bitmap.setImmutable();
  return bitmap;
}

Image Encode(SkBitmap source, gfx::Rect crop, gfx::SizeF points) {
  Image image;
  SkBitmap subset;
  const SkIRect bounds = SkIRect::MakeXYWH(crop.x(), crop.y(), crop.width(), crop.height());
  if (!source.extractSubset(&subset, bounds)) {
    return image;
  }
  image.bitmap = Normalize(std::move(subset));
  if (image.bitmap.drawsNothing()) {
    return Image();
  }
  const auto png = gfx::PNGCodec::FastEncodeBGRASkBitmap(image.bitmap, false);
  if (!png || png->empty() || png->size() > kMaxEncodedBytes) {
    return Image();
  }
  image.points = points;
  image.png = *png;
  return image;
}

Image Decode(std::string encoded, gfx::SizeF points) {
  Image image;
  if (encoded.size() > (kMaxEncodedBytes + 2) / 3 * 4) {
    return image;
  }
  const auto bytes = base::Base64Decode(encoded);
  if (!bytes || bytes->empty() || bytes->size() > kMaxEncodedBytes) {
    return image;
  }
  auto codec = SkCodec::MakeFromData(SkData::MakeWithCopy(bytes->data(), bytes->size()));
  if (!codec || !ValidDimensions(codec->getInfo().width(), codec->getInfo().height())) {
    return image;
  }
  const auto info = SkImageInfo::Make(codec->getInfo().width(), codec->getInfo().height(),
                                     kBGRA_8888_SkColorType, kPremul_SkAlphaType,
                                     SkColorSpace::MakeSRGB());
  if (!image.bitmap.tryAllocPixels(info) ||
      codec->getPixels(info, image.bitmap.getPixels(), image.bitmap.rowBytes()) != SkCodec::kSuccess) {
    return Image();
  }
  image.bitmap.setImmutable();
  image.png = *bytes;
  image.points = points;
  return image;
}

}

class Service::Impl {
 public:
  Impl(Lookup lookup, Clipboard clipboard)
      : lookup_(std::move(lookup)), clipboard_(std::move(clipboard)) {}
  ~Impl() { Stop(); }

  struct Source {
    std::string key;
    base::WeakPtr<content::WebContents> contents;
    content::WeakDocumentPtr document;
  };

  struct Frame {
    Source source;
    SkBitmap bitmap;
    gfx::SizeF points;
    double scale = 0;
    std::string geometry;
  };

  class Watch : public content::WebContentsObserver {
   public:
    Watch(Impl* owner, content::WebContents* contents)
        : content::WebContentsObserver(contents), owner_(owner) {}
    bool Gone() const { return !web_contents(); }
    void DidFinishNavigation(content::NavigationHandle* handle) override {
      if (handle->IsInPrimaryMainFrame() && handle->HasCommitted() && !handle->IsSameDocument()) {
        owner_->Invalidate(web_contents());
      }
    }
    void WebContentsDestroyed() override {
      content::WebContents* contents = web_contents();
      owner_->Invalidate(contents);
      owner_->ScheduleWatchRemoval();
    }
   private:
    Impl* const owner_;
  };

  class Job : public content::DevToolsAgentHostClient {
   public:
    Job(base::WeakPtr<Impl> owner, uint64_t id, Source source, Done done)
        : source(std::move(source)), done(std::move(done)), owner_(owner), id_(id) {}
    ~Job() override {
      if (agent) {
        agent->DetachClient(this);
      }
    }
    void DispatchProtocolMessage(content::DevToolsAgentHost*, base::span<const uint8_t> bytes) override {
      if (bytes.size() > (kMaxEncodedBytes + 2) / 3 * 4 + 4096) {
        Post(base::DictValue());
        return;
      }
      const std::string_view json(reinterpret_cast<const char*>(bytes.data()), bytes.size());
      auto value = base::JSONReader::Read(json, base::JSON_PARSE_RFC);
      if (!value || !value->is_dict()) {
        Post(base::DictValue());
        return;
      }
      auto& message = value->GetDict();
      if (!message.FindInt("id")) {
        return;
      }
      Post(std::move(message));
    }
    void AgentHostClosed(content::DevToolsAgentHost*) override {
      agent = nullptr;
      Post(base::DictValue());
    }
    bool MayAttachToURL(const GURL& url, bool webui) override {
      return !webui && (url.SchemeIsHTTPOrHTTPS() || url.SchemeIsFile());
    }
    bool IsTrusted() override { return false; }
    bool MayReadLocalFiles() override { return true; }
    bool MayWriteLocalFiles() override { return false; }
    void Send(int id, const char* method, base::DictValue params) {
      base::DictValue request;
      request.Set("id", id);
      request.Set("method", method);
      request.Set("params", std::move(params));
      const auto json = base::WriteJson(request);
      if (!agent || !json) {
        Post(base::DictValue());
        return;
      }
      agent->DispatchProtocolMessage(this, base::as_byte_span(*json));
    }
    void Post(base::DictValue reply) {
      base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
          FROM_HERE, base::BindOnce(&Impl::ProtocolReply, owner_, id_, std::move(reply)));
    }
    Source source;
    Done done;
    BlocksDone blocks_done;
    base::DictValue blocks;
    uint64_t attempt = 0;
    std::shared_ptr<Frame> pinned;
    scoped_refptr<content::DevToolsAgentHost> agent;
    gfx::SizeF points;
    double scale = 0;
    std::string geometry;
    SkBitmap preview;
    int preview_phase = 0;
    int phase = 0;
   private:
    const base::WeakPtr<Impl> owner_;
    const uint64_t id_;
  };

  std::optional<Source> SourceFor(std::string key) {
    if (stopped_) return std::nullopt;
    auto* contents = lookup_ ? lookup_.Run(key) : nullptr;
    auto* frame = contents ? contents->GetPrimaryMainFrame() : nullptr;
    if (!frame || contents->IsBeingDestroyed() || !frame->IsRenderFrameLive()) {
      return std::nullopt;
    }
    auto found = watches_.find(contents);
    if (found == watches_.end() || found->second->Gone()) {
      watches_[contents] = std::make_unique<Watch>(this, contents);
    }
    return Source{std::move(key), contents->GetWeakPtr(), frame->GetWeakDocumentPtr()};
  }

  bool Current(const Source& source) const {
    auto* contents = source.contents.get();
    auto* frame = source.document.AsRenderFrameHostIfValid();
    return !stopped_ && contents && !contents->IsBeingDestroyed() && frame &&
           frame->IsRenderFrameLive() && frame == contents->GetPrimaryMainFrame() && lookup_ &&
           lookup_.Run(source.key) == contents;
  }

  uint64_t Start(Source source, Done done, BlocksDone blocks_done = BlocksDone(),
                 base::TimeDelta timeout = kCaptureDeadline) {
    if (stopped_ || (!done && !blocks_done) || frames_.size() + jobs_.size() >= kMaxJobs ||
        next_id_ == std::numeric_limits<uint64_t>::max()) {
      return 0;
    }
    const uint64_t id = ++next_id_;
    jobs_[id] = std::make_unique<Job>(weak_factory_.GetWeakPtr(), id, std::move(source), std::move(done));
    jobs_[id]->blocks_done = std::move(blocks_done);
    base::SequencedTaskRunner::GetCurrentDefault()->PostDelayedTask(
        FROM_HERE, base::BindOnce(&Impl::TimedOut, weak_factory_.GetWeakPtr(), id), timeout);
    return id;
  }

  bool TakeFrame(std::string key, Done done) {
    DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
    auto source = SourceFor(std::move(key));
    auto* view = source ? source->contents->GetRenderWidgetHostView() : nullptr;
    if (!view || !view->IsSurfaceAvailableForCopy()) {
      return false;
    }
    const gfx::Size points = view->GetViewBounds().size();
    const double scale = view->GetDeviceScaleFactor();
    const double width = std::ceil(points.width() * scale);
    const double height = std::ceil(points.height() * scale);
    if (!std::isfinite(scale) || scale <= 0 ||
        !ValidPoints(points.width(), points.height()) || !std::isfinite(width) ||
        !std::isfinite(height) || width > kMaxDimension || height > kMaxDimension ||
        !ValidDimensions(static_cast<int>(width), static_cast<int>(height))) {
      return false;
    }
    const uint64_t id = Start(std::move(*source), std::move(done));
    if (!id) return false;
    jobs_[id]->points = gfx::SizeF(points);
    jobs_[id]->scale = scale;
    ReadPreviewGeometry(id, 1);
    return true;
  }

  bool ViewMatches(const Source& source, const gfx::SizeF& points, double scale) const {
    if (!Current(source)) return false;
    auto* view = source.contents->GetRenderWidgetHostView();
    return view && gfx::SizeF(view->GetViewBounds().size()) == points &&
           view->GetDeviceScaleFactor() == scale;
  }

  void ReadPreviewGeometry(uint64_t id, int phase) {
    Job& job = *jobs_.at(id);
    job.preview_phase = phase;
    auto* frame = job.source.document.AsRenderFrameHostIfValid();
    if (!frame || !Current(job.source)) return Finish(id, Status::kCancelled);
    frame->ExecuteJavaScriptInIsolatedWorld(
        base::UTF8ToUTF16(std::string("(") + kGeometryScript + ")()"),
        base::BindOnce(&Impl::PreviewGeometryReady, weak_factory_.GetWeakPtr(), id, phase),
        ISOLATED_WORLD_ID_CHROME_INTERNAL);
    base::SequencedTaskRunner::GetCurrentDefault()->PostDelayedTask(
        FROM_HERE, base::BindOnce(&Impl::PreviewGeometryReady, weak_factory_.GetWeakPtr(),
                                  id, phase, base::Value()), kGeometryDeadline);
  }

  void PreviewGeometryReady(uint64_t id, int phase, base::Value result) {
    auto found = jobs_.find(id);
    if (found == jobs_.end() || found->second->preview_phase != phase) return;
    Job& job = *found->second;
    job.preview_phase = 0;
    if (!ViewMatches(job.source, job.points, job.scale)) return Finish(id, Status::kCancelled);
    const auto geometry = Geometry(result);
    if (phase == 1) {
      if (geometry) job.geometry = *geometry;
      CopyPreview(id);
      return;
    }
    if (!geometry || *geometry != job.geometry) job.geometry.clear();
    PublishPreview(id);
  }

  void CopyPreview(uint64_t id) {
    Job& job = *jobs_.at(id);
    auto* view = job.source.contents->GetRenderWidgetHostView();
    if (!view || !ViewMatches(job.source, job.points, job.scale)) {
      return Finish(id, Status::kCancelled);
    }
    const int width = static_cast<int>(std::ceil(job.points.width() * job.scale));
    const int height = static_cast<int>(std::ceil(job.points.height() * job.scale));
    view->CopyFromSurface(
        gfx::Rect(), gfx::Size(width, height), base::Seconds(4),
        base::BindOnce(
            [](scoped_refptr<base::SequencedTaskRunner> runner, base::WeakPtr<Impl> owner,
               uint64_t id, const content::CopyFromSurfaceResult& result) {
              std::optional<SkBitmap> bitmap;
              if (result.has_value()) bitmap = result->bitmap;
              runner->PostTask(FROM_HERE, base::BindOnce(&Impl::SurfaceCopied, owner, id,
                                                        std::move(bitmap)));
            }, base::SequencedTaskRunner::GetCurrentDefault(), weak_factory_.GetWeakPtr(), id));
  }

  void SurfaceCopied(uint64_t id, std::optional<SkBitmap> bitmap) {
    auto found = jobs_.find(id);
    if (found == jobs_.end()) return;
    if (!Current(found->second->source)) return Finish(id, Status::kCancelled);
    if (!bitmap) return Finish(id, Status::kFailed);
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE, {base::TaskPriority::USER_VISIBLE},
        base::BindOnce(&Normalize, std::move(*bitmap)),
        base::BindOnce(&Impl::PreviewReady, weak_factory_.GetWeakPtr(), id));
  }

  void PreviewReady(uint64_t id, SkBitmap bitmap) {
    auto found = jobs_.find(id);
    if (found == jobs_.end()) return;
    Job& job = *found->second;
    if (!ViewMatches(job.source, job.points, job.scale)) return Finish(id, Status::kCancelled);
    if (bitmap.drawsNothing() ||
        !ValidBitmap(bitmap.width(), bitmap.height(), bitmap.rowBytes(), bitmap.computeByteSize())) {
      return Finish(id, Status::kFailed);
    }
    job.preview = std::move(bitmap);
    if (!job.geometry.empty()) return ReadPreviewGeometry(id, 2);
    PublishPreview(id);
  }

  void PublishPreview(uint64_t id) {
    Job& job = *jobs_.at(id);
    auto frame = std::make_shared<Frame>();
    frame->source = job.source;
    frame->bitmap = job.preview;
    frame->points = job.points;
    frame->scale = job.scale;
    frame->geometry = std::move(job.geometry);
    frames_[id] = frame;
    Image image;
    image.frame = id;
    image.bitmap = frame->bitmap;
    image.points = frame->points;
    Finish(id, Status::kOk, std::move(image));
  }

  bool PinnedCurrent(const Job& job) const {
    if (!job.pinned || !ViewMatches(job.source, job.pinned->points, job.pinned->scale)) return false;
    for (const auto& [id, frame] : frames_) {
      if (frame == job.pinned) return true;
    }
    return false;
  }

  bool CaptureBlocks(std::string key, uint64_t frame_id, float x, float y,
                     float backing, base::TimeDelta timeout, BlocksDone done) {
    DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
    auto found = frames_.find(frame_id);
    if (found == frames_.end() || found->second->source.key != key || !done ||
        !std::isfinite(x) || !std::isfinite(y) || !std::isfinite(backing) ||
        x < 0 || y < 0 || backing <= 0 || backing > 16 ||
        timeout <= base::TimeDelta() || timeout > base::Seconds(1)) return false;
    auto frame = found->second;
    const float lease_backing = frame->bitmap.width() / frame->points.width();
    if (x > frame->points.width() || y > frame->points.height() ||
        std::abs(backing - lease_backing) > 0.0001f) return false;
    const uint64_t id = Start(frame->source, Done(), std::move(done), timeout);
    if (!id) return false;
    Job& job = *jobs_[id];
    job.pinned = frame;
    if (!PinnedCurrent(job)) {
      PostBlocksFailure(id, Status::kCancelled, "capture frame is stale");
      return true;
    }
    if (frame->geometry.empty()) {
      PostBlocksFailure(id, Status::kFailed, "capture geometry unavailable");
      return true;
    }
    base::ListValue args;
    args.Append(frame->geometry);
    args.Append(static_cast<double>(x));
    args.Append(static_cast<double>(y));
    args.Append(static_cast<double>(backing));
    const auto json = base::WriteJson(args);
    if (!json) {
      PostBlocksFailure(id, Status::kFailed, "capture query unavailable");
      return true;
    }
    frame->source.document.AsRenderFrameHostIfValid()->ExecuteJavaScriptInIsolatedWorld(
        base::UTF8ToUTF16(std::string("(") + kBlockQueryScript + ")(..." + *json + ")"),
        base::BindOnce(&Impl::BlocksReady, weak_factory_.GetWeakPtr(), id),
        ISOLATED_WORLD_ID_CHROME_INTERNAL);
    return true;
  }

  void PostBlocksFailure(uint64_t id, Status status, std::string error) {
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&Impl::FinishBlocks, weak_factory_.GetWeakPtr(),
                                  id, status, std::move(error)));
  }

  void BlocksReady(uint64_t id, base::Value result) {
    auto found = jobs_.find(id);
    if (found == jobs_.end()) return;
    Job& job = *found->second;
    if (!PinnedCurrent(job)) return FinishBlocks(id, Status::kCancelled, "capture frame is stale");
    const auto* response = result.GetIfDict();
    if (response && response->FindBool("stale").value_or(false)) {
      return FinishBlocks(id, Status::kCancelled, "capture geometry changed");
    }
    const auto* blocks = response ? response->FindDict("blocks") : nullptr;
    if (!blocks || !ValidBlocks(*blocks, job.pinned->points)) {
      return FinishBlocks(id, Status::kFailed, "invalid capture blocks");
    }
    job.blocks.Set("candidates", blocks->FindList("candidates")->Clone());
    job.blocks.Set("best", *blocks->FindInt("best"));
    job.source.document.AsRenderFrameHostIfValid()->ExecuteJavaScriptInIsolatedWorld(
        base::UTF8ToUTF16(std::string("(") + kGeometryScript + ")()"),
        base::BindOnce(&Impl::BlocksGeometryReady, weak_factory_.GetWeakPtr(), id),
        ISOLATED_WORLD_ID_CHROME_INTERNAL);
  }

  void BlocksGeometryReady(uint64_t id, base::Value result) {
    auto found = jobs_.find(id);
    if (found == jobs_.end()) return;
    Job& job = *found->second;
    const auto geometry = Geometry(result);
    if (!PinnedCurrent(job) || !geometry || *geometry != job.pinned->geometry) {
      return FinishBlocks(id, Status::kCancelled, "capture geometry changed");
    }
    FinishBlocks(id, Status::kOk, std::string());
  }

  void FinishBlocks(uint64_t id, Status status, std::string error) {
    auto found = jobs_.find(id);
    if (found == jobs_.end()) return;
    if (!error.empty()) found->second->blocks.Set("error", std::move(error));
    Finish(id, status);
  }

  bool CopyArea(uint64_t frame_id, const gfx::RectF& pixels, const gfx::SizeF& points, Done done) {
    DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
    auto found = frames_.find(frame_id);
    if (found == frames_.end() || !Current(found->second->source) ||
        !ValidPoints(points.width(), points.height())) return false;
    auto frame = found->second;
    const auto area = CropArea(pixels.x(), pixels.y(), pixels.width(), pixels.height(),
                               frame->bitmap.width(), frame->bitmap.height());
    if (!area) return false;
    const uint64_t id = Start(frame->source, std::move(done));
    if (!id) return false;
    jobs_[id]->pinned = frame;
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE, {base::TaskPriority::USER_VISIBLE},
        base::BindOnce(&Encode, frame->bitmap,
                       gfx::Rect(area->x, area->y, area->width, area->height), points),
        base::BindOnce(&Impl::Encoded, weak_factory_.GetWeakPtr(), id));
    return true;
  }

  void Encoded(uint64_t id, Image image) {
    auto found = jobs_.find(id);
    if (found == jobs_.end()) return;
    if (!Current(found->second->source)) return Finish(id, Status::kCancelled);
    if (image.bitmap.drawsNothing() || image.png.empty() ||
        image.png.size() > kMaxEncodedBytes || !clipboard_) return Finish(id, Status::kFailed);
    if (!clipboard_.Run(image.bitmap, image.points)) return Finish(id, Status::kFailed);
    Finish(id, Status::kOk, std::move(image));
  }

  bool CopyFullPage(std::string key, uint64_t attempt, Done done) {
    DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
    if (!attempt || attempts_.contains(attempt)) return false;
    auto source = SourceFor(std::move(key));
    if (!source) return false;
    const uint64_t id = Start(std::move(*source), std::move(done));
    if (!id) return false;
    attempts_.insert(attempt);
    Job& job = *jobs_[id];
    job.attempt = attempt;
    job.agent = content::DevToolsAgentHost::GetOrCreateFor(job.source.contents.get());
    if (!job.agent || !job.agent->AttachClient(&job)) {
      job.agent = nullptr;
      Finish(id, Status::kFailed);
      return true;
    }
    job.phase = 1;
    job.Send(1, "Page.getLayoutMetrics", base::DictValue());
    return true;
  }

  void ProtocolReply(uint64_t id, base::DictValue reply) {
    auto found = jobs_.find(id);
    if (found == jobs_.end()) return;
    Job& job = *found->second;
    if (!Current(job.source)) return Finish(id, Status::kCancelled);
    const auto request = reply.FindInt("id");
    const auto* result = reply.FindDict("result");
    if (!request || *request != job.phase || !result || reply.contains("error")) {
      return Finish(id, Status::kFailed);
    }
    if (job.phase == 1) {
      const auto* size = result->FindDict("cssContentSize");
      if (!size) size = result->FindDict("contentSize");
      const double width = size ? size->FindDouble("width").value_or(0) : 0;
      const double height = size ? size->FindDouble("height").value_or(0) : 0;
      auto* view = job.source.contents->GetRenderWidgetHostView();
      const double scale = view ? view->GetDeviceScaleFactor() : 1.0;
      const double pixels_w = std::ceil(width * scale);
      const double pixels_h = std::ceil(height * scale);
      if (!std::isfinite(scale) || scale <= 0 ||
          !ValidPoints(width, height) || !std::isfinite(pixels_w) ||
          !std::isfinite(pixels_h) || pixels_w > kMaxDimension || pixels_h > kMaxDimension ||
          !ValidDimensions(static_cast<int>(pixels_w), static_cast<int>(pixels_h))) {
        return Finish(id, Status::kFailed);
      }
      job.points = gfx::SizeF(width, height);
      base::DictValue clip;
      clip.Set("x", 0);
      clip.Set("y", 0);
      clip.Set("width", width);
      clip.Set("height", height);
      clip.Set("scale", 1);
      base::DictValue params;
      params.Set("format", "png");
      params.Set("captureBeyondViewport", true);
      params.Set("fromSurface", true);
      params.Set("clip", std::move(clip));
      job.phase = 2;
      job.Send(2, "Page.captureScreenshot", std::move(params));
      return;
    }
    const auto* data = result->FindString("data");
    if (!data || data->size() > (kMaxEncodedBytes + 2) / 3 * 4) {
      return Finish(id, Status::kFailed);
    }
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE, {base::TaskPriority::USER_VISIBLE},
        base::BindOnce(&Decode, *data, job.points),
        base::BindOnce(&Impl::Encoded, weak_factory_.GetWeakPtr(), id));
  }

  void ReleaseFrame(uint64_t id) {
    auto node = frames_.extract(id);
    if (node.empty()) return;
    std::vector<uint64_t> ids;
    for (const auto& [job_id, job] : jobs_) {
      if (job->blocks_done && job->pinned == node.mapped()) ids.push_back(job_id);
    }
    for (uint64_t job_id : ids) Finish(job_id, Status::kCancelled);
  }

  void CancelFullPage(uint64_t attempt) {
    for (const auto& [id, job] : jobs_) {
      if (job->attempt == attempt) {
        Finish(id, Status::kCancelled);
        return;
      }
    }
  }

  void Invalidate(content::WebContents* contents) {
    std::erase_if(frames_, [contents](const auto& item) {
      return item.second->source.contents.get() == contents;
    });
    std::vector<uint64_t> ids;
    for (const auto& [id, job] : jobs_) {
      if (job->source.contents.get() == contents) ids.push_back(id);
    }
    for (uint64_t id : ids) Finish(id, Status::kCancelled);
  }

  void ScheduleWatchRemoval() {
    if (watch_removal_scheduled_) return;
    watch_removal_scheduled_ = true;
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&Impl::RemoveGoneWatches, weak_factory_.GetWeakPtr()));
  }

  void RemoveGoneWatches() {
    watch_removal_scheduled_ = false;
    std::erase_if(watches_, [](const auto& item) { return item.second->Gone(); });
  }

  void TimedOut(uint64_t id) {
    auto found = jobs_.find(id);
    if (found == jobs_.end()) return;
    if (found->second->blocks_done) return FinishBlocks(id, Status::kFailed, "timed out");
    Finish(id, Status::kFailed);
  }

  void Finish(uint64_t id, Status status, Image image = Image()) {
    auto node = jobs_.extract(id);
    if (node.empty()) return;
    Done done = std::move(node.mapped()->done);
    BlocksDone blocks_done = std::move(node.mapped()->blocks_done);
    base::DictValue blocks = std::move(node.mapped()->blocks);
    if (blocks_done && status != Status::kOk) {
      const auto* error = blocks.FindString("error");
      const std::string message = error ? *error :
          (status == Status::kCancelled ? "capture cancelled" : "capture failed");
      blocks.clear();
      blocks.Set("error", message);
    }
    if (node.mapped()->attempt) attempts_.erase(node.mapped()->attempt);
    node.mapped().reset();
    if (done) std::move(done).Run(status, std::move(image));
    if (blocks_done) std::move(blocks_done).Run(status, std::move(blocks));
  }

  void Stop() {
    if (stopped_) return;
    stopped_ = true;
    std::vector<uint64_t> ids;
    for (const auto& [id, job] : jobs_) ids.push_back(id);
    for (uint64_t id : ids) Finish(id, Status::kCancelled);
    frames_.clear();
    watches_.clear();
    weak_factory_.InvalidateWeakPtrs();
  }

 private:
  const Lookup lookup_;
  const Clipboard clipboard_;
  bool stopped_ = false;
  bool watch_removal_scheduled_ = false;
  uint64_t next_id_ = 0;
  std::map<uint64_t, std::shared_ptr<Frame>> frames_;
  std::map<uint64_t, std::unique_ptr<Job>> jobs_;
  std::map<content::WebContents*, std::unique_ptr<Watch>> watches_;
  std::set<uint64_t> attempts_;
  base::WeakPtrFactory<Impl> weak_factory_{this};
};

Service::Service(Lookup lookup, Clipboard clipboard)
    : impl_(std::make_unique<Impl>(std::move(lookup), std::move(clipboard))) {}
Service::~Service() = default;
bool Service::TakeFrame(std::string key, Done done) {
  return impl_->TakeFrame(std::move(key), std::move(done));
}
bool Service::CaptureBlocks(std::string key, uint64_t frame, float x, float y,
                            float backing, base::TimeDelta timeout, BlocksDone done) {
  return impl_->CaptureBlocks(std::move(key), frame, x, y, backing, timeout, std::move(done));
}
bool Service::CopyArea(uint64_t frame, const gfx::RectF& pixels, const gfx::SizeF& points, Done done) {
  return impl_->CopyArea(frame, pixels, points, std::move(done));
}
void Service::ReleaseFrame(uint64_t frame) { impl_->ReleaseFrame(frame); }
bool Service::CopyFullPage(std::string key, uint64_t attempt, Done done) {
  return impl_->CopyFullPage(std::move(key), attempt, std::move(done));
}
void Service::CancelFullPage(uint64_t attempt) { impl_->CancelFullPage(attempt); }
void Service::Stop() { impl_->Stop(); }

}
