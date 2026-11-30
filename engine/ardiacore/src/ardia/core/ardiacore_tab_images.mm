#import "ardia/core/public/ArdiaCore.h"

#include <algorithm>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "base/containers/flat_map.h"
#include "base/functional/bind.h"
#include "base/location.h"
#include "base/memory/weak_ptr.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/sys_string_conversions.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "content/public/browser/media_session.h"
#include "content/public/browser/page.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/weak_document_ptr.h"
#include "mojo/public/cpp/bindings/receiver.h"
#include "services/media_session/public/cpp/media_image.h"
#include "services/media_session/public/cpp/media_metadata.h"
#include "services/media_session/public/cpp/media_position.h"
#include "services/media_session/public/mojom/media_session.mojom.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/gfx/geometry/size.h"
#include "url/gurl.h"
#include "url/url_constants.h"
#include "ardia/core/ac_icon_policy.h"
#include "ardia/core/ac_safe_png.h"
#import "ardia/core/ardiacore_tab_internal.h"

namespace {

namespace icon_rules = ardiacore::icon_policy;

constexpr base::TimeDelta kTabImageTimeout = base::Seconds(10);

bool ShownFrameOf(content::WebContents* contents,
                  content::RenderFrameHost* frame) {
  return contents && frame &&
         content::WebContents::FromRenderFrameHost(frame) == contents &&
         frame->IsActive() && frame->IsRenderFrameLive() &&
         frame->GetMainFrame() == contents->GetPrimaryMainFrame();
}

content::RenderFrameHost* FrameFor(content::WebContents* contents,
                                   NSString* frameId) {
  content::RenderFrameHost* main = contents->GetPrimaryMainFrame();
  if (!frameId.length) {
    return ShownFrameOf(contents, main) ? main : nullptr;
  }
  if (frameId.length > 32) {
    return nullptr;
  }
  const std::string id = base::SysNSStringToUTF8(frameId);
  const size_t colon = id.find(':');
  int child = 0;
  int routing = 0;
  if (colon == std::string::npos ||
      !base::StringToInt(std::string_view(id).substr(0, colon), &child) ||
      !base::StringToInt(std::string_view(id).substr(colon + 1), &routing)) {
    return nullptr;
  }
  content::RenderFrameHost* frame =
      content::RenderFrameHost::FromID(child, routing);
  return ShownFrameOf(contents, frame) ? frame : nullptr;
}

bool PageImageURLAllowed(const GURL& url) {
  return url.is_valid() && !url.has_username() && !url.has_password() &&
         (url.SchemeIsHTTPOrHTTPS() || url.SchemeIs(url::kDataScheme));
}

class TabImageFetch : public content::WebContentsObserver {
 public:
  TabImageFetch(const TabImageFetch&) = delete;
  TabImageFetch& operator=(const TabImageFetch&) = delete;

 protected:
  TabImageFetch(content::WebContents* contents,
                content::RenderFrameHost* frame,
                int pixels,
                ArdiaCoreImageCompletion completion)
      : content::WebContentsObserver(contents),
        document_(frame->GetWeakDocumentPtr()),
        main_document_(contents->GetPrimaryMainFrame()->GetWeakDocumentPtr()),
        pixels_(pixels),
        completion_(completion) {
    timer_.Start(FROM_HERE, kTabImageTimeout,
                 base::BindOnce(&TabImageFetch::Fail, base::Unretained(this)));
  }
  ~TabImageFetch() override = default;

  bool DocumentStillShown() {
    content::RenderFrameHost* frame = document_.AsRenderFrameHostIfValid();
    content::RenderFrameHost* main = main_document_.AsRenderFrameHostIfValid();
    return frame && main && web_contents() &&
           main == web_contents()->GetPrimaryMainFrame() && frame->IsActive();
  }

  void FinishWithBitmap(const SkBitmap& bitmap) {
    if (!DocumentStillShown()) {
      return Fail();
    }
    Finish(ardiacore::EncodeSafePNG(bitmap, pixels_));
  }

  void Fail() { Finish(std::nullopt); }

  int pixels() const { return pixels_; }

 private:
  void PrimaryPageChanged(content::Page& page) override { Fail(); }
  void WebContentsDestroyed() override { Fail(); }

