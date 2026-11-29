#include "../../../engine/ardiacore/src/ardia/core/ac_page_budget.h"

#include <cstdio>
#include <string>

using namespace ardiacore;

static int failures = 0;
static const char* current_case = "";
#define CHECK(cond)                                                                  \
  do {                                                                               \
    if (!(cond)) {                                                                   \
      std::printf("FAIL %s: %s:%d: %s\n", current_case, __FILE__, __LINE__, #cond); \
      failures++;                                                                    \
    }                                                                                \
  } while (0)

using Budget = PageBudget<int>;
using Verdict = Budget::Verdict;

static constexpr int64_t kSecond = 1000000;

static int Admitted(Budget& budget, int document, const std::string& kind, const std::string& json, int tries, int64_t at) {
  int admitted = 0;
  for (int i = 0; i < tries; ++i) {
    if (budget.Admit(document, kind, json, at) != Verdict::kDrop) admitted++;
  }
  return admitted;
}

static void ADocumentGetsItsBurstAndThenItsRate() {
  current_case = "a document gets 120 messages at once, then 240 a second";
  Budget budget(0);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, 0) == 120);
  CHECK(budget.Admit(1, "theme", "{}", 0) == Verdict::kDrop);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, kSecond / 4) == 60);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, kSecond * 10) == 120);
}

static void LargePayloadsSpendTheByteBudget() {
  current_case = "large payloads run out the document's byte budget before its message budget";
  Budget budget(0);
  const std::string big(1200 * 1024, 'x');
  CHECK(Admitted(budget, 1, "nowPlaying", big, 10, 0) == 3);
  CHECK(budget.Admit(1, "theme", "{}", 0) == Verdict::kAdmit);
  CHECK(Admitted(budget, 1, "nowPlaying", big, 10, kSecond) == 2);
  CHECK(Admitted(budget, 1, "nowPlaying", big, 10, kSecond) == 0);
}

static void FanOutHitsTheTabWideCap() {
  current_case = "many frames together stop at the tab-wide message cap";
  Budget budget(0);
  int total = 0;
  for (int frame = 0; frame < 10; ++frame) total += Admitted(budget, frame, "scroll", "{}", 120, 0);
  CHECK(total == 480);
  CHECK(budget.Admit(42, "scroll", "{}", 0) == Verdict::kDrop);
}

static void FanOutHitsTheTabWideByteCap() {
  current_case = "many frames sending large payloads stop at the tab-wide byte cap";
  Budget budget(0);
  const std::string big(1024 * 1024, 'x');
  int total = 0;
  for (int frame = 0; frame < 10; ++frame) total += Admitted(budget, frame, "notification", big, 4, 0);
  CHECK(total == 15);
}

static void TerminalClearsSurviveABurst() {
  current_case = "a terminal clear still goes through after a burst used up the document's budget";
  Budget budget(0);
  CHECK(Admitted(budget, 1, "selection", "{\"text\":\"a\"}", 500, 0) == 120);
  CHECK(budget.Admit(1, "selection", "{\"text\":\"a\"}", 0) == Verdict::kDrop);
  CHECK(budget.Admit(1, "selection", "null", 0) == Verdict::kAdmitFromReserve);
  CHECK(budget.Admit(1, "peekGone", "{}", 0) == Verdict::kAdmitFromReserve);
  CHECK(budget.Admit(1, "notificationClose", "{\"id\":\"n1\"}", 0) == Verdict::kAdmitFromReserve);
  CHECK(budget.Admit(1, "nowPlaying", "null", 0) == Verdict::kAdmitFromReserve);
  current_case = "only the clearing form of a kind is terminal";
  CHECK(budget.Admit(1, "nowPlaying", "{\"title\":\"x\"}", 0) == Verdict::kDrop);
  CHECK(budget.Admit(1, "selection", "{}", 0) == Verdict::kDrop);
  CHECK(budget.Admit(1, "notification", "null", 0) == Verdict::kDrop);
}

