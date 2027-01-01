from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
NAME = 'chromium-back-to-opener-deferred-activation.patch'
PATCH = REPO / 'engine/patches' / NAME
SERIES = REPO / 'engine/patches/series'
WINDOWS_ACCEPTED = REPO / 'engine/windows/accepted-patches.txt'
COMPILER = shutil.which('clang++') or shutil.which('g++')

HARNESS_HEAD = r'''
#include <algorithm>
#include <cassert>
#include <cstdio>
#include <cstring>
#include <deque>
#include <functional>
#include <memory>
#include <set>
#include <string>
#include <utility>
#include <vector>

#define FROM_HERE base::Location{}

namespace base {

struct Location {};

struct TimeDelta {};

struct TimeTicks {
  static TimeTicks Now() { return {}; }
  TimeDelta operator-(TimeTicks) const { return {}; }
};

int g_uma_count = 0;

inline void UmaHistogramLongTimes(const char*, TimeDelta) { ++g_uma_count; }

template <typename T>
class WeakPtr {
 public:
  WeakPtr() = default;
  WeakPtr(std::nullptr_t) {}
  WeakPtr(T* ptr, std::shared_ptr<bool> alive)
      : ptr_(ptr), alive_(std::move(alive)) {}

  T* get() const { return (alive_ && *alive_) ? ptr_ : nullptr; }
  T* operator->() const { return get(); }
  explicit operator bool() const { return get() != nullptr; }
  void reset() {
    ptr_ = nullptr;
    alive_.reset();
  }

 private:
  T* ptr_ = nullptr;
  std::shared_ptr<bool> alive_;
};

class OnceClosure {
 public:
  OnceClosure() = default;
  template <typename Fn>
  explicit OnceClosure(Fn fn) : impl_(std::make_unique<Model<Fn>>(std::move(fn))) {}
  OnceClosure(OnceClosure&&) noexcept = default;
  OnceClosure& operator=(OnceClosure&&) noexcept = default;
  OnceClosure(const OnceClosure&) = delete;
  OnceClosure& operator=(const OnceClosure&) = delete;
  void Run() && { impl_->Run(); }

 private:
  struct Concept {
    virtual ~Concept() = default;
    virtual void Run() = 0;
  };
  template <typename Fn>
  struct Model : Concept {
    explicit Model(Fn fn) : fn_(std::move(fn)) {}
    void Run() override { fn_(); }
    Fn fn_;
  };
  std::unique_ptr<Concept> impl_;
};

class SequencedTaskRunner {
 public:
  static bool g_has_default;
  static SequencedTaskRunner g_instance;

  static bool HasCurrentDefault() { return g_has_default; }
  static SequencedTaskRunner* GetCurrentDefault() { return &g_instance; }

  void PostTask(Location, OnceClosure task) {
    queue_.push_back(std::move(task));
  }

  size_t PendingCount() const { return queue_.size(); }

  bool RunOne() {
    if (queue_.empty()) return false;
    OnceClosure task = std::move(queue_.front());
    queue_.pop_front();
    std::move(task).Run();
    return true;
  }

  void Drain() {
    while (RunOne()) {
    }
  }

  void Clear() { queue_.clear(); }

 private:
  std::deque<OnceClosure> queue_;
};

bool SequencedTaskRunner::g_has_default = true;
SequencedTaskRunner SequencedTaskRunner::g_instance;

template <typename T>
OnceClosure BindOnce(void (T::*method)(), std::unique_ptr<T> receiver) {
  return OnceClosure([method, receiver = std::move(receiver)]() mutable {
    (receiver.get()->*method)();
  });
}

}

namespace ui {

class BaseWindow {
 public:
  explicit BaseWindow(std::shared_ptr<bool> alive) : alive_(std::move(alive)) {}
  bool IsActive() const {
    if (!*alive_) {
      ++uaf_count;
      return false;
    }
    return active;
  }
  void Activate() {
    if (!*alive_) {
      ++uaf_count;
      return;
    }
    active = true;
    ++activate_calls;
  }

  bool active = false;
  int activate_calls = 0;
  static int uaf_count;

 private:
  std::shared_ptr<bool> alive_;
};

int BaseWindow::uaf_count = 0;

}

namespace content {
class WebContents;
class WebContentsObserver {
 public:
  virtual ~WebContentsObserver() = default;
  virtual void WebContentsDestroyed() {}
  virtual void OnOwnerDestroyed() {}
};
}

namespace tabs {
class TabInterface;
}

class BrowserWindowInterface;
class TabStripModel;

struct TabStripModelChange {};

struct TabStripSelectionChange {
  content::WebContents* old_contents = nullptr;
  content::WebContents* new_contents = nullptr;
  bool active_tab_changed() const { return old_contents != new_contents; }
};

class TabStripModelObserver {
 public:
  virtual void OnTabStripModelChanged(TabStripModel*,
                                      const TabStripModelChange&,
                                      const TabStripSelectionChange&) {}
  static void StopObservingAll(TabStripModelObserver* observer);
  void StartedObserving(TabStripModel* model) { observed_models_.insert(model); }
  void StoppedObserving(TabStripModel* model) { observed_models_.erase(model); }
  void ModelDestroyed(TabStripModel* model);

 protected:
  TabStripModelObserver() = default;
  virtual ~TabStripModelObserver() { StopObservingAll(this); }

 private:
  std::set<TabStripModel*> observed_models_;
};

namespace content {

class WebContents {
 public:
  explicit WebContents(const char* name)
      : name_(name), alive_(std::make_shared<bool>(true)) {}
  ~WebContents() {
    being_destroyed_ = true;
    auto copy = observers_;
    for (auto* observer : copy) {
      observer->WebContentsDestroyed();
    }
    for (auto* observer : observers_) {
      observer->OnOwnerDestroyed();
    }
    *alive_ = false;
  }

  const char* name() const { return name_; }
  base::WeakPtr<WebContents> GetWeakPtr() { return {this, alive_}; }
  bool IsBeingDestroyed() const { return being_destroyed_; }
  void SetBeingDestroyedForTest(bool value) { being_destroyed_ = value; }
  void AddObserver(WebContentsObserver* observer) {
    observers_.push_back(observer);
  }
  void RemoveObserver(WebContentsObserver* observer) {
    observers_.erase(std::remove(observers_.begin(), observers_.end(), observer),
                     observers_.end());
  }
  tabs::TabInterface* tab = nullptr;

 private:
  const char* name_;
  bool being_destroyed_ = false;
  std::shared_ptr<bool> alive_;
  std::vector<WebContentsObserver*> observers_;
};

}

namespace tabs {

class TabInterface {
 public:
  explicit TabInterface(std::unique_ptr<content::WebContents> contents,
                        BrowserWindowInterface* window)
      : contents_(std::move(contents)), window_(window) {
    contents_->tab = this;
  }
  ~TabInterface() { contents_.reset(); }

  static TabInterface* MaybeGetFromContents(content::WebContents* contents) {
    return contents ? contents->tab : nullptr;
  }
  BrowserWindowInterface* GetBrowserWindowInterface() { return window_; }
  void SetBrowserWindowInterface(BrowserWindowInterface* window) {
    window_ = window;
  }
  content::WebContents* GetContents() { return contents_.get(); }
  std::unique_ptr<content::WebContents> ReleaseContents() {
    return std::move(contents_);
  }

 private:
  std::unique_ptr<content::WebContents> contents_;
  BrowserWindowInterface* window_;
};

}

class TabStripModel {
 public:
  static constexpr int kNoTab = -1;

  struct ReentrancyCheck {
    ReentrancyCheck(bool* guard, std::shared_ptr<bool> alive)
        : guard_(guard), alive_(std::move(alive)) {
      if (*guard_) {
        ++g_reentrancy_violations;
      }
      *guard_ = true;
    }
    ~ReentrancyCheck() {
      if (*alive_) {
        *guard_ = false;
      }
    }
    bool* guard_;
    std::shared_ptr<bool> alive_;
  };

  ~TabStripModel() {
    auto copy = observers_;
    for (auto* observer : copy) {
      if (std::find(observers_.begin(), observers_.end(), observer) !=
          observers_.end()) {
        observer->ModelDestroyed(this);
      }
    }
    *alive_ = false;
  }

  void AddObserver(TabStripModelObserver* observer) {
    observers_.push_back(observer);
    observer->StartedObserving(this);
  }

  void RemoveObserver(TabStripModelObserver* observer) {
    observer->StoppedObserving(this);
    observers_.erase(std::remove(observers_.begin(), observers_.end(), observer),
                     observers_.end());
  }

  static int g_reentrancy_violations;
  static int g_activate_tab_calls;
  static bool g_explicit_selection_stolen;

  bool closing_all() const { return closing_all_; }
  void SetClosingAll(bool value) { closing_all_ = value; }

  int count() const { return static_cast<int>(tabs_.size()); }
  bool ContainsIndex(int index) const { return index >= 0 && index < count(); }

  int active_index() const { return active_index_; }

  content::WebContents* GetActiveWebContents() const {
    if (!ContainsIndex(active_index_)) return nullptr;
    return tabs_[active_index_]->GetContents();
  }

  int GetIndexOfWebContents(content::WebContents* contents) const {
    for (int i = 0; i < count(); ++i) {
      if (tabs_[i]->GetContents() == contents) return i;
    }
    return kNoTab;
  }

  tabs::TabInterface* AddTab(std::unique_ptr<tabs::TabInterface> tab,
                             bool activate) {
    content::WebContents* old_active = GetActiveWebContents();
    tabs::TabInterface* raw = tab.get();
    tabs_.push_back(std::move(tab));
    if (activate || active_index_ == kNoTab) {
      active_index_ = count() - 1;
    }
    NotifySelectionChanged(old_active, GetActiveWebContents());
    return raw;
  }

  std::unique_ptr<tabs::TabInterface> DetachTab(int index) {
    assert(ContainsIndex(index));
    content::WebContents* old_active = GetActiveWebContents();
    auto detached = std::move(tabs_[index]);
    tabs_.erase(tabs_.begin() + index);
    if (tabs_.empty()) {
      active_index_ = kNoTab;
    } else if (active_index_ == index) {
      active_index_ = std::min(index, count() - 1);
    } else if (active_index_ > index) {
      --active_index_;
    }
    NotifySelectionChanged(old_active, GetActiveWebContents());
    return detached;
  }

  void ActivateTab(tabs::TabInterface* tab) {
    ReentrancyCheck guard(&reentrancy_guard_, alive_);
    ++g_activate_tab_calls;
    content::WebContents* old_active = GetActiveWebContents();
    const int index = GetIndexOfWebContents(tab->GetContents());
    assert(ContainsIndex(index));
    active_index_ = index;
    NotifySelectionChanged(old_active, GetActiveWebContents());
    if (on_activate_) {
      auto hook = std::move(on_activate_);
      hook();
    }
  }

  void ActivateTabAt(int index) {
    if (!ContainsIndex(index)) {
      ++ui::BaseWindow::uaf_count;
      return;
    }
    ActivateTab(tabs_[index].get());
  }

  void SetOnActivate(std::function<void()> hook) {
    on_activate_ = std::move(hook);
  }

  void DetachAndDeleteWebContentsAt(int index) {
    ReentrancyCheck guard(&reentrancy_guard_, alive_);
    auto detached = DetachTab(index);
    detached.reset();
  }

  void CloseTabs(int index) {
    auto detached = DetachTab(index);
    detached.reset();
  }

  void CloseAllTabs() {
    ReentrancyCheck guard(&reentrancy_guard_, alive_);
    closing_all_ = true;
    std::vector<std::unique_ptr<tabs::TabInterface>> detached;
    while (!tabs_.empty()) {
      detached.push_back(DetachTab(count() - 1));
    }
    detached.clear();
  }

  void ExecuteCloseTabs(int index) {
    ReentrancyCheck guard(&reentrancy_guard_, alive_);
    CloseTabs(index);
  }

 private:
  void NotifySelectionChanged(content::WebContents* old_contents,
                              content::WebContents* new_contents) {
    if (old_contents == new_contents) return;
    TabStripModelChange change;
    TabStripSelectionChange selection{old_contents, new_contents};
    auto copy = observers_;
    for (auto* observer : copy) {
      if (std::find(observers_.begin(), observers_.end(), observer) !=
          observers_.end()) {
        observer->OnTabStripModelChanged(this, change, selection);
      }
    }
  }

  std::shared_ptr<bool> alive_ = std::make_shared<bool>(true);
  std::vector<TabStripModelObserver*> observers_;
  std::vector<std::unique_ptr<tabs::TabInterface>> tabs_;
  int active_index_ = kNoTab;
  bool closing_all_ = false;
  bool reentrancy_guard_ = false;
  std::function<void()> on_activate_;
};

void TabStripModelObserver::StopObservingAll(TabStripModelObserver* observer) {
  while (!observer->observed_models_.empty()) {
    (*observer->observed_models_.begin())->RemoveObserver(observer);
  }
}

void TabStripModelObserver::ModelDestroyed(TabStripModel* model) {
  model->RemoveObserver(this);
}

int TabStripModel::g_reentrancy_violations = 0;
int TabStripModel::g_activate_tab_calls = 0;
bool TabStripModel::g_explicit_selection_stolen = false;

class BrowserWindowInterface {
 public:
  BrowserWindowInterface()
      : alive_(std::make_shared<bool>(true)), window_(alive_) {}
  ~BrowserWindowInterface() { *alive_ = false; }

  TabStripModel* GetTabStripModel() { return &strip_; }
  ui::BaseWindow* GetWindow() { return &window_; }
  base::WeakPtr<BrowserWindowInterface> GetWeakPtr() {
    if (return_null_weak_ptr) return nullptr;
    return {this, alive_};
  }

  bool return_null_weak_ptr = false;

 private:
  std::shared_ptr<bool> alive_;
  ui::BaseWindow window_;
  TabStripModel strip_;
};

namespace back_to_opener {

class TabCloseObserver : public content::WebContentsObserver {
 public:
  TabCloseObserver(content::WebContents* web_contents,
                   base::WeakPtr<content::WebContents> opener)
      : web_contents_(web_contents), opener_web_contents_(std::move(opener)) {
    web_contents_->AddObserver(this);
  }
  ~TabCloseObserver() override {
    if (web_contents_) {
      web_contents_->RemoveObserver(this);
    }
  }

  void OnOwnerDestroyed() override { web_contents_ = nullptr; }
  void WebContentsDestroyed() override;

  content::WebContents* web_contents_ = nullptr;
  bool close_was_cancelled_ = false;
  base::TimeTicks close_start_time_;
  base::WeakPtr<content::WebContents> opener_web_contents_;
};
'''

