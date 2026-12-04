#include "ardia/win/icon_fetch.h"

#include <algorithm>
#include <cmath>
#include <memory>
#include <optional>
#include <string>
#include <utility>

#include "base/base64.h"
#include "base/functional/bind.h"
#include "base/scoped_observation.h"
#include "base/time/time.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_observer.h"
#include "content/public/browser/storage_partition.h"
#include "net/base/mime_sniffer.h"
#include "net/base/net_errors.h"
#include "net/http/http_response_headers.h"
#include "net/traffic_annotation/network_traffic_annotation.h"
#include "services/network/public/cpp/resource_request.h"
#include "services/network/public/cpp/shared_url_loader_factory.h"
#include "services/network/public/cpp/simple_url_loader.h"
#include "services/network/public/mojom/url_response_head.mojom.h"
#include "url/gurl.h"

namespace ardia_win {

namespace {

constexpr net::NetworkTrafficAnnotationTag kIconTraffic =
    net::DefineNetworkTrafficAnnotation("ardia_windows_icon_fetch", R"(
      semantics {
        sender: "Ardia favicons"
        description: "Downloads an icon for a restored tab, bookmark or history entry."
        trigger: "The browser displays an entry with no cached favicon."
        data: "None. Cookies and credentials are omitted."
        destination: WEBSITE
      }
      policy {
        cookies_allowed: NO
        setting: "None."
        policy_exception_justification: "Not implemented."
      })");

class IconFetch : public ProfileObserver {
 public:
  IconFetch(Profile* profile, const GURL& url, size_t limit, ValueReply reply)
      : reply_(std::move(reply)) {
    observation_.Observe(profile);
    auto request = std::make_unique<network::ResourceRequest>();
    request->url = url;
    request->method = "GET";
    request->credentials_mode = network::mojom::CredentialsMode::kOmit;
    request->destination = network::mojom::RequestDestination::kImage;
    loader_ = network::SimpleURLLoader::Create(std::move(request), kIconTraffic);
    loader_->SetTimeoutDuration(base::Seconds(30));
    loader_->DownloadToString(
        profile->GetDefaultStoragePartition()->GetURLLoaderFactoryForBrowserProcess().get(),
        base::BindOnce(&IconFetch::Loaded, base::Unretained(this)), limit);
  }

  ~IconFetch() override = default;

  void OnProfileWillBeDestroyed(Profile*) override {
    Finish(std::nullopt);
  }

 private:
  void Loaded(std::optional<std::string> body) {
    auto* response = loader_->ResponseInfo();
    std::string mime;
    const bool image = body && !body->empty() && response &&
        (response->mime_type == "image/svg+xml" ||
         (net::SniffMimeTypeFromLocalData(*body, &mime) && mime.starts_with("image/")));
    const bool ok = loader_->NetError() == net::OK && image && response->headers &&
        response->headers->response_code() == 200;
    Finish(ok ? std::move(body) : std::nullopt);
  }

  void Finish(std::optional<std::string> body) {
    ValueReply reply = std::move(reply_);
    delete this;
    base::DictValue answer;
    answer.Set("bytes", body.has_value());
    if (body) {
      answer.Set("data", base::Base64Encode(*body));
    }
    std::move(reply).Run(base::Value(std::move(answer)));
  }

  ValueReply reply_;
  std::unique_ptr<network::SimpleURLLoader> loader_;
  base::ScopedObservation<Profile, ProfileObserver> observation_{this};
};

}

void FetchIcon(Profile* profile, const base::DictValue& args, ValueReply reply) {
  const auto* target = args.FindString("url");
  const GURL url(target ? *target : std::string());
  const double limit = args.FindDouble("maxBytes").value_or(0);
  if (!profile || profile->ShutdownStarted() || !url.SchemeIsHTTPOrHTTPS() ||
      !std::isfinite(limit) || limit < 1 || std::trunc(limit) != limit) {
    std::move(reply).Run(base::Value(Error("invalid icon request")));
    return;
  }
  new IconFetch(profile, url, static_cast<size_t>(std::min(limit, 4.0 * 1024 * 1024)), std::move(reply));
}

}
