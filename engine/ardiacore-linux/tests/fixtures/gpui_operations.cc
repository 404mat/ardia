#include "values.h"

#include <cassert>
#include <optional>
#include <set>
#include <functional>
#include <tuple>

namespace base {
template<class Signature> class OnceCallback;
template<class... Args> class OnceCallback<void(Args...)> {
  struct Callable { virtual ~Callable() = default; virtual void Run(Args... args) = 0; };
  template<class F> struct Function : Callable {
    F function;
    explicit Function(F value) : function(std::move(value)) {}
    void Run(Args... args) override { function(std::forward<Args>(args)...); }
  };
  std::unique_ptr<Callable> function;
 public:
  template<class F> OnceCallback(F value) : function(std::make_unique<Function<F>>(std::move(value))) {}
  OnceCallback(OnceCallback&&) = default;
  void Run(Args... args) { auto call = std::move(function); call->Run(std::forward<Args>(args)...); }
};
template<class F, class... Bound> auto BindOnce(F function, Bound... bound) {
  return [function, args = std::make_tuple(std::move(bound)...)](auto&&... rest) mutable {
    return std::apply([&](auto&&... values) {
      return std::invoke(function, std::move(values)..., std::forward<decltype(rest)>(rest)...);
    }, args);
  };
}

template<class T> struct AutoReset {
  T* target;
  T before;
  AutoReset(T* target, T value) : target(target), before(*target) { *target = value; }
  ~AutoReset() { *target = before; }
};
struct Time { static Time Now() { return {}; } };
struct TimeTicks { static TimeTicks Now() { return {}; } };
}

struct Profile {
  bool off_the_record = false;
  bool ShutdownStarted() const { return false; }
  bool IsOffTheRecord() const { return off_the_record; }
};
Profile regular;
Profile other;
Profile private_profile{true};
bool private_loaded = true;
bool new_loaded = false;
std::vector<base::OnceCallback<void(Profile*)>> loads;
void ResolveDesktopProfile(std::string_view name, bool create_private,
                           base::OnceCallback<void(Profile*)> done) {
  assert((name == "New" && !create_private) || (name == "@Work" && create_private));
  loads.push_back(std::move(done));
}
Profile* LoadedDesktopProfile(std::string_view name) {
  if (name == "New" && new_loaded) return &other;
  if (name == "Work") return &regular;
  if (name == "Other") return &other;
  if (name == "@Work" && private_loaded) return &private_profile;
  return nullptr;
}

namespace content {
struct WebContents {
  Profile* profile;
  std::vector<int> history;
  int selected = 0;
  bool clone_fails = false;
  Profile* GetBrowserContext() { return profile; }
  std::unique_ptr<WebContents> Clone() {
    return clone_fails ? nullptr : std::make_unique<WebContents>(*this);
  }
};
}

namespace ardia::tab_restore_internal {
struct SavedNavigations { int selected = 1; std::vector<int> entries = {11, 22, 33}; };
std::optional<SavedNavigations> UnpackNavigations(const std::string& state) {
  return state == "valid" ? std::optional(SavedNavigations()) : std::nullopt;
}
}

namespace sessions { struct SerializedUserAgentOverride {}; }
namespace AddTabTypes { constexpr int ADD_NONE = 0; }
struct TabStripModel {
  std::vector<std::unique_ptr<content::WebContents>> contents;
  int count() const { return contents.size(); }
  void InsertWebContentsAt(int at, std::unique_ptr<content::WebContents> tab, int flags) {
    assert(at == count() && flags == AddTabTypes::ADD_NONE);
    contents.push_back(std::move(tab));
  }
};
struct Browser {
  Profile* profile;
  TabStripModel model;
  bool closed = false;
  TabStripModel* GetTabStripModel() { return &model; }
  Browser* GetWindow() { return this; }
  void Close() { closed = true; }
};
namespace chrome {
content::WebContents* AddRestoredTab(Browser* browser, const std::vector<int>& entries,
    int at, int selected, std::string, std::nullopt_t, bool foreground, bool pinned,
    base::TimeTicks, base::Time, std::nullptr_t, sessions::SerializedUserAgentOverride,
    std::initializer_list<int>, bool, std::nullopt_t) {
  assert(!foreground && !pinned);
  auto tab = std::make_unique<content::WebContents>();
  tab->profile = browser->profile;
  tab->history = entries;
  tab->selected = selected;
  auto* raw = tab.get();
  browser->model.InsertWebContentsAt(at, std::move(tab), AddTabTypes::ADD_NONE);
  return raw;
}
}
struct AppTabObserver {
  static AppTabObserver* Bind(content::WebContents*, const std::string&) {
    static AppTabObserver observer;
    return &observer;
  }
  static int TabIdOf(content::WebContents*) { return 42; }
  void NoteNavigation() {}
};
struct AppReply {
  std::shared_ptr<base::Value> result;
  void SendError(std::string_view error) { *result = base::Value(std::string(error)); }
  void SendDict(base::DictValue value) { *result = base::Value(std::move(value)); }
  void SendValue(base::Value value) { *result = std::move(value); }
};
std::string StringArg(const base::DictValue& args, std::string_view key) {
  const auto* value = args.FindString(key);
  return value ? *value : std::string();
}
base::DictValue OkDict() { base::DictValue result; result.Set("ok", true); return result; }
struct AttachedWindows {
  std::set<uint64_t> handles{1};
  bool Contains(uint64_t handle) { return handles.contains(handle); }
};
struct Host {
  using LinuxAppHost = Host;
  struct WeakFactory { Host* host; Host* GetWeakPtr() { return host; } } weak_factory_{this};
  void RunProfileOperation(base::DictValue, AppReply reply, Profile*) { reply.SendError("unused"); }
  void ReleaseProfile(std::string_view) {}
  void OpenExtensionView(const base::DictValue&, uint64_t, AppReply) { assert(false); }