HARNESS_TAIL = r'''
}

using back_to_opener::TabCloseObserver;

static void ResetGlobals() {
  base::g_uma_count = 0;
  base::SequencedTaskRunner::g_has_default = true;
  base::SequencedTaskRunner::g_instance.Clear();
  ui::BaseWindow::uaf_count = 0;
  TabStripModel::g_reentrancy_violations = 0;
  TabStripModel::g_activate_tab_calls = 0;
  TabStripModel::g_explicit_selection_stolen = false;
}

static content::WebContents* AddNewTab(BrowserWindowInterface* win,
                                       const char* name,
                                       bool activate) {
  auto wc = std::make_unique<content::WebContents>(name);
  content::WebContents* raw = wc.get();
  win->GetTabStripModel()->AddTab(
      std::make_unique<tabs::TabInterface>(std::move(wc), win), activate);
  return raw;
}

static void RunTargetedTests(bool patched) {
  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    auto* other = AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(2);
    if (patched) {
      assert(TabStripModel::g_reentrancy_violations == 0);
      assert(win->GetTabStripModel()->GetActiveWebContents() == other);
      assert(win->GetWindow()->activate_calls == 0);
      assert(base::SequencedTaskRunner::g_instance.PendingCount() == 1);
      base::SequencedTaskRunner::g_instance.Drain();
      assert(win->GetTabStripModel()->GetActiveWebContents() == opener);
      assert(win->GetWindow()->activate_calls == 1);
      assert(base::g_uma_count == 1);
    } else {
      assert(TabStripModel::g_reentrancy_violations > 0);
    }
  }

  if (!patched) return;

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(1);
    assert(TabStripModel::g_reentrancy_violations == 0);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(TabStripModel::g_activate_tab_calls == 0);
    assert(win->GetTabStripModel()->GetActiveWebContents() == opener);
    assert(win->GetWindow()->activate_calls == 1);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->CloseAllTabs();
    assert(TabStripModel::g_reentrancy_violations == 0);
    assert(base::SequencedTaskRunner::g_instance.PendingCount() == 0);
    assert(win->GetWindow()->activate_calls == 0);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->ExecuteCloseTabs(2);
    assert(TabStripModel::g_reentrancy_violations == 0);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(win->GetTabStripModel()->GetActiveWebContents() == opener);
    assert(win->GetWindow()->activate_calls == 1);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(2);
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(0);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(TabStripModel::g_activate_tab_calls == 0);
    assert(win->GetWindow()->activate_calls == 0);
    assert(ui::BaseWindow::uaf_count == 0);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(2);
    opener->SetBeingDestroyedForTest(true);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(TabStripModel::g_activate_tab_calls == 0);
    assert(win->GetWindow()->activate_calls == 0);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(2);
    win->GetTabStripModel()->SetClosingAll(true);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(TabStripModel::g_activate_tab_calls == 0);
    assert(win->GetWindow()->activate_calls == 0);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(2);
    win.reset();
    base::SequencedTaskRunner::g_instance.Drain();
    assert(TabStripModel::g_activate_tab_calls == 0);
    assert(ui::BaseWindow::uaf_count == 0);
  }

  {
    ResetGlobals();
    auto w1 = std::make_unique<BrowserWindowInterface>();
    auto w2 = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(w1.get(), "O", false);
    AddNewTab(w1.get(), "X", false);
    auto* dest = AddNewTab(w1.get(), "D", true);
    auto* y = AddNewTab(w2.get(), "Y", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    w1->GetTabStripModel()->DetachAndDeleteWebContentsAt(2);
    auto moved = w1->GetTabStripModel()->DetachTab(0);
    moved->SetBrowserWindowInterface(w2.get());
    w2->GetTabStripModel()->AddTab(std::move(moved), false);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(w2->GetTabStripModel()->GetActiveWebContents() == y);
    assert(w2->GetWindow()->activate_calls == 0);
  }

  {
    ResetGlobals();
    auto w1 = std::make_unique<BrowserWindowInterface>();
    auto w2 = std::make_unique<BrowserWindowInterface>();
    auto* dest = AddNewTab(w1.get(), "D", true);
    AddNewTab(w2.get(), "Y", true);
    auto* opener = AddNewTab(w2.get(), "O", false);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    w1->GetTabStripModel()->DetachAndDeleteWebContentsAt(0);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(w2->GetTabStripModel()->GetActiveWebContents() == opener);
    assert(w2->GetWindow()->activate_calls == 1);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    auto* z = AddNewTab(win.get(), "Z", false);
    auto* x = AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(3);
    assert(win->GetTabStripModel()->GetActiveWebContents() == x);
    win->GetTabStripModel()->ActivateTabAt(1);
    assert(win->GetTabStripModel()->GetActiveWebContents() == z);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(win->GetTabStripModel()->GetActiveWebContents() == z);
    assert(win->GetWindow()->activate_calls == 0);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    auto* z = AddNewTab(win.get(), "Z", false);
    auto* x = AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(3);
    assert(win->GetTabStripModel()->GetActiveWebContents() == x);
    win->GetTabStripModel()->ActivateTabAt(1);
    assert(win->GetTabStripModel()->GetActiveWebContents() == z);
    win->GetTabStripModel()->ActivateTabAt(2);
    assert(win->GetTabStripModel()->GetActiveWebContents() == x);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(win->GetTabStripModel()->GetActiveWebContents() == x);
    assert(win->GetWindow()->activate_calls == 0);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    auto* x = AddNewTab(win.get(), "X", false);
    auto* z = AddNewTab(win.get(), "Z", false);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(1);
    assert(win->GetTabStripModel()->GetActiveWebContents() == x);
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(1);
    assert(win->GetTabStripModel()->GetActiveWebContents() == z);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(win->GetTabStripModel()->GetActiveWebContents() == z);
    assert(win->GetWindow()->activate_calls == 0);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(2);
    win->GetTabStripModel()->SetOnActivate([&win]() { win.reset(); });
    base::SequencedTaskRunner::g_instance.Drain();
    assert(ui::BaseWindow::uaf_count == 0);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    obs.close_was_cancelled_ = true;
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(2);
    assert(base::g_uma_count == 0);
    assert(base::SequencedTaskRunner::g_instance.PendingCount() == 0);
  }

  {
    ResetGlobals();
    base::SequencedTaskRunner::g_has_default = false;
    auto win = std::make_unique<BrowserWindowInterface>();
    auto* opener = AddNewTab(win.get(), "O", false);
    AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(2);
    assert(TabStripModel::g_reentrancy_violations == 0);
    assert(base::SequencedTaskRunner::g_instance.PendingCount() == 0);
  }

  {
    ResetGlobals();
    auto win = std::make_unique<BrowserWindowInterface>();
    win->return_null_weak_ptr = true;
    auto* opener = AddNewTab(win.get(), "O", false);
    AddNewTab(win.get(), "X", false);
    auto* dest = AddNewTab(win.get(), "D", true);
    TabCloseObserver obs(dest, opener->GetWeakPtr());
    win->GetTabStripModel()->DetachAndDeleteWebContentsAt(2);
    base::SequencedTaskRunner::g_instance.Drain();
    assert(win->GetTabStripModel()->GetActiveWebContents() == opener);
    assert(win->GetWindow()->activate_calls == 1);
  }
}

struct WalkWorld {
  std::unique_ptr<BrowserWindowInterface> w1;
  std::unique_ptr<BrowserWindowInterface> w2;
  content::WebContents* opener = nullptr;
  content::WebContents* x = nullptr;
  content::WebContents* z = nullptr;
  content::WebContents* dest = nullptr;
  std::unique_ptr<TabCloseObserver> obs;
  bool dest_closed = false;
  bool opener_moved = false;
  bool user_selected_other = false;
  content::WebContents* explicit_choice = nullptr;

  WalkWorld() {
    w1 = std::make_unique<BrowserWindowInterface>();
    w2 = std::make_unique<BrowserWindowInterface>();
    opener = AddNewTab(w1.get(), "O", false);
    z = AddNewTab(w1.get(), "Z", false);
    x = AddNewTab(w1.get(), "X", false);
    dest = AddNewTab(w1.get(), "D", true);
    AddNewTab(w2.get(), "Y", true);
    obs = std::make_unique<TabCloseObserver>(dest, opener->GetWeakPtr());
  }

  std::pair<BrowserWindowInterface*, int> Find(content::WebContents* target) {
    if (!target) return {nullptr, TabStripModel::kNoTab};
    if (w1) {
      int idx = w1->GetTabStripModel()->GetIndexOfWebContents(target);
      if (idx != TabStripModel::kNoTab) return {w1.get(), idx};
    }
    if (w2) {
      int idx = w2->GetTabStripModel()->GetIndexOfWebContents(target);
      if (idx != TabStripModel::kNoTab) return {w2.get(), idx};
    }
    return {nullptr, TabStripModel::kNoTab};
  }

  void CheckExplicitSelectionNotStolen() {
    if (user_selected_other && explicit_choice) {
      auto [win, idx] = Find(explicit_choice);
      if (win &&
          win->GetTabStripModel()->GetActiveWebContents() != explicit_choice) {
        TabStripModel::g_explicit_selection_stolen = true;
      }
    }
  }

  void Step(int action) {
    switch (action) {
      case 0:
        if (!dest_closed) {
          auto [win, idx] = Find(dest);
          if (win) {
            dest_closed = true;
            dest = nullptr;
            win->GetTabStripModel()->DetachAndDeleteWebContentsAt(idx);
          }
        }
        break;
      case 1:
        if (!dest_closed) {
          auto [win, idx] = Find(dest);
          if (win) {
            dest_closed = true;
            dest = nullptr;
            win->GetTabStripModel()->CloseTabs(idx);
          }
        }
        break;
      case 2:
        if (!dest_closed) {
          auto [win, idx] = Find(dest);
          if (win) {
            dest_closed = true;
            dest = nullptr;
            win->GetTabStripModel()->ExecuteCloseTabs(idx);
          }
        }
        break;
      case 3:
        if (w1 && !dest_closed) {
          dest_closed = true;
          dest = nullptr;
          opener = nullptr;
          x = nullptr;
          z = nullptr;
          w1->GetTabStripModel()->CloseAllTabs();
        }
        break;
      case 4: {
        auto [win, idx] = Find(z);
        if (win) {
          const bool changed =
              win->GetTabStripModel()->GetActiveWebContents() != z;
          win->GetTabStripModel()->ActivateTabAt(idx);
          if (dest_closed && changed) {
            user_selected_other = true;
            explicit_choice = z;
          }
        }
        break;
      }
      case 5: {
        auto [win, idx] = Find(opener);
        if (win) {
          opener = nullptr;
          win->GetTabStripModel()->DetachAndDeleteWebContentsAt(idx);
        }
        break;
      }
      case 6: {
        auto [win, idx] = Find(x);
        if (win) {
          x = nullptr;
          win->GetTabStripModel()->DetachAndDeleteWebContentsAt(idx);
        }
        break;
      }
      case 7:
        if (!opener_moved && w1 && w2) {
          int idx = w1->GetTabStripModel()->GetIndexOfWebContents(opener);
          if (idx != TabStripModel::kNoTab) {
            auto moved = w1->GetTabStripModel()->DetachTab(idx);
            moved->SetBrowserWindowInterface(w2.get());
            w2->GetTabStripModel()->AddTab(std::move(moved), false);
            opener_moved = true;
          }
        }
        break;
      case 8:
        if (w2) {
          if (opener_moved) opener = nullptr;
          w2.reset();
        }
        break;
      case 9:
        base::SequencedTaskRunner::g_instance.Drain();
        CheckExplicitSelectionNotStolen();
        break;
    }
  }
};

int main(int, char** argv) {
  const bool patched = !std::strcmp(argv[1], "patched");
  RunTargetedTests(patched);

  int walked = 0;
  int violations = 0;
  int uafs = 0;
  int stolen = 0;
  constexpr int kActions = 10;
  constexpr int kDepth = 4;
  int total = 1;
  for (int i = 0; i < kDepth; ++i) total *= kActions;
  for (int code = 0; code < total; ++code) {
    ResetGlobals();
    WalkWorld world;
    int rest = code;
    for (int i = 0; i < kDepth; ++i, rest /= kActions) {
      world.Step(rest % kActions);
    }
    base::SequencedTaskRunner::g_instance.Drain();
    world.CheckExplicitSelectionNotStolen();
    ++walked;
    violations += TabStripModel::g_reentrancy_violations;
    uafs += ui::BaseWindow::uaf_count;
    if (TabStripModel::g_explicit_selection_stolen) ++stolen;
  }

  std::printf("walked=%d violations=%d uafs=%d stolen=%d\n", walked, violations,
              uafs, stolen);
  return 0;
}
'''