static void TerminalClearsSurviveATabWideBurst() {
  current_case = "a terminal clear still goes through after other frames used up the tab-wide budget";
  Budget budget(0);
  for (int frame = 0; frame < 4; ++frame) Admitted(budget, frame, "scroll", "{}", 120, 0);
  CHECK(budget.Admit(9, "scroll", "{}", 0) == Verdict::kDrop);
  CHECK(budget.Admit(9, "peekGone", "{}", 0) == Verdict::kAdmitFromReserve);
}

static void TheReserveIsBounded() {
  current_case = "a flood of terminal messages is bounded by the reserve";
  Budget budget(0);
  CHECK(Admitted(budget, 1, "peekGone", "{}", 1000, 0) == 120 + 32);
  CHECK(Admitted(budget, 1, "peekGone", "{}", 1000, kSecond) == 120 + 32);
  current_case = "a large payload is never terminal";
  Budget fresh(0);
  Admitted(fresh, 1, "theme", "{}", 120, 0);
  CHECK(fresh.Admit(1, "notificationClose", std::string(300, 'x'), 0) == Verdict::kDrop);
}

static void TheTabWideReserveIsBounded() {
  current_case = "terminal floods across many frames are bounded by the tab-wide reserve";
  Budget budget(0);
  for (int frame = 0; frame < 4; ++frame) Admitted(budget, frame, "scroll", "{}", 120, 0);
  int reserved = 0;
  for (int frame = 10; frame < 30; ++frame) reserved += Admitted(budget, frame, "peekGone", "{}", 32, 0);
  CHECK(reserved == 256);
}

static void NormalTerminalMessagesKeepTheReserveFull() {
  current_case = "terminal messages spend the normal budget first and keep the reserve for bursts";
  Budget budget(0);
  CHECK(Admitted(budget, 1, "peekGone", "{}", 100, 0) == 100);
  CHECK(Admitted(budget, 1, "theme", "{}", 100, 0) == 20);
  CHECK(Admitted(budget, 1, "peekGone", "{}", 100, 0) == 32);
}

static void ANewDocumentStartsFresh() {
  current_case = "forgetting a document on navigation gives the next document its own burst, but not the tab's";
  Budget budget(0);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, 0) == 120);
  budget.Forget(1);
  CHECK(budget.documents() == 0);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, 0) == 120);
  budget.Forget(1);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, 0) == 120);
  budget.Forget(1);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, 0) == 120);
  budget.Forget(1);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, 0) == 0);
  budget.ForgetDocuments();
  CHECK(budget.documents() == 0);
}

static void TimeGoingBackwardsMintsNothing() {
  current_case = "a clock that goes backwards adds no tokens";
  Budget budget(kSecond * 5);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, kSecond * 5) == 120);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, 0) == 0);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, kSecond * 5) == 0);
}

static void TrackedDocumentsAreCapped() {
  current_case = "documents past the cap are dropped instead of growing the map";
  Budget budget(0);
  for (int i = 0; i < static_cast<int>(kMaxBudgetedDocuments); ++i) budget.Admit(i, "hello", "{}", static_cast<int64_t>(i) * kSecond);
  CHECK(budget.documents() == kMaxBudgetedDocuments);
  const int64_t later = static_cast<int64_t>(kMaxBudgetedDocuments + 1) * kSecond;
  CHECK(budget.Admit(-1, "hello", "{}", later) == Verdict::kDrop);
  CHECK(budget.documents() == kMaxBudgetedDocuments);
  budget.Forget(0);
  CHECK(budget.Admit(-1, "hello", "{}", later) == Verdict::kAdmit);
}

int main() {
  ADocumentGetsItsBurstAndThenItsRate();
  LargePayloadsSpendTheByteBudget();
  FanOutHitsTheTabWideCap();
  FanOutHitsTheTabWideByteCap();
  TerminalClearsSurviveABurst();
  TerminalClearsSurviveATabWideBurst();
  TheReserveIsBounded();
  TheTabWideReserveIsBounded();
  NormalTerminalMessagesKeepTheReserveFull();
  ANewDocumentStartsFresh();
  TimeGoingBackwardsMintsNothing();
  TrackedDocumentsAreCapped();
  if (failures) {
    std::printf("%d failure(s)\n", failures);
    return 1;
  }
  std::printf("page budget: all passed\n");
  return 0;
}
