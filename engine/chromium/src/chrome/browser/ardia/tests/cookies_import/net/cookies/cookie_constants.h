#pragma once
namespace net {
enum class CookieSameSite { UNSPECIFIED = -1, NO_RESTRICTION = 0, LAX_MODE = 1, STRICT_MODE = 2 };
enum CookiePriority { COOKIE_PRIORITY_LOW = 0, COOKIE_PRIORITY_MEDIUM = 1, COOKIE_PRIORITY_HIGH = 2 };
}
