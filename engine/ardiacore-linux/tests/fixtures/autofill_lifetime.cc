#include "page_state.h"
#include "ardia/linux/ac_linux_page_prompt_policy.h"

#include <deque>

#define FROM_HERE 0

namespace base {
using UnguessableToken = int;
using CallbackListSubscription = std::shared_ptr<bool>;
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
namespace tabs {
class TabInterface {
 public:
  explicit TabInterface(content::WebContents* contents) : contents_(contents) {
    tabs_[contents_] = this;
  }
  ~TabInterface() { tabs_.erase(contents_); }

  static TabInterface* MaybeGetFromContents(content::WebContents* contents) {
    auto found = tabs_.find(contents);
    return found == tabs_.end() ? nullptr : found->second;
  }

  template<class Callback>
  base::CallbackListSubscription RegisterWillDiscardContents(Callback callback) {
    auto subscription = std::make_shared<bool>(true);
    will_discard_ = std::move(callback);
    subscription_ = subscription;
    return subscription;
  }

  void ReplaceContents(content::WebContents* replacement) {
    if (!subscription_.expired()) will_discard_(this, contents_, replacement);
    tabs_.erase(contents_);
    contents_ = replacement;
    tabs_[contents_] = this;
  }

 private:
  content::WebContents* contents_;
  std::weak_ptr<bool> subscription_;
  std::function<void(TabInterface*, content::WebContents*, content::WebContents*)> will_discard_;
  static inline std::map<content::WebContents*, TabInterface*> tabs_;
};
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
content::WebContents* unrouted_contents = nullptr;
void PageEvent(content::WebContents* contents, const char*, base::Value payload) {
  if (contents != unrouted_contents) events.push_back(std::move(payload));
}
ARDIA_PROMPT_METHODS
struct Record {
  std::optional<base::UnguessableToken> submission_token;
  int accepted = 0;
  int declined = 0;
  int closed = 0;
};
class FormPrompt : public Prompt {
 public:
  FormPrompt(content::WebContents* contents, Record& record)
      : Prompt(contents, record.submission_token), record_(record) {}
  base::DictValue Describe() const override { return base::DictValue().Set("title", "Synthetic address"); }
 protected:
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
  for (int rejected = 0; rejected < 15; ++rejected) {
    contents.frame.origin_url = GURL("https://forms.test");
    Record submission;
    if (rejected != 10) submission.submission_token = 123;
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
    if (rejected == 14) next.submission_token.reset();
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
  second_submission.submission_token = 123;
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
  Record xhr;
  xhr.submission_token = 123;
  form = new FormPrompt(&contents, xhr);
  form->Show();
  base::RunTasks();
  content::NavigationHandle same_document;
  same_document.id = 50;
  same_document.same = true;
  same_document.committed = true;
  form->DidFinishNavigation(&same_document);
  assert(form->Current());
  const int xhr_id = form->prompt_id();
  content::NavigationHandle later_form;
  later_form.id = 51;
  later_form.submission_token = 456;
  form->ReadyToCommitNavigation(&later_form);
  contents.frame.NewDocument();
  later_form.committed = true;
  form->DidFinishNavigation(&later_form);
  assert(!answer(xhr_id).empty() && xhr.closed == 1 && xhr.accepted == 0);
  base::RunTasks();
  {
    content::WebContents replacement(&profile);
    tabs::TabInterface tab(&contents);
    Record replaced;
    Record surviving;
    form = new FormPrompt(&contents, replaced);
    form->Show();
    const int replaced_id = form->prompt_id();
    auto* surviving_prompt = new FormPrompt(&replacement, surviving);
    surviving_prompt->Show();
    base::RunTasks();
    events.clear();
    tab.ReplaceContents(&replacement);
    unrouted_contents = &contents;
    assert(replaced.closed == 1 && PendingPrompt(&contents) == nullptr);
    assert(events.size() == 1 && events.front().GetDict().FindInt("id") == replaced_id);
    assert(events.front().GetDict().FindBool("closed").value_or(false));
    assert(PendingPrompt(&replacement) == surviving_prompt);
    assert(!answer(replaced_id).empty() && replaced.accepted == 0);
    surviving_prompt->Answer(AutofillAnswer::kAccept);
    base::RunTasks();
    assert(surviving.accepted == 1 && surviving.closed == 1);
    unrouted_contents = nullptr;
  }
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
