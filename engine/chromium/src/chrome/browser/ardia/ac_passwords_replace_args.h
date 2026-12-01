#pragma once

#include <cstddef>
#include <map>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "components/password_manager/core/browser/password_manager_util.h"
#include "components/password_manager/core/browser/password_string.h"
#include "url/gurl.h"

namespace ardia {

inline constexpr size_t kMaxReplaceArgsBytes = 256 * 1024;
using PartialRevisions = std::map<std::string, password_manager::PasswordString>;

struct Login {
  std::string realm;
  GURL url;
  std::u16string username;
};

inline std::optional<Login> LoginAt(const std::string& origin, const std::string& username) {
  const GURL url(origin);
  if (!url.is_valid()) {
    return std::nullopt;
  }
  std::string realm = password_manager_util::GetSignonRealm(url);
  if (realm != origin + "/") {
    return std::nullopt;
  }
  return Login{std::move(realm), url, base::UTF8ToUTF16(username)};
}

inline password_manager::PasswordString StoredPassword(const std::u16string& password) {
  std::u16string copy = password;
  password_manager::PasswordString stored(std::move(copy));
  Cleanse(copy);
  return stored;
}

inline std::optional<PartialRevisions> ReadPartialRevisions(const Call& call) {
  PartialRevisions revisions;
  const auto* entry = call.args().Find("partialRevisions");
  if (!entry) {
    return revisions;
  }
  const auto* dict = entry->GetIfDict();
  if (!dict) {
    return std::nullopt;
  }
  for (auto [revision, value] : *dict) {
    const std::string* password = value.GetIfString();
    if (revision.empty() || !password || password->empty()) {
      return std::nullopt;
    }
    std::u16string plaintext = base::UTF8ToUTF16(*password);
    revisions.emplace(revision, StoredPassword(plaintext));
    Cleanse(plaintext);
  }
  return revisions;
}

inline std::string PartialRevisionsJson(const std::vector<std::string>& revisions) {
  std::string partial = "{\"partial\":[";
  for (const std::string& revision : revisions) {
    if (partial.back() != '[') {
      partial += ',';
    }
    partial += "\"" + revision + "\"";
  }
  partial += "]}";
  return partial;
}

}