def parse_hunks(text):
    hunks = []
    current = None
    for line in text.splitlines():
        if line.startswith('@@ '):
            current = []
            hunks.append(current)
        elif current is not None:
            current.append(line)
    return hunks


def side_lines(hunk, sign):
    return [line[1:] for line in hunk if line.startswith((' ', sign))]


def find_hunk(hunks, marker):
    for hunk in hunks:
        if any(marker in line for line in hunk):
            return hunk
    raise AssertionError(f'missing hunk containing {marker!r}')


def extract_code(patched):
    hunks = parse_hunks(PATCH.read_text(encoding='utf-8'))
    sign = '+' if patched else '-'
    helper = ''
    if patched:
        helper = '\n'.join(side_lines(find_hunk(hunks, 'class PendingOpenerActivation'), sign))
        helper = helper[helper.index('namespace {'):helper.index('void TabCloseObserver::WebContentsDestroyed() {')]
    part3 = '\n'.join(side_lines(find_hunk(hunks, 'UmaHistogramLongTimes'), sign))
    part4 = '\n'.join(side_lines(find_hunk(hunks, 'base::SequencedTaskRunner::HasCurrentDefault()'), sign))
    part4 = part4[:part4.index('\nvoid TabCloseObserver::MarkCloseCancelled() {')]
    gap_start = '''void TabCloseObserver::WebContentsDestroyed() {
  if (close_was_cancelled_) {
    return;
  }

  base::TimeDelta close_duration = base::TimeTicks::Now() - close_start_time_;'''
    gap_mid = '''    return;
  }

  BrowserWindowInterface* opener_window =
      opener_tab->GetBrowserWindowInterface();
  if (!opener_window) {
    return;'''
    return '\n'.join([helper, gap_start, part3, gap_mid, part4])


