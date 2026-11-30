// Copyright 2026 Ardia. Apache-2.0.

#include <algorithm>
#include <cmath>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "base/feature_list.h"
#include "base/functional/bind.h"
#include "base/memory/raw_ref.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/password_manager/factories/account_password_store_factory.h"
#include "chrome/browser/password_manager/factories/profile_password_store_factory.h"
#include "components/keyed_service/core/service_access_type.h"
#include "components/password_manager/core/browser/features/password_features.h"
#include "components/password_manager/core/browser/password_manager_util.h"
#include "components/password_manager/core/browser/password_store/conditional_login_write.h"
#include "components/password_manager/core/browser/password_store/password_store_interface.h"
#include "components/password_manager/core/browser/password_store/stored_credential.h"
#include "components/password_manager/core/browser/password_string.h"
#include "url/gurl.h"

namespace ardia {
namespace {

using password_manager::ConditionalLoginWrite;
using password_manager::ConditionalLoginWriteKind;
using password_manager::ConditionalLoginWriteResult;
using password_manager::PasswordForm;
using password_manager::PasswordStoreInterface;
using password_manager::StoredCredential;

constexpr size_t kMaxReplaceArgsBytes = 256 * 1024;
constexpr base::TimeDelta kReplaceTimeout = base::Seconds(30);
constexpr std::string_view kConflict = "conflict";
constexpr std::string_view kStorageError = "storage_error";
constexpr double kLatestCreatedMs = 1e15;

struct Login {
  std::string realm;
  GURL url;
  std::u16string username;
};

std::optional<Login> LoginAt(const std::string& origin, const std::string& username) {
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

std::optional<ConditionalLoginWriteKind> KindOf(std::string_view op) {
  if (op == "insert") {
    return ConditionalLoginWriteKind::kInsert;
  }
  if (op == "update") {
    return ConditionalLoginWriteKind::kUpdate;
  }
  if (op == "delete") {
    return ConditionalLoginWriteKind::kDelete;
  }
  return std::nullopt;
}

password_manager::PasswordString StoredPassword(const std::u16string& password) {
  std::u16string copy = password;
  password_manager::PasswordString stored(std::move(copy));
  Cleanse(copy);
  return stored;
}

struct Request {
  Request() = default;
  Request(Request&&) = default;
  Request& operator=(Request&&) = default;
  Request(const Request&) = delete;
  Request& operator=(const Request&) = delete;
  ~Request() {
    Cleanse(password);
    Cleanse(expected);
  }

  ConditionalLoginWriteKind kind = ConditionalLoginWriteKind::kUpdate;
  Login login;
  std::u16string password;
  std::u16string expected;
  base::Time created;
};

StoredCredential Added(const Request& request) {
  StoredCredential added;
  added.scheme = PasswordForm::Scheme::kHtml;
  added.url = request.login.url;
  added.signon_realm = request.login.realm;
  added.username_value = request.login.username;
  added.password_value = StoredPassword(request.password);
  added.type = PasswordForm::Type::kManuallyAdded;
  added.date_created = base::Time::Now();
  added.date_password_modified = added.date_created;
  added.in_store = PasswordForm::Store::kProfileStore;
  return added;
}

ConditionalLoginWrite WriteFor(const Request& request) {
  ConditionalLoginWrite write;
  write.kind = request.kind;
  write.signon_realm = request.login.realm;
  write.username_value = request.login.username;
  if (request.kind == ConditionalLoginWriteKind::kInsert) {
    write.added = Added(request);
    return write;
  }
  write.expected_password = StoredPassword(request.expected);
  write.expected_date_created = request.created;
  if (request.kind == ConditionalLoginWriteKind::kUpdate) {
    write.new_password = StoredPassword(request.password);
  }
  return write;
}

class ReplacesState;

class Replace {
 public:
  Replace(ReplacesState& owner,
          Reply reply,
          scoped_refptr<PasswordStoreInterface> profile_store,
          scoped_refptr<PasswordStoreInterface> account_store,
          Request request)
      : owner_(owner), reply_(std::move(reply)), request_(std::move(request)) {
    stores_.push_back(std::move(profile_store));
    if (account_store && request_.kind != ConditionalLoginWriteKind::kInsert) {
      stores_.push_back(std::move(account_store));
    }
  }

  ~Replace() {
    if (!settled_) {
      reply_.Error("closed");
    }
  }

  void Start() {
    timeout_.Start(FROM_HERE, kReplaceTimeout,
                   base::BindOnce(&Replace::Finish, weak_factory_.GetWeakPtr(), kStorageError));
    Next();
  }

 private:
  void Next() {
    if (next_ == stores_.size()) {
      const bool landed = touched_ || request_.kind == ConditionalLoginWriteKind::kDelete;
      return Finish(landed ? std::string_view() : kConflict);
    }
    scoped_refptr<PasswordStoreInterface> store = stores_[next_++];
    store->ConditionallyWriteLogin(WriteFor(request_),
                                   base::BindOnce(&Replace::Written, weak_factory_.GetWeakPtr()));
  }

  void Written(ConditionalLoginWriteResult result) {
    switch (result) {
      case ConditionalLoginWriteResult::kWritten:
      case ConditionalLoginWriteResult::kUnchanged:
        touched_ = true;
        return Next();
      case ConditionalLoginWriteResult::kAbsent:
        return Next();
      case ConditionalLoginWriteResult::kConflict:
        return Finish(kConflict);
      case ConditionalLoginWriteResult::kStorageError:
      case ConditionalLoginWriteResult::kUnsupported:
        return Finish(kStorageError);
    }
    Finish(kStorageError);
  }

  void Finish(std::string_view error);

  const raw_ref<ReplacesState> owner_;
  Reply reply_;
  bool settled_ = false;
  Request request_;
  std::vector<scoped_refptr<PasswordStoreInterface>> stores_;
  size_t next_ = 0;
  bool touched_ = false;
  base::OneShotTimer timeout_;
  base::WeakPtrFactory<Replace> weak_factory_{this};
};

class ReplacesState : public ProfileState {
 public:
  explicit ReplacesState(Profile* profile) : ProfileState(profile) {}

  void Start(Reply reply,
             scoped_refptr<PasswordStoreInterface> profile_store,
             scoped_refptr<PasswordStoreInterface> account_store,
             Request request) {
    replaces_.push_back(std::make_unique<Replace>(*this, std::move(reply), std::move(profile_store),
                                                  std::move(account_store), std::move(request)));
    replaces_.back()->Start();
  }

  void Done(Replace* replace) {
    auto found = std::ranges::find_if(replaces_, [replace](const auto& owned) { return owned.get() == replace; });
    if (found == replaces_.end()) {
      return;
    }
    base::SequencedTaskRunner::GetCurrentDefault()->DeleteSoon(FROM_HERE, std::move(*found));
    replaces_.erase(found);
  }

 private:
  void Release() override { replaces_.clear(); }

  std::vector<std::unique_ptr<Replace>> replaces_;
};

void Replace::Finish(std::string_view error) {
  if (settled_) {
    return;
  }
  settled_ = true;
  weak_factory_.InvalidateWeakPtrs();
  timeout_.Stop();
  if (error.empty()) {
    reply_.Ok();
  } else {
    reply_.Error(error);
  }
  owner_->Done(this);
}

std::optional<Request> RequestOf(Call& call) {
  const std::optional<ConditionalLoginWriteKind> kind = KindOf(call.String("op"));
  std::optional<Secret> password = call.SecretAt("password");
  std::optional<Secret> expected = call.SecretAt("expected");
  const double created = call.Double("created", 0);
  if (!kind || !password || !expected || !std::isfinite(created) || created < 0 || created > kLatestCreatedMs) {
    call.TakeReply().Error("bad arguments");
    return std::nullopt;
  }
  std::optional<Login> login = LoginAt(call.String("origin"), call.String("username"));
  const bool writes = *kind != ConditionalLoginWriteKind::kDelete;
  const bool compares = *kind != ConditionalLoginWriteKind::kInsert;
  const bool password_fits = writes ? !password->value().empty() : !password->present() || password->value().empty();
  const bool expected_fits =
      compares ? !expected->value().empty() : !expected->present() || expected->value().empty();
  if (!login || !password_fits || !expected_fits) {
    call.TakeReply().Error("origin and password required");
    return std::nullopt;
  }
  Request request;
  request.kind = *kind;
  request.login = std::move(*login);
  if (writes) {
    request.password = base::UTF8ToUTF16(password->value());
  }
  if (compares) {
    request.expected = base::UTF8ToUTF16(expected->value());
    if (created > 0) {
      request.created = base::Time::FromMillisecondsSinceUnixEpoch(created);
    }
  }
  return request;
}

}
}

AC_PROFILE_CALL(ac_passwords_replace, ardia::Sensitive{ardia::kMaxReplaceArgsBytes}) {
  if (base::FeatureList::IsEnabled(password_manager::features::kSkipUndecryptablePasswords)) {
    return call.TakeReply().Error("partial password reads");
  }
  std::optional<ardia::Request> request = ardia::RequestOf(call);
  if (!request) {
    return;
  }
  scoped_refptr<password_manager::PasswordStoreInterface> profile_store =
      ProfilePasswordStoreFactory::GetForProfile(call.profile(), ServiceAccessType::EXPLICIT_ACCESS);
  if (!profile_store) {
    return call.TakeReply().Error("no password store");
  }
  scoped_refptr<password_manager::PasswordStoreInterface> account_store =
      AccountPasswordStoreFactory::GetForProfile(call.profile(), ServiceAccessType::EXPLICIT_ACCESS);
  ardia::StateFor<ardia::ReplacesState>(call.profile())
      .Start(call.TakeReply(), std::move(profile_store), std::move(account_store), std::move(*request));
}
