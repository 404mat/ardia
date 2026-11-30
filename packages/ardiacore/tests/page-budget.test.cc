#include "../../../engine/ardiacore/src/ardia/core/ac_page_budget.h"

#include <cstdint>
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

static Verdict Admit(Budget& budget, int document, const std::string& kind, const std::string& json, int64_t at, bool main = true) {
  return budget.Admit(document, kind, json, main, at);
}

static int Admitted(Budget& budget, int document, const std::string& kind, const std::string& json, int tries, int64_t at, bool main = true) {
  int admitted = 0;
  for (int i = 0; i < tries; ++i) {
    if (Admit(budget, document, kind, json, at, main) != Verdict::kDrop) admitted++;
  }
  return admitted;
}

static void ADocumentGetsItsBurstAndThenItsRate() {
  current_case = "a document gets 120 messages at once, then 240 a second";
  Budget budget(0);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, 0) == 120);
  CHECK(Admit(budget, 1, "theme", "{}", 0) == Verdict::kDrop);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, kSecond / 4) == 60);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, kSecond * 10) == 120);
}

static void LargePayloadsSpendTheByteBudget() {
  current_case = "large payloads run out the document's byte budget before its message budget";
  Budget budget(0);
  const std::string big(1200 * 1024, 'x');
  CHECK(Admitted(budget, 1, "nowPlaying", big, 10, 0) == 3);
  CHECK(Admit(budget, 1, "theme", "{}", 0) == Verdict::kAdmit);
  CHECK(Admitted(budget, 1, "nowPlaying", big, 10, kSecond) == 2);
  CHECK(Admitted(budget, 1, "nowPlaying", big, 10, kSecond) == 0);
}

static void FanOutHitsTheTabWideCap() {
  current_case = "many frames together stop at the tab-wide message cap";
  Budget budget(0);
  int total = 0;
  for (int frame = 0; frame < 10; ++frame) total += Admitted(budget, frame, "scroll", "{}", 120, 0);
  CHECK(total == 480);
  CHECK(Admit(budget, 42, "scroll", "{}", 0) == Verdict::kDrop);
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
  CHECK(Admit(budget, 1, "nowPlaying", "{\"title\":\"x\"}", 0) == Verdict::kAdmit);
  CHECK(Admitted(budget, 1, "selection", "{\"text\":\"a\"}", 500, 0) == 119);
  CHECK(Admit(budget, 1, "selection", "{\"text\":\"a\"}", 0) == Verdict::kDrop);
  CHECK(Admit(budget, 1, "selection", "null", 0) == Verdict::kAdmitFromReserve);
  CHECK(Admit(budget, 1, "peekGone", "{}", 0) == Verdict::kAdmitFromReserve);
  CHECK(Admit(budget, 1, "notificationClose", "{\"id\":\"n1\"}", 0) == Verdict::kAdmitFromReserve);
  CHECK(Admit(budget, 1, "nowPlaying", "null", 0) == Verdict::kAdmitFromReserve);
  current_case = "only the clearing form of a kind is terminal";
  CHECK(Admit(budget, 1, "nowPlaying", "{\"title\":\"x\"}", 0) == Verdict::kDrop);
  CHECK(Admit(budget, 1, "selection", "{}", 0) == Verdict::kDrop);
  CHECK(Admit(budget, 1, "notification", "null", 0) == Verdict::kDrop);
}

static void IneffectiveClearsCannotDrainTheReserve() {
  current_case = "a subframe's selection clear never spends the reserve";
  Budget budget(0);
  Admitted(budget, 2, "theme", "{}", 120, 0, false);
  CHECK(Admit(budget, 2, "selection", "null", 0, false) == Verdict::kDrop);
  CHECK(Admit(budget, 2, "selection", "null", 0, true) == Verdict::kAdmitFromReserve);
  current_case = "a nowPlaying clear spends the reserve only while the document has a report";
  Budget playing(0);
  Admitted(playing, 3, "theme", "{}", 120, 0, false);
  CHECK(Admit(playing, 3, "nowPlaying", "null", 0, false) == Verdict::kDrop);
  CHECK(Admit(playing, 3, "nowPlaying", "{\"title\":\"x\"}", kSecond, false) == Verdict::kAdmit);
  Admitted(playing, 3, "theme", "{}", 500, kSecond, false);
  CHECK(Admit(playing, 3, "nowPlaying", "null", kSecond, false) == Verdict::kAdmitFromReserve);
  CHECK(Admit(playing, 3, "nowPlaying", "null", kSecond, false) == Verdict::kDrop);
  current_case = "a dropped report doesn't count as one";
  CHECK(Admit(playing, 3, "nowPlaying", "{\"title\":\"y\"}", kSecond, false) == Verdict::kDrop);
  CHECK(Admit(playing, 3, "nowPlaying", "null", kSecond, false) == Verdict::kDrop);
}

