#include "page_state.h"
#include "ardia/linux/ac_linux_page_prompt_policy.h"

#include <deque>

#define FROM_HERE 0

namespace base {
std::deque<std::function<void()>> tasks;
template<class F, class... Args> auto BindOnce(F fn, Args... args) {
  return [fn, args...] { fn(args...); };
}
struct SequencedTaskRunner {
  static SequencedTaskRunner* GetCurrentDefault() { static SequencedTaskRunner runner; return &runner; }
  template<class F> void PostTask(int, F fn) { tasks.push_back(std::move(fn)); }
  template<class T> void DeleteSoon(int, T* ptr) { tasks.push_back([ptr] { delete ptr; }); }
};
void RunTasks() {
  while (!tasks.empty()) {
    auto task = std::move(tasks.front());
    tasks.pop_front();
    task();
  }
}
}
namespace autofill {
class AutofillBubbleBase {
 public:
  virtual ~AutofillBubbleBase() = default;
  virtual void Hide() = 0;
  virtual bool IsMouseHovered() const = 0;
};
}
namespace ardiacore::linux_page_prompts {
int g_last_prompt_id = 0;
class Prompt;
struct PromptSlot : base::SupportsUserData::Data { base::WeakPtr<Prompt> prompt; };
const char kSlotKey[] = "prompt";
std::vector<base::Value> events;
void PageEvent(content::WebContents*, const char*, base::Value payload) { events.push_back(std::move(payload)); }
ARDIA_PROMPT_METHODS
struct Record { bool allow_submission = false; int accepted = 0; int declined = 0; int closed = 0; };
class FormPrompt : public Prompt {
 public:
  FormPrompt(content::WebContents* contents, Record& record) : Prompt(contents), record_(record) {}
  base::DictValue Describe() const override { return base::DictValue().Set("title", "Synthetic address"); }
 protected:
  bool AllowsSubmissionContinuation() const { return record_.allow_submission; }
  void Accept() override { ++record_.accepted; }
  void Decline() override { ++record_.declined; }
  void Closed(ClosedBy, AutofillAnswer) override { ++record_.closed; }
 private:
  Record& record_;
};
}

int main() {
  using namespace ardiacore::linux_page_prompts;
  Profile profile;
  content::WebContents contents(&profile);
  auto answer = [&](int id) {
    base::ListValue args;
    args.Append(id);
    args.Append("accept");
    return ResolveAutofillPrompt(&contents, args);
  };
  Record first;
  Record second;
  auto* old = new FormPrompt(&contents, first);
  old->Show();
  const int old_id = old->prompt_id();
  auto* current = new FormPrompt(&contents, second);
  current->Show();
  const int current_id = current->prompt_id();
  assert(!answer(old_id).empty());
  assert(first.accepted == 0 && second.accepted == 0);
  base::RunTasks();
  size_t shown = 0;
  for (const auto& event : events) {
    if (!event.GetDict().FindBool("closed").value_or(false)) {
      ++shown;
      assert(event.GetDict().FindInt("id") == current_id);
    }
  }
  assert(shown == 1 && first.closed == 1);
  assert(answer(current_id).empty() && second.accepted == 1);
  assert(!answer(current_id).empty());
  base::RunTasks();
  Record navigated;
  auto* form = new FormPrompt(&contents, navigated);
  form->Show();
  int id = form->prompt_id();
  contents.frame.NewDocument();
  assert(!answer(id).empty() && navigated.accepted == 0);
  content::NavigationHandle navigation;
  navigation.committed = true;
  contents.Notify([&](auto* observer) { observer->DidFinishNavigation(&navigation); });
  events.clear();
  base::RunTasks();
  assert(events.empty() && navigated.closed == 1);
  for (int rejected = 0; rejected < 14; ++rejected) {
    contents.frame.origin_url = GURL("https://forms.test");
    Record submission;
    submission.allow_submission = rejected != 10;
    form = new FormPrompt(&contents, submission);
    form->Show();
    base::RunTasks();
    const int previous_id = form->prompt_id();
    content::RenderFrameHost::initiator = &contents.frame;
    content::NavigationHandle next;
    next.id = 20 + rejected;
    if (rejected == 1) next.form = false;
    if (rejected == 2) next.renderer = false;
    if (rejected == 3) next.token = 99;
    if (rejected == 4) next.process = 99;
    if (rejected == 5) next.target = GURL("https://other.test/saved");
    if (rejected == 6) next.error = true;
    if (rejected == 7) next.token.reset();
    contents.Notify([&](auto* observer) { observer->ReadyToCommitNavigation(&next); });
    if (rejected == 8) next.id += 100;
    if (rejected == 9) next.previous = 99;
    if (rejected == 11) next.error = true;
    if (rejected == 12) contents.frame.origin_url = GURL("https://other.test");
    if (rejected == 13) form->Hide();
    contents.frame.NewDocument();
    assert(!answer(previous_id).empty());
    next.committed = true;
    contents.Notify([&](auto* observer) { observer->DidFinishNavigation(&next); });
    assert(!answer(previous_id).empty());
    if (rejected == 0) {
      const int transferred_id = form->prompt_id();
      assert(transferred_id != previous_id && form->Current());
      assert(answer(transferred_id).empty());
      assert(submission.accepted == 1 && submission.closed == 1);
    } else {
      assert(submission.accepted == 0 && submission.closed == 1);
    }
    base::RunTasks();
  }
  contents.frame.origin_url = GURL("https://forms.test");
  Record second_submission;
  second_submission.allow_submission = true;
  form = new FormPrompt(&contents, second_submission);
  form->Show();
  content::RenderFrameHost::initiator = &contents.frame;
  content::NavigationHandle repeat;
  form->ReadyToCommitNavigation(&repeat);
  contents.frame.NewDocument();
  repeat.committed = true;
  form->DidFinishNavigation(&repeat);
  assert(form->Current());
  repeat.id += 1;
  repeat.committed = false;
  form->ReadyToCommitNavigation(&repeat);
  contents.frame.NewDocument();
  repeat.committed = true;
  form->DidFinishNavigation(&repeat);
  assert(second_submission.closed == 1 && second_submission.accepted == 0);
  base::RunTasks();
  Record hidden;
  form = new FormPrompt(&contents, hidden);
  form->Show();
  id = form->prompt_id();
  form->Hide();
  events.clear();
  base::RunTasks();
  assert(events.empty() && !answer(id).empty() && hidden.accepted == 0);
  Record destroyed;
  {
    auto tab = std::make_unique<content::WebContents>(&profile);
    (new FormPrompt(tab.get(), destroyed))->Show();
  }
  events.clear();
  base::RunTasks();
  assert(events.empty() && destroyed.accepted == 0 && destroyed.closed == 1);
}
