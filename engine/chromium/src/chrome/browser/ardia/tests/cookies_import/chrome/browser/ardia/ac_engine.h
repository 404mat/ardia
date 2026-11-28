#pragma once
#include <cstddef>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include "base/memory/weak_ptr.h"
#include "base/values.h"
#include "content/public/browser/storage_partition.h"
class Profile {
 public:
  content::StoragePartition* GetDefaultStoragePartition() { return &partition; }
  base::WeakPtr<Profile> GetWeakPtr() { return weak_factory.GetWeakPtr(); }
  content::StoragePartition partition;
  base::WeakPtrFactory<Profile> weak_factory{this};
};
namespace ardia {
struct Sensitive {
  size_t max_bytes;
};
struct Outcome {
  int replies = 0;
  bool ok = false;
  std::string error;
  base::DictValue result;
};
class Reply {
 public:
  explicit Reply(Outcome* outcome) : outcome_(outcome) {}
  Reply(Reply&& other) : outcome_(std::exchange(other.outcome_, nullptr)) {}
  Reply& operator=(Reply&& other) {
    outcome_ = std::exchange(other.outcome_, nullptr);
    return *this;
  }
  ~Reply() {
    if (outcome_) Error("no reply");
  }
  void Send(base::DictValue result) {
    if (!outcome_) return;
    ++outcome_->replies;
    outcome_->ok = true;
    outcome_->result = std::move(result);
    outcome_ = nullptr;
  }
  void Error(std::string_view message) {
    if (!outcome_) return;
    ++outcome_->replies;
    outcome_->ok = false;
    outcome_->error = std::string(message);
    outcome_ = nullptr;
  }

 private:
  Outcome* outcome_;
};
class Call {
 public:
  Call(Profile* profile, base::DictValue args, Outcome* outcome)
      : profile_(profile), args_(std::move(args)), reply_(outcome) {}
  Profile* profile() const { return profile_; }
  const base::DictValue& args() const { return args_; }
  bool Bool(std::string_view key, bool fallback = false) const { return args_.FindBool(key).value_or(fallback); }
  Reply TakeReply() { return std::move(reply_); }

 private:
  Profile* profile_;
  base::DictValue args_;
  Reply reply_;
};
}
#define AC_PROFILE_CALL(name, ...)                       \
  extern const ardia::Sensitive name##_sensitive;        \
  const ardia::Sensitive name##_sensitive = __VA_ARGS__; \
  void name(ardia::Call& call)