static void TerminalClearsSurviveATabWideBurst() {
  current_case = "a terminal clear still goes through after other frames used up the tab-wide budget";
  Budget budget(0);
  for (int frame = 0; frame < 4; ++frame) Admitted(budget, frame, "scroll", "{}", 120, 0);
  CHECK(Admit(budget, 9, "scroll", "{}", 0) == Verdict::kDrop);
  CHECK(Admit(budget, 9, "peekGone", "{}", 0) == Verdict::kAdmitFromReserve);
}

static void TheReserveIsBounded() {
  current_case = "a flood of terminal messages is bounded by the reserve";
  Budget budget(0);
  CHECK(Admitted(budget, 1, "peekGone", "{}", 1000, 0) == 120 + 32);
  CHECK(Admitted(budget, 1, "peekGone", "{}", 1000, kSecond) == 120 + 32);
  current_case = "a large payload is never terminal";
  Budget fresh(0);
  Admitted(fresh, 1, "theme", "{}", 120, 0);
  CHECK(Admit(fresh, 1, "notificationClose", std::string(300, 'x'), 0) == Verdict::kDrop);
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
  current_case = "past the cap the least recently used document is evicted instead of growing the map";
  Budget budget(0);
  for (int i = 0; i < static_cast<int>(kMaxBudgetedDocuments); ++i) Admit(budget, i, "hello", "{}", static_cast<int64_t>(i) * kSecond);
  CHECK(budget.documents() == kMaxBudgetedDocuments);
  const int64_t later = static_cast<int64_t>(kMaxBudgetedDocuments + 1) * kSecond;
  CHECK(Admit(budget, 0, "hello", "{}", later) == Verdict::kAdmit);
  CHECK(Admit(budget, -1, "hello", "{}", later) == Verdict::kAdmit);
  CHECK(budget.documents() == kMaxBudgetedDocuments);
  CHECK(budget.Has(0));
  CHECK(budget.Has(-1));
  CHECK(!budget.Has(1));
  current_case = "inactive documents are forgotten so they can't crowd out the active page";
  budget.ForgetIf([](int document) { return document > 10; });
  CHECK(budget.documents() == 11);
  CHECK(budget.Has(-1));
}

static void HugeClockJumpsDoNotOverflow() {
  current_case = "refilling across the whole int64 range neither overflows nor exceeds the burst";
  Budget budget(INT64_MIN);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, INT64_MIN) == 120);
  CHECK(Admitted(budget, 1, "theme", "{}", 200, INT64_MAX) == 120);
}

int main() {
  ADocumentGetsItsBurstAndThenItsRate();
  LargePayloadsSpendTheByteBudget();
  FanOutHitsTheTabWideCap();
  FanOutHitsTheTabWideByteCap();
  TerminalClearsSurviveABurst();
  IneffectiveClearsCannotDrainTheReserve();
  TerminalClearsSurviveATabWideBurst();
  TheReserveIsBounded();
  TheTabWideReserveIsBounded();
  NormalTerminalMessagesKeepTheReserveFull();
  ANewDocumentStartsFresh();
  TimeGoingBackwardsMintsNothing();
  TrackedDocumentsAreCapped();
  HugeClockJumpsDoNotOverflow();
  if (failures) {
    std::printf("%d failure(s)\n", failures);
    return 1;
  }
  std::printf("page budget: all passed\n");
  return 0;
}
