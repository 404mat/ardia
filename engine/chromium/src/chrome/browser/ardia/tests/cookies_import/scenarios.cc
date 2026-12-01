#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <utility>
#include <vector>

#include "chrome/browser/ardia/ac_engine.h"

void ac_cookies_import(ardia::Call& call);

namespace {

using net::CanonicalCookie;
using net::CookieSameSite;

int failures = 0;

void Expect(bool ok, const std::string& scenario, const std::string& what) {
  if (!ok) {
    ++failures;
    std::printf("FAIL %s: %s\n", scenario.c_str(), what.c_str());
  }
}

constexpr double kChromiumCreated = 1'000'000'000'000.0;
constexpr double kWebKitCreated = 1'500'000'000'000.0;

CanonicalCookie Chromium(std::string name,
                         std::string value,
                         std::string domain,
                         CookieSameSite same_site,
                         bool secure = true) {
  const base::Time created = base::Time::FromMillisecondsSinceUnixEpoch(kChromiumCreated);
  CanonicalCookie::Fields fields;
  fields.name = std::move(name);
  fields.value = std::move(value);
  fields.domain = std::move(domain);
  fields.creation = created;
  fields.last_access = created;
  fields.last_update = created;
  fields.secure = secure;
  fields.same_site = same_site;
  return CanonicalCookie(std::move(fields));
}

base::DictValue WebKit(std::string name,
                       std::string value,
                       std::string domain,
                       std::string same_site,
                       bool secure = true) {
  return base::DictValue()
      .Set("name", std::move(name))
      .Set("value", std::move(value))
      .Set("domain", std::move(domain))
      .Set("path", std::string("/"))
      .Set("secure", secure)
      .Set("httpOnly", false)
      .Set("sameSite", std::move(same_site))
      .Set("sourceScheme", std::string(secure ? "secure" : "nonSecure"))
      .Set("created", kWebKitCreated);
}

struct Carry {
  ardia::Outcome outcome;
  std::vector<CanonicalCookie> after;
  int sets = 0;
};

template <typename... Entry>
base::ListValue Entries(Entry... entries) {
  base::ListValue list;
  (list.Append(base::Value(std::move(entries))), ...);
  return list;
}

Carry CarryBack(std::vector<CanonicalCookie> chromium, base::ListValue list) {
  Profile profile;
  network::mojom::CookieManager& manager = profile.partition.cookie_manager;
  manager.cookies = std::move(chromium);
  Carry carry;
  {
    ardia::Call call(&profile, base::DictValue().Set("cookies", std::move(list)).Set("replaceOlder", true),
                     &carry.outcome);
    ac_cookies_import(call);
  }
  carry.after = manager.cookies;
  carry.sets = manager.sets;
  return carry;
}

const CanonicalCookie* Find(const Carry& carry, const std::string& name) {
  for (const CanonicalCookie& cookie : carry.after) {
    if (cookie.Name() == name) return &cookie;
  }
  return nullptr;
}

int Count(const Carry& carry, const char* key) {
  return carry.outcome.result.FindInt(key).value_or(-1);
}

void ExpectCookie(const Carry& carry,
                  const std::string& scenario,
                  const std::string& name,
                  const std::string& value,
                  const std::string& domain,
                  CookieSameSite same_site) {
  const auto held = std::ranges::count_if(carry.after, [&](const CanonicalCookie& c) { return c.Name() == name; });
  Expect(held == 1, scenario, "Chromium holds one " + name + ", holds " + std::to_string(held));
  const CanonicalCookie* cookie = Find(carry, name);
  Expect(cookie != nullptr, scenario, name + " is in Chromium");
  if (!cookie) return;
  Expect(cookie->Value() == value, scenario, name + " has value " + value + ", has " + cookie->Value());
  Expect(cookie->Domain() == domain, scenario, name + " has domain " + domain + ", has " + cookie->Domain());
  Expect(cookie->SameSite() == same_site, scenario,
         name + " has SameSite " + std::to_string(static_cast<int>(same_site)) + ", has " +
             std::to_string(static_cast<int>(cookie->SameSite())));
}

void WebKitsMissingNoneKeepsChromiumsNone() {
  const std::string scenario = "SameSite=None host-only cookie WebKit carries back as unspecified";
  Carry carry = CarryBack({Chromium("sid", "c1", "example.com", CookieSameSite::NO_RESTRICTION)},
                          Entries(WebKit("sid", "w2", "example.com", "unspecified")));
  ExpectCookie(carry, scenario, "sid", "w2", "example.com", CookieSameSite::NO_RESTRICTION);
  Expect(!Find(carry, "sid") || !Find(carry, "sid")->IncludedOn("sub.example.com"), scenario,
         "sid isn't sent to sub.example.com");
  Expect(Count(carry, "replaced") == 1, scenario, "one cookie replaced");
  Expect(Count(carry, "sameSiteKept") == 1, scenario, "one cookie kept Chromium's SameSite");
}

void LaxASiteSetInWebKitGoesThrough() {
  const std::string scenario = "unspecified cookie a WebKit page rotated with an explicit SameSite=Lax";
  Carry carry = CarryBack({Chromium("pref", "c1", "example.com", CookieSameSite::UNSPECIFIED)},
                          Entries(WebKit("pref", "w2", "example.com", "lax")));
  ExpectCookie(carry, scenario, "pref", "w2", "example.com", CookieSameSite::LAX_MODE);
  Expect(Count(carry, "sameSiteKept") == 0, scenario, "none kept Chromium's SameSite");
}

void DomainCookieStaysADomainCookie() {
  const std::string scenario = "SameSite=None domain cookie";
  Carry carry = CarryBack({Chromium("dom", "c1", ".example.com", CookieSameSite::NO_RESTRICTION)},
                          Entries(WebKit("dom", "w2", ".example.com", "unspecified")));
  ExpectCookie(carry, scenario, "dom", "w2", ".example.com", CookieSameSite::NO_RESTRICTION);
  Expect(!Find(carry, "dom") || Find(carry, "dom")->IncludedOn("sub.example.com"), scenario,
         "dom is still sent to sub.example.com");
}

void SameSiteAloneIsNoChange() {
  const std::string scenario = "same value, only WebKit's reading of SameSite differs";
  Carry carry = CarryBack({Chromium("sid", "c1", "example.com", CookieSameSite::NO_RESTRICTION)},
                          Entries(WebKit("sid", "c1", "example.com", "unspecified")));
  ExpectCookie(carry, scenario, "sid", "c1", "example.com", CookieSameSite::NO_RESTRICTION);
  Expect(carry.sets == 0, scenario, "nothing is written, wrote " + std::to_string(carry.sets));
  Expect(Count(carry, "existing") == 1, scenario, "it counts as existing");
  Expect(Count(carry, "replaced") == 0, scenario, "none replaced");
}

void WhatWebKitCanTellGoesThrough() {
  const std::string scenario = "SameSite WebKit holds on its own";
  Carry carry = CarryBack(
      {Chromium("strict", "c1", "example.com", CookieSameSite::LAX_MODE),
       Chromium("lax", "c1", "example.com", CookieSameSite::NO_RESTRICTION),
       Chromium("insecure", "c1", "example.com", CookieSameSite::NO_RESTRICTION, false),
       Chromium("explicit", "c1", "example.com", CookieSameSite::LAX_MODE)},
      Entries(WebKit("strict", "w2", "example.com", "strict"), WebKit("lax", "w2", "example.com", "lax"),
       WebKit("insecure", "w2", "example.com", "unspecified", false), WebKit("explicit", "w2", "example.com", "lax")));
  ExpectCookie(carry, scenario, "strict", "w2", "example.com", CookieSameSite::STRICT_MODE);
  ExpectCookie(carry, scenario, "lax", "w2", "example.com", CookieSameSite::LAX_MODE);
  ExpectCookie(carry, scenario, "insecure", "w2", "example.com", CookieSameSite::UNSPECIFIED);
  ExpectCookie(carry, scenario, "explicit", "w2", "example.com", CookieSameSite::LAX_MODE);
  Expect(Count(carry, "replaced") == 4, scenario, "four replaced");
  Expect(Count(carry, "sameSiteKept") == 0, scenario, "none kept Chromium's SameSite");
}

void NewCookieKeepsWebKitsSameSite() {
  const std::string scenario = "a cookie Chromium doesn't have";
  Carry carry = CarryBack({}, Entries(WebKit("fresh", "w2", "example.com", "unspecified")));
  ExpectCookie(carry, scenario, "fresh", "w2", "example.com", CookieSameSite::UNSPECIFIED);
  Expect(Count(carry, "imported") == 1, scenario, "one imported");
}

void RejectedWriteCountsNothingKept() {
  const std::string scenario = "Chromium refuses the write";
  Profile profile;
  network::mojom::CookieManager& manager = profile.partition.cookie_manager;
  manager.cookies = {Chromium("sid", "c1", "example.com", CookieSameSite::NO_RESTRICTION)};
  manager.reject_all = true;
  base::ListValue list = Entries(WebKit("sid", "w2", "example.com", "unspecified"));
  ardia::Outcome outcome;
  {
    ardia::Call call(&profile, base::DictValue().Set("cookies", std::move(list)).Set("replaceOlder", true), &outcome);
    ac_cookies_import(call);
  }
  Expect(outcome.result.FindInt("rejected").value_or(-1) == 1, scenario, "one rejected");
  Expect(outcome.result.FindInt("sameSiteKept").value_or(-1) == 0, scenario, "none counted as kept");
}

}

int main() {
  WebKitsMissingNoneKeepsChromiumsNone();
  LaxASiteSetInWebKitGoesThrough();
  DomainCookieStaysADomainCookie();
  SameSiteAloneIsNoChange();
  WhatWebKitCanTellGoesThrough();
  NewCookieKeepsWebKitsSameSite();
  RejectedWriteCountsNothingKept();
  if (failures) {
    std::printf("%d failures\n", failures);
    return 1;
  }
  std::puts("cookies import scenarios passed");
  return 0;
}
