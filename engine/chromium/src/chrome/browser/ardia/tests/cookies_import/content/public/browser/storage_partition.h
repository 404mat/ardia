#pragma once
#include "services/network/public/mojom/cookie_manager.mojom.h"
namespace content {
class StoragePartition {
 public:
  network::mojom::CookieManager* GetCookieManagerForBrowserProcess() { return &cookie_manager; }
  network::mojom::CookieManager cookie_manager;
};
}
