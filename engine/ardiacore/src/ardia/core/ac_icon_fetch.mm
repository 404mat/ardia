#import "ardia/core/public/ArdiaCore.h"

#include <algorithm>
#include <array>
#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "base/containers/span.h"
#include "base/functional/bind.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "base/strings/sys_string_conversions.h"
#include "base/time/time.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_observer.h"
#include "content/public/browser/storage_partition.h"
#include "net/base/data_url.h"
#include "net/base/ip_address.h"
#include "net/base/load_flags.h"
#include "net/base/net_errors.h"
#include "net/http/http_response_headers.h"
#include "net/traffic_annotation/network_traffic_annotation.h"
#include "net/url_request/redirect_info.h"
#include "ardia/core/ac_icon_policy.h"
#include "ardia/core/ac_safe_png.h"
#include "ardia/core/ardiacore_internal.h"
#include "services/data_decoder/public/cpp/decode_image.h"
#include "services/data_decoder/public/mojom/image_decoder.mojom.h"
#include "services/network/public/cpp/resource_request.h"
#include "services/network/public/cpp/shared_url_loader_factory.h"
#include "services/network/public/cpp/simple_url_loader.h"
#include "services/network/public/mojom/client_security_state.mojom.h"
#include "services/network/public/mojom/ip_address_space.mojom.h"
#include "services/network/public/mojom/url_loader_factory.mojom.h"
#include "services/network/public/mojom/url_response_head.mojom.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/gfx/geometry/size.h"
#include "url/gurl.h"
#include "url/url_constants.h"

namespace {

namespace icon_rules = ardiacore::icon_policy;

constexpr base::TimeDelta kTimeout = base::Seconds(30);
constexpr uint64_t kMaxDecodedBytes = 4ull * 1024 * 1024;

constexpr net::NetworkTrafficAnnotationTag kTrafficAnnotation =
    net::DefineNetworkTrafficAnnotation("ardia_icon_fetch", R"(
      semantics {
        sender: "Ardia favicons"
        description:
          "Downloads the favicon of a page the browser shows without a live "
          "tab (a restored or unloaded tab, a bookmark, a history entry)."
        trigger: "The sidebar, bookmarks or history list a page with no icon."
        data:
          "None: no cookies, HTTP authentication or client certificates are "
          "sent, no proxy is used, and only public addresses are contacted."
        destination: WEBSITE
      }
      policy {
        cookies_allowed: NO
        setting: "None."
        policy_exception_justification: "Not implemented."
      })");

bool PublicAddress(const net::IPAddress& address) {
  if (address.IsIPv4()) {
    std::array<uint8_t, 4> bytes;
    std::copy_n(address.bytes().data(), bytes.size(), bytes.begin());
    return icon_rules::PublicIPv4(bytes);
  }
  if (address.IsIPv6()) {
    std::array<uint8_t, 16> bytes;
    std::copy_n(address.bytes().data(), bytes.size(), bytes.begin());
    return icon_rules::PublicIPv6(bytes);
  }
  return false;
}

bool NetworkURLAllowed(const GURL& url) {
  if (!url.is_valid() ||
      !icon_rules::NetworkSchemeAllowed(url.scheme(), url.has_username(),
                                    url.has_password())) {
    return false;
  }
  if (url.HostIsIPAddress()) {
    net::IPAddress address;
    return address.AssignFromIPLiteral(url.HostNoBracketsPiece()) &&
           PublicAddress(address);
  }
  return !icon_rules::LocalHostName(url.host());
}

bool EndpointAllowed(const network::mojom::URLResponseHead& head) {
  if (!head.proxy_chain.is_direct()) {
    return false;
  }
  const net::IPAddress& address = head.remote_endpoint.address();
  return address.IsValid() && PublicAddress(address);
}

class IconFetch : public ProfileObserver {
 public:
  using Completion = ArdiaCoreImageCompletion;

  static void Start(Profile* profile,
                    const GURL& url,
                    int pixels,
                    Completion completion) {
    IconFetch* fetch = new IconFetch(profile, pixels, completion);
    if (url.SchemeIs(url::kDataScheme)) {
      fetch->DecodeDataURL(url);
    } else {
      fetch->Load(profile, url);
    }
  }

  IconFetch(const IconFetch&) = delete;
  IconFetch& operator=(const IconFetch&) = delete;

 private:
  IconFetch(Profile* profile, int pixels, Completion completion)
      : pixels_(pixels), completion_(completion) {
    observation_.Observe(profile);
  }
  ~IconFetch() override = default;