class BackToOpenerDeferredActivationTests(unittest.TestCase):
    def test_every_platform_applies_the_patch_before_layers(self):
        lines = [raw.split() for raw in SERIES.read_text(encoding='utf-8').splitlines()]
        names = [fields[1] for fields in lines if len(fields) >= 2]
        self.assertIn(['chromium', NAME], lines)
        self.assertLess(names.index(NAME), names.index('engine/chromium'))
        self.assertIn(NAME, WINDOWS_ACCEPTED.read_text(encoding='utf-8').splitlines())

    @unittest.skipUnless(COMPILER, 'requires a C++ compiler')
    def test_patched_defers_activation_and_upstream_reenters(self):
        with tempfile.TemporaryDirectory(prefix='ardia-back-to-opener-') as root:
            results = {}
            for mode, patched in (('upstream', False), ('patched', True)):
                source = Path(root, f'{mode}.cc')
                binary = Path(root, mode)
                source.write_text(HARNESS_HEAD + extract_code(patched) + HARNESS_TAIL, encoding='utf-8')
                subprocess.run(
                    [COMPILER, '-std=c++20', '-Wall', '-Werror', str(source), '-o', str(binary)],
                    check=True,
                )
                ran = subprocess.run([str(binary), mode], check=True, capture_output=True, text=True, timeout=60)
                results[mode] = dict(field.split('=', 1) for field in ran.stdout.split())

        self.assertGreater(int(results['upstream']['violations']), 0)
        self.assertGreater(int(results['patched']['walked']), 500)
        self.assertEqual(results['patched']['violations'], '0')
        self.assertEqual(results['patched']['uafs'], '0')
        self.assertEqual(results['patched']['stolen'], '0')


if __name__ == '__main__':
    unittest.main()
