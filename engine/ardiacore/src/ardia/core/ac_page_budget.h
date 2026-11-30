#ifndef ARDIA_CORE_AC_PAGE_BUDGET_H_
#define ARDIA_CORE_AC_PAGE_BUDGET_H_

#include <stddef.h>
#include <stdint.h>

#include <algorithm>
#include <map>
#include <string_view>

namespace ardiacore {

inline constexpr double kPageMessagesPerSecond = 240;
inline constexpr double kPageMessageBurst = 120;
inline constexpr double kPageBytesPerSecond = 2 * 1024 * 1024;
inline constexpr double kPageByteBurst = 4 * 1024 * 1024;
inline constexpr double kTabMessagesPerSecond = 960;
inline constexpr double kTabMessageBurst = 480;
inline constexpr double kTabBytesPerSecond = 8 * 1024 * 1024;
inline constexpr double kTabByteBurst = 16 * 1024 * 1024;
inline constexpr double kTerminalMessagesPerSecond = 32;
inline constexpr double kTerminalMessageBurst = 32;
inline constexpr double kTabTerminalMessagesPerSecond = 128;
inline constexpr double kTabTerminalMessageBurst = 256;
inline constexpr size_t kMaxTerminalMessageBytes = 256;
inline constexpr size_t kMaxBudgetedDocuments = 1024;

inline constexpr bool IsTerminalPageMessage(std::string_view kind,
                                            std::string_view json,
                                            bool main_frame,
                                            bool reports_now_playing) {
  if (kind.size() + json.size() > kMaxTerminalMessageBytes) {
    return false;
  }
  if (kind == "peekGone" || kind == "notificationClose") {
    return true;
  }
  if (json != "null") {
    return false;
  }
  if (kind == "selection") {
    return main_frame;
  }
  return kind == "nowPlaying" && reports_now_playing;
}

class TokenBucket {
 public:
  TokenBucket(double per_second, double burst, int64_t now_micros)
      : per_second_(per_second),
        burst_(burst),
        tokens_(burst),
        at_micros_(now_micros) {}

  void Refill(int64_t now_micros) {
    if (now_micros <= at_micros_) {
      return;
    }
    const double elapsed =
        (static_cast<double>(now_micros) - static_cast<double>(at_micros_)) /
        1e6;
    tokens_ = std::min(burst_, tokens_ + per_second_ * elapsed);
    at_micros_ = now_micros;
  }

  bool Has(double amount) const { return tokens_ >= amount; }
  void Take(double amount) { tokens_ -= amount; }
  double tokens() const { return tokens_; }

 private:
  double per_second_;
  double burst_;
  double tokens_;
  int64_t at_micros_;
};

template <typename Document>
class PageBudget {
 public:
  enum class Verdict { kAdmit, kAdmitFromReserve, kDrop };

  explicit PageBudget(int64_t now_micros)
      : tab_messages_(kTabMessagesPerSecond, kTabMessageBurst, now_micros),
        tab_bytes_(kTabBytesPerSecond, kTabByteBurst, now_micros),
        tab_terminal_(kTabTerminalMessagesPerSecond, kTabTerminalMessageBurst,
                      now_micros) {}

  Verdict Admit(const Document& document,
                std::string_view kind,
                std::string_view json,
                bool main_frame,
                int64_t now_micros) {
    auto it = documents_.find(document);
    if (it == documents_.end()) {
      if (documents_.size() >= kMaxBudgetedDocuments) {
        EvictLeastRecentlyUsed();
      }
      it = documents_.emplace(document, Budget(now_micros)).first;
    }
    Budget& budget = it->second;
    budget.used_micros = std::max(budget.used_micros, now_micros);
    const Verdict verdict = Spend(budget, kind, json, main_frame, now_micros);
    if (verdict != Verdict::kDrop && kind == "nowPlaying") {
      budget.reports_now_playing = json != "null";
    }
    return verdict;
  }

  void Forget(const Document& document) { documents_.erase(document); }
  void ForgetDocuments() { documents_.clear(); }
  template <typename Predicate>
  void ForgetIf(Predicate predicate) {
    std::erase_if(documents_,
                  [&](const auto& entry) { return predicate(entry.first); });
  }
  size_t documents() const { return documents_.size(); }
  bool Has(const Document& document) const {
    return documents_.contains(document);
  }

 private:
  struct Budget {
    explicit Budget(int64_t now_micros)
        : messages(kPageMessagesPerSecond, kPageMessageBurst, now_micros),
          bytes(kPageBytesPerSecond, kPageByteBurst, now_micros),
          terminal(kTerminalMessagesPerSecond, kTerminalMessageBurst,
                   now_micros),
          used_micros(now_micros) {}
    TokenBucket messages;
    TokenBucket bytes;
    TokenBucket terminal;
    int64_t used_micros;
    bool reports_now_playing = false;
  };

  void EvictLeastRecentlyUsed() {
    auto oldest = std::min_element(
        documents_.begin(), documents_.end(), [](const auto& a, const auto& b) {
          return a.second.used_micros < b.second.used_micros;
        });
    if (oldest != documents_.end()) {
      documents_.erase(oldest);
    }
  }

  Verdict Spend(Budget& budget,
                std::string_view kind,
                std::string_view json,
                bool main_frame,
                int64_t now_micros) {
    budget.messages.Refill(now_micros);
    budget.bytes.Refill(now_micros);
    budget.terminal.Refill(now_micros);
    tab_messages_.Refill(now_micros);
    tab_bytes_.Refill(now_micros);
    tab_terminal_.Refill(now_micros);
    const double bytes = static_cast<double>(kind.size() + json.size());
    if (budget.messages.Has(1) && budget.bytes.Has(bytes) &&
        tab_messages_.Has(1) && tab_bytes_.Has(bytes)) {
      budget.messages.Take(1);
      budget.bytes.Take(bytes);
      tab_messages_.Take(1);
      tab_bytes_.Take(bytes);
      return Verdict::kAdmit;
    }
    if (IsTerminalPageMessage(kind, json, main_frame,
                              budget.reports_now_playing) &&
        budget.terminal.Has(1) && tab_terminal_.Has(1)) {
      budget.terminal.Take(1);
      tab_terminal_.Take(1);
      return Verdict::kAdmitFromReserve;
    }
    return Verdict::kDrop;
  }

  std::map<Document, Budget> documents_;
  TokenBucket tab_messages_;
  TokenBucket tab_bytes_;
  TokenBucket tab_terminal_;
};

}

#endif