  void Load(Profile* profile, const GURL& url) {
    auto request = std::make_unique<network::ResourceRequest>();
    request->url = url;
    request->method = "GET";
    request->credentials_mode =
        network::mojom::CredentialsMode::kOmitBug_775438_Workaround;
    request->destination = network::mojom::RequestDestination::kImage;
    request->load_flags = net::LOAD_DISABLE_CACHE | net::LOAD_BYPASS_PROXY;
    request->trusted_params = network::ResourceRequest::TrustedParams();
    auto security = network::mojom::ClientSecurityState::New();
    security->is_web_secure_context = false;
    security->ip_address_space = network::mojom::IPAddressSpace::kPublic;
    security->local_network_access_request_policy =
        network::mojom::LocalNetworkAccessRequestPolicy::kBlock;
    request->trusted_params->client_security_state = std::move(security);
    loader_ = network::SimpleURLLoader::Create(std::move(request),
                                               kTrafficAnnotation);
    loader_->SetURLLoaderFactoryOptions(
        network::mojom::kURLLoadOptionBlockLocalRequest);
    loader_->SetTimeoutDuration(kTimeout);
    loader_->SetOnRedirectCallback(base::BindRepeating(
        &IconFetch::OnRedirect, weak_factory_.GetWeakPtr()));
    loader_->SetOnResponseStartedCallback(base::BindOnce(
        &IconFetch::OnResponseStarted, weak_factory_.GetWeakPtr()));
    loader_->DownloadToString(
        profile->GetDefaultStoragePartition()
            ->GetURLLoaderFactoryForBrowserProcess()
            .get(),
        base::BindOnce(&IconFetch::OnLoaded, weak_factory_.GetWeakPtr()),
        icon_rules::kMaxIconBytes);
  }

  void OnRedirect(const GURL& url_before_redirect,
                  const net::RedirectInfo& redirect_info,
                  const network::mojom::URLResponseHead& head,
                  std::vector<std::string>* removed_headers) {
    if (!NetworkURLAllowed(redirect_info.new_url) || !EndpointAllowed(head)) {
      Finish(std::nullopt);
    }
  }

  void OnResponseStarted(const GURL& final_url,
                         const network::mojom::URLResponseHead& head) {
    if (!NetworkURLAllowed(final_url) || !EndpointAllowed(head)) {
      Finish(std::nullopt);
    }
  }

  void OnLoaded(std::optional<std::string> body) {
    const network::mojom::URLResponseHead* head = loader_->ResponseInfo();
    const bool ok = loader_->NetError() == net::OK && body && head &&
                    head->headers && head->headers->response_code() == 200 &&
                    body->size() <= icon_rules::kMaxIconBytes &&
                    icon_rules::IconBodyLooksRaster(*body);
    if (!ok) {
      return Finish(std::nullopt);
    }
    loader_.reset();
    Decode(*body);
  }

  void DecodeDataURL(const GURL& url) {
    std::string mime_type;
    std::string charset;
    std::string data;
    if (!net::DataURL::Parse(url, &mime_type, &charset, &data) ||
        !icon_rules::RasterMimeType(mime_type) || data.empty() ||
        data.size() > icon_rules::kMaxIconBytes ||
        !icon_rules::IconBodyLooksRaster(data)) {
      return Finish(std::nullopt);
    }
    Decode(data);
  }

  void Decode(std::string_view body) {
    data_decoder::DecodeImageIsolated(
        base::as_byte_span(body), data_decoder::mojom::ImageCodec::kDefault,
        true, kMaxDecodedBytes, gfx::Size(pixels_, pixels_),
        base::BindOnce(&IconFetch::OnDecoded, weak_factory_.GetWeakPtr()));
  }

  void OnDecoded(const SkBitmap& bitmap) {
    Finish(ardiacore::EncodeSafePNG(bitmap, pixels_));
  }

  void OnProfileWillBeDestroyed(Profile* profile) override {
    Finish(std::nullopt);
  }

  void Finish(std::optional<ardiacore::SafePNG> png) {
    Completion completion = completion_;
    completion_ = nil;
    delete this;
    if (completion) {
      ardiacore::DeliverSafePNG(std::move(png), completion);
    }
  }

  const int pixels_;
  Completion completion_;
  std::unique_ptr<network::SimpleURLLoader> loader_;
  base::ScopedObservation<Profile, ProfileObserver> observation_{this};
  base::WeakPtrFactory<IconFetch> weak_factory_{this};
};

}

@implementation ArdiaCoreProfile (Icons)

- (void)fetchIcon:(NSString*)url
        maxPixels:(NSInteger)maxPixels
       completion:(ArdiaCoreImageCompletion)completion {
  Profile* profile = self.chromeProfile;
  const int pixels = icon_rules::ClampPixels(maxPixels);
  const std::optional<GURL> target = ardiacore::BoundedImageURL(url);
  const bool allowed = target && (target->SchemeIs(url::kDataScheme)
                                      ? target->is_valid()
                                      : NetworkURLAllowed(*target));
  if (!profile || ardiacore::IsProfileDying(profile) || !pixels || !allowed) {
    ardiacore::DeliverSafePNG(std::nullopt, completion);
    return;
  }
  IconFetch::Start(profile, *target, pixels, completion);
}

@end