  struct Hosted { std::string owner_key; };
  AttachedWindows attached_windows_;
  std::map<std::string, content::WebContents*> tabs_;
  std::map<Browser*, Hosted> hosted_;
  std::vector<std::unique_ptr<Browser>> browsers;
  bool creating_tab_ = false;
  int next_browser = 0;
  content::WebContents* FindTab(const std::string& key) {
    auto found = tabs_.find(key);
    return found == tabs_.end() ? nullptr : found->second;
  }
  Browser* NewPage(uint64_t parent, Profile* profile) {
    assert(parent == 1);
    ++next_browser;
    browsers.push_back(std::make_unique<Browser>());
    Browser* browser = browsers.back().get();
    browser->profile = profile;
    hosted_[browser] = {};
    return browser;
  }
  void DetachWindow(uint64_t) {}
  ARDIA_HOST_METHODS
};

int main() {
  Host host;
  content::WebContents source{&regular, {10, 20, 30}, 1, false};
  content::WebContents private_source{&private_profile, {40, 50}, 0, false};
  host.tabs_["source"] = &source;
  host.tabs_["private"] = &private_source;
  auto invoke = [&](const char* op, const char* key, const char* from, const char* profile,
                    const char* state = "", uint64_t window = 1) {
    base::DictValue args;
    args.Set("op", op);
    args.Set("key", key);
    args.Set("source", from);
    args.Set("profile", profile);
    args.Set("state", state);
    auto value = std::make_shared<base::Value>();
    host.DispatchWindowOp(args, window, AppReply{value});
    return value;
  };
  auto duplicated = invoke("duplicateTab", "copy", "source", "Work");
  assert(duplicated->is_dict());
  auto* copy = host.FindTab("copy");
  assert(copy && copy != &source && copy->history == source.history && copy->selected == 1);
  assert(host.hosted_.begin()->second.owner_key == "copy");
  assert(!host.creating_tab_);
  for (auto [from, profile] : {std::pair{"source", "Other"}, {"source", "@Work"},
                              {"private", "Work"}, {"missing", "Work"}, {"source", "missing"}}) {
    assert(invoke("duplicateTab", "refused", from, profile)->is_string());
    assert(!host.FindTab("refused"));
  }
  assert(invoke("duplicateTab", "copy", "source", "Work")->is_string());
  assert(invoke("duplicateTab", "closed", "source", "Work", "", 2)->is_string());
  assert(host.next_browser == 1);
  auto restored = invoke("restoreTab", "restored", "", "Work", "valid");
  assert(restored->is_dict());
  assert(host.FindTab("restored")->history == std::vector<int>({11, 22, 33}));
  assert(host.FindTab("restored")->selected == 1);
  assert(invoke("restoreTab", "invalid", "", "Work", "broken")->is_none());
  assert(!host.FindTab("invalid") && host.next_browser == 2);
  assert(invoke("duplicateTab", "private-copy", "private", "@Work")->is_dict());
  assert(host.FindTab("private-copy")->profile == &private_profile);
  auto load_result = std::make_shared<base::Value>();
  base::DictValue load;
  load.Set("op", "load");
  load.Set("profile", "New");
  host.DispatchProfileOp(load, AppReply{load_result});
  assert(load_result->is_none() && loads.size() == 1);
  assert(invoke("restoreTab", "first", "", "New", "valid")->is_string());
  new_loaded = true;
  loads.front().Run(&other);
  assert(load_result->is_dict() && *load_result->GetDict().FindString("profile") == "New");
  assert(invoke("restoreTab", "first", "", "New", "valid")->is_dict());
  assert(host.FindTab("first")->profile == &other);
  private_loaded = false;
  auto otr_result = std::make_shared<base::Value>();
  base::DictValue otr;
  otr.Set("op", "offTheRecord");
  otr.Set("profile", "Work");
  host.DispatchProfileOp(otr, AppReply{otr_result});
  assert(otr_result->is_none() && loads.size() == 2);
  assert(invoke("restoreTab", "private-reopened", "", "@Work", "valid")->is_string());
  private_loaded = true;
  loads.back().Run(&private_profile);
  assert(otr_result->is_dict() && *otr_result->GetDict().FindString("profile") == "@Work");
  assert(invoke("restoreTab", "private-reopened", "", "@Work", "valid")->is_dict());
  assert(host.FindTab("private-reopened")->profile == &private_profile);
  source.clone_fails = true;
  assert(invoke("duplicateTab", "failed", "source", "Work")->is_none());
  assert(!host.FindTab("failed") && host.browsers.back()->closed);
}