  void Finish(std::optional<ardiacore::SafePNG> png) {
    ArdiaCoreImageCompletion completion = completion_;
    completion_ = nil;
    delete this;
    if (completion) {
      ardiacore::DeliverSafePNG(std::move(png), completion);
    }
  }

  content::WeakDocumentPtr document_;
  content::WeakDocumentPtr main_document_;
  const int pixels_;
  ArdiaCoreImageCompletion completion_;
  base::OneShotTimer timer_;
};

class FrameImageFetch : public TabImageFetch {
 public:
  static void Start(content::WebContents* contents,
                    content::RenderFrameHost* frame,
                    const GURL& url,
                    int pixels,
                    ArdiaCoreImageCompletion completion) {
    FrameImageFetch* fetch =
        new FrameImageFetch(contents, frame, pixels, completion);
    contents->DownloadImageInFrame(
        frame->GetGlobalId(), url, false, gfx::Size(pixels, pixels),
        static_cast<uint32_t>(pixels), false,
        base::BindOnce(&FrameImageFetch::OnImages,
                       fetch->weak_factory_.GetWeakPtr()));
  }

 private:
  FrameImageFetch(content::WebContents* contents,
                  content::RenderFrameHost* frame,
                  int pixels,
                  ArdiaCoreImageCompletion completion)
      : TabImageFetch(contents, frame, pixels, completion) {}

  void OnImages(int id,
                int http_status_code,
                const GURL& image_url,
                const std::vector<SkBitmap>& bitmaps,
                const std::vector<gfx::Size>& sizes) {
    const SkBitmap* best = nullptr;
    for (const SkBitmap& bitmap : bitmaps) {
      if (bitmap.drawsNothing()) {
        continue;
      }
      if (!best || std::max(bitmap.width(), bitmap.height()) >
                       std::max(best->width(), best->height())) {
        best = &bitmap;
      }
    }
    if (!best) {
      return Fail();
    }
    FinishWithBitmap(*best);
  }

  base::WeakPtrFactory<FrameImageFetch> weak_factory_{this};
};

class MediaArtworkFetch : public TabImageFetch,
                          public media_session::mojom::MediaSessionObserver {
 public:
  static void Start(content::WebContents* contents,
                    const GURL& url,
                    int pixels,
                    ArdiaCoreImageCompletion completion) {
    MediaArtworkFetch* fetch =
        new MediaArtworkFetch(contents, url, pixels, completion);
    content::MediaSession::Get(contents)->AddObserver(
        fetch->receiver_.BindNewPipeAndPassRemote());
    fetch->receiver_.set_disconnect_handler(base::BindOnce(
        &MediaArtworkFetch::OnDisconnect, fetch->weak_factory_.GetWeakPtr()));
  }

 private:
  MediaArtworkFetch(content::WebContents* contents,
                    const GURL& url,
                    int pixels,
                    ArdiaCoreImageCompletion completion)
      : TabImageFetch(contents,
                      contents->GetPrimaryMainFrame(),
                      pixels,
                      completion),
        url_(url) {}

  const media_session::MediaImage* Declared(
      const base::flat_map<media_session::mojom::MediaSessionImageType,
                           std::vector<media_session::MediaImage>>& images) {
    const auto artwork =
        images.find(media_session::mojom::MediaSessionImageType::kArtwork);
    if (artwork == images.end()) {
      return nullptr;
    }
    for (const media_session::MediaImage& image : artwork->second) {
      if (image.src == url_) {
        return &image;
      }
    }
    return nullptr;
  }

  void MediaSessionImagesChanged(
      const base::flat_map<media_session::mojom::MediaSessionImageType,
                           std::vector<media_session::MediaImage>>& images)
      override {
    const media_session::MediaImage* image = Declared(images);
    if (requested_) {
      if (!image || !(*image == *requested_)) {
        Fail();
      }
      return;
    }
    if (!image) {
      return;
    }
    if (!web_contents() || !DocumentStillShown()) {
      return Fail();
    }
    content::MediaSession* session = content::MediaSession::Get(web_contents());
    content::RenderFrameHost* routed = session->GetRoutedFrame();
    if (!ShownFrameOf(web_contents(), routed)) {
      return Fail();
    }
    routed_document_ = routed->GetWeakDocumentPtr();
    requested_ = *image;
    session->GetMediaImageBitmap(
        *image, 0, pixels(),
        base::BindOnce(&MediaArtworkFetch::OnBitmap,
                       weak_factory_.GetWeakPtr()));
  }

  bool RoutedDocumentStillShown() {
    content::RenderFrameHost* routed =
        routed_document_.AsRenderFrameHostIfValid();
    return web_contents() && ShownFrameOf(web_contents(), routed) &&
           content::MediaSession::Get(web_contents())->GetRoutedFrame() ==
               routed;
  }

  void OnDisconnect() { Fail(); }

  void OnBitmap(const SkBitmap& bitmap) {
    if (bitmap.drawsNothing() || !RoutedDocumentStillShown()) {
      return Fail();
    }
    FinishWithBitmap(bitmap);
  }

  void MediaSessionInfoChanged(
      media_session::mojom::MediaSessionInfoPtr info) override {}
  void MediaSessionMetadataChanged(
      const std::optional<media_session::MediaMetadata>& metadata) override {}
  void MediaSessionActionsChanged(
      const std::vector<media_session::mojom::MediaSessionAction>& actions)
      override {}
  void MediaSessionPositionChanged(
      const std::optional<media_session::MediaPosition>& position) override {}

  const GURL url_;
  content::WeakDocumentPtr routed_document_;
  std::optional<media_session::MediaImage> requested_;
  mojo::Receiver<media_session::mojom::MediaSessionObserver> receiver_{this};
  base::WeakPtrFactory<MediaArtworkFetch> weak_factory_{this};
};

}

