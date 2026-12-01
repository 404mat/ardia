#pragma once
#include "net/cookies/cookie_inclusion_status.h"
namespace net {
struct CookieAccessResult {
  CookieInclusionStatus status;
};
}