@interface ArdiaCoreFrameDocument ()
- (instancetype)initWithDocument:(content::WeakDocumentPtr)document;
- (content::RenderFrameHost*)frameIn:(content::WebContents*)contents;
@end

@implementation ArdiaCoreFrameDocument {
  content::WeakDocumentPtr _document;
}

- (instancetype)initWithDocument:(content::WeakDocumentPtr)document {
  if ((self = [super init])) {
    _document = document;
  }
  return self;
}

- (content::RenderFrameHost*)frameIn:(content::WebContents*)contents {
  content::RenderFrameHost* frame = _document.AsRenderFrameHostIfValid();
  return ShownFrameOf(contents, frame) ? frame : nullptr;
}

@end

@implementation ArdiaCoreTab (Images)

- (ArdiaCoreFrameDocument*)documentOfFrame:(NSString*)frameId {
  content::RenderFrameHost* frame =
      _contents ? FrameFor(_contents, frameId) : nullptr;
  return frame ? [[ArdiaCoreFrameDocument alloc]
                     initWithDocument:frame->GetWeakDocumentPtr()]
               : nil;
}

- (void)downloadImage:(NSString*)url
             document:(ArdiaCoreFrameDocument*)document
            maxPixels:(NSInteger)maxPixels
           completion:(ArdiaCoreImageCompletion)completion {
  const std::optional<GURL> target = ardiacore::BoundedImageURL(url);
  const int pixels = icon_rules::ClampPixels(maxPixels);
  content::RenderFrameHost* frame =
      _contents && [document isKindOfClass:ArdiaCoreFrameDocument.class]
          ? [document frameIn:_contents]
          : nullptr;
  if (!frame || !pixels || !target || !PageImageURLAllowed(*target)) {
    ardiacore::DeliverSafePNG(std::nullopt, completion);
    return;
  }
  FrameImageFetch::Start(_contents, frame, *target, pixels, completion);
}

- (void)fetchMediaArtwork:(NSString*)url
                maxPixels:(NSInteger)maxPixels
               completion:(ArdiaCoreImageCompletion)completion {
  const std::optional<GURL> target = ardiacore::BoundedImageURL(url);
  const int pixels = icon_rules::ClampPixels(maxPixels);
  if (!_contents || !pixels || !target || !PageImageURLAllowed(*target)) {
    ardiacore::DeliverSafePNG(std::nullopt, completion);
    return;
  }
  MediaArtworkFetch::Start(_contents, *target, pixels, completion);
}

@end
