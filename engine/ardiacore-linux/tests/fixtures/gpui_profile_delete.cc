#include "values.h"

#include <cassert>
#include <deque>
#include <functional>
#include <set>
#include <tuple>

#define FROM_HERE 0

namespace base {
using FilePath = std::string;
using OnceClosure = std::function<void()>;
inline std::deque<OnceClosure> tasks;
template<class T> struct WeakPtr {
  T* pointer = nullptr;
  std::weak_ptr<bool> live;
  explicit operator bool() const { auto alive = live.lock(); return alive && *alive; }
  T* get() const { return *this ? pointer : nullptr; }
  T* operator->() const { return get(); }
  T& operator*() const { return *get(); }
};
template<class T> struct WeakPtrFactory {
  inline static T* last = nullptr;
  T* target;
  std::shared_ptr<bool> live = std::make_shared<bool>(true);
  explicit WeakPtrFactory(T* value) : target(value) { last = value; }
  ~WeakPtrFactory() { *live = false; }
  WeakPtr<T> GetWeakPtr() { return {target, live}; }
};
template<class Signature> struct RepeatingCallback;
template<class R, class... Args> struct RepeatingCallback<R(Args...)> {
  std::function<R(Args...)> callback;
  template<class F> RepeatingCallback(F fn) : callback(std::move(fn)) {}
  R Run(Args... args) const { return callback(args...); }
};
template<class F, class T, class... Bound> auto BindOnce(F function, WeakPtr<T> weak, Bound... bound) {
  return [function, weak, args = std::make_tuple(std::move(bound)...)](auto&&... rest) mutable {
    if (!weak) return;
    std::apply([&](auto&&... values) {
      std::invoke(function, weak.get(), std::move(values)..., std::forward<decltype(rest)>(rest)...);
    }, args);
  };
}
template<class... Args> auto BindRepeating(Args... args) { return BindOnce(std::move(args)...); }
inline auto DoNothing() { return [] {}; }
inline int Seconds(int value) { return value * 1000; }
inline int Milliseconds(int value) { return value; }
struct SingleThreadTaskRunner {
  static SingleThreadTaskRunner* GetCurrentDefault() { static SingleThreadTaskRunner runner; return &runner; }
  template<class F> void PostTask(int, F fn) { tasks.push_back(std::move(fn)); }
};
struct OneShotTimer {
  OnceClosure callback;
  template<class F> void Start(int, int, F fn) { callback = std::move(fn); }
  void Stop() { callback = {}; }
  bool IsRunning() const { return static_cast<bool>(callback); }
};
using RepeatingTimer = OneShotTimer;
using CancelCallback = std::function<void(const FilePath&)>;
struct CallbackListSubscription { std::shared_ptr<CancelCallback> registered; };
template<class Source, class Observer> struct ScopedObservation {
  Source* source = nullptr;
  Observer* observer;
  explicit ScopedObservation(Observer* value) : observer(value) {}
  void Observe(Source* value) { source = value; }
  void Reset() { source = nullptr; }
};
void Drain() { while (!tasks.empty()) { auto task = std::move(tasks.front()); tasks.pop_front(); task(); } }
}

struct Profile {
  base::FilePath path = "Work";
  std::vector<Profile*> private_profiles;
  base::WeakPtrFactory<Profile> weak{this};
  const base::FilePath& GetPath() const { return path; }
  base::WeakPtr<Profile> GetWeakPtr() { return weak.GetWeakPtr(); }
  std::vector<Profile*> GetAllOffTheRecordProfiles() { return private_profiles; }
  bool HasAnyOffTheRecordProfile() { return !private_profiles.empty(); }
  Profile* GetOriginalProfile() { return this; }
};
struct ProfileManagerObserver {
  virtual ~ProfileManagerObserver() = default;
  virtual void OnProfileMarkedForPermanentDeletion(Profile*) {}
  virtual void OnProfileManagerDestroying() {}
};
struct BrowserWindowInterface {
  enum class ClosingStatus { kDeniedByUser, kDeniedByPolicy, kDeniedUnloadHandlersNeedTime };
  Profile* profile;
  int closes = 0;
  base::WeakPtrFactory<BrowserWindowInterface> weak{this};
  explicit BrowserWindowInterface(Profile* value) : profile(value) {}
  Profile* GetProfile() { return profile; }
  auto GetWeakPtr() { return weak.GetWeakPtr(); }
  BrowserWindowInterface* GetWindow() { return this; }
  void Close() { ++closes; }
};
struct UnloadController {
  inline static std::map<BrowserWindowInterface*, UnloadController> controllers;
  bool confirmed = false;
  int resets = 0;
  std::function<void(bool)> pending;
  static UnloadController* From(BrowserWindowInterface* browser) { return &controllers[browser]; }
  bool RunBeforeUnloadForShutdown(bool skip, std::function<void(bool)> answer) {
    assert(!skip);
    if (confirmed) return false;
    pending = std::move(answer);
    return true;
  }
  void ResetBeforeUnloadForShutdown() { ++resets; pending = {}; confirmed = false; }
  base::CallbackListSubscription RegisterBrowserCloseCancelled(
      std::function<void(BrowserWindowInterface*, BrowserWindowInterface::ClosingStatus)>) { return {}; }
  void Answer(bool value) { confirmed = value; auto done = std::move(pending); done(value); }
};
struct BrowserCollectionObserver {
  virtual ~BrowserCollectionObserver() = default;
  virtual void OnBrowserClosed(BrowserWindowInterface*) {}
  virtual void OnBrowserCreated(BrowserWindowInterface*) {}
};
struct GlobalBrowserCollection {
  std::vector<BrowserWindowInterface*> browsers;
  static GlobalBrowserCollection* GetInstance() { static GlobalBrowserCollection collection; return &collection; }
  template<class F> void ForEach(F fn) { for (auto* browser : browsers) if (!fn(browser)) break; }
};
enum class ProfileKeepAliveOrigin {
  kProfileDeletionProcess, kWaitingForFirstBrowserWindow, kBrowserWindow, kOffTheRecordProfile, kForeign
};
struct ScopedProfileKeepAlive { ScopedProfileKeepAlive(Profile*, ProfileKeepAliveOrigin) {} };
namespace ProfileMetrics { constexpr int DELETE_PROFILE_SETTINGS = 1; }
inline std::weak_ptr<base::CancelCallback> cancellation;
inline base::CallbackListSubscription AddProfileDeletionCancelledCallback(base::CancelCallback callback) {
  auto registered = std::make_shared<base::CancelCallback>(std::move(callback));
  cancellation = registered;
  return {registered};
}
inline std::set<base::FilePath> marked;
inline bool IsProfileDirectoryMarkedForDeletion(const base::FilePath& path) { return marked.contains(path); }
std::set<base::FilePath>& DeletingDesktopProfiles() { static std::set<base::FilePath> deleting; return deleting; }
struct ProfileManager {
  int marks = 0;
  std::map<ProfileKeepAliveOrigin, int> keepalives;
  ProfileManager& GetDeleteProfileHelper() { return *this; }
  void MaybeScheduleProfileForDeletion(const base::FilePath&, std::function<void()>, int) { ++marks; }
  void ClearFirstBrowserWindowKeepAlive(Profile*) {}
  auto GetKeepAlivesByPath(const base::FilePath&) { return keepalives; }
};
struct BrowserProcess {
  ProfileManager manager;
  ProfileManager* profile_manager() { return &manager; }
};
BrowserProcess process;
BrowserProcess* g_browser_process = &process;
namespace ardia { bool UsesBrowserOwnedPrivateProfileLifetime(Profile*) { return false; } }
namespace ProfileDestroyer {
inline int destroyed = 0;
void DestroyOTRProfileWhenAppropriate(Profile*) { ++destroyed; }
}
struct Result { int calls = 0; bool deleted = false; std::string error; };
struct AppReply {
  Result* result;
  void SendError(std::string error) { ++result->calls; result->error = std::move(error); }
  void SendDict(base::DictValue value) { ++result->calls; result->deleted = value.Find("deleted")->GetBool(); }
};

ARDIA_PROFILE_DELETE

int main() {
  Profile profile;
  BrowserWindowInterface browser{&profile};
  GlobalBrowserCollection::GetInstance()->browsers = {&browser};
  bool exclusive = true;
  Result success;
  ProfileDeletion::Start(&profile, [&](Profile*) { return exclusive; }, {&success});
  auto* operation = base::WeakPtrFactory<ProfileDeletion>::last;
  assert(DeletingDesktopProfiles().contains("Work"));
  Result duplicate;
  ProfileDeletion::Start(&profile, [](Profile*) { return true; }, {&duplicate});
  assert(duplicate.calls == 1 && !duplicate.error.empty());
  auto deadline_already_posted = operation->timeout_.callback;
  UnloadController::From(&browser)->Answer(true);
  base::Drain();
  assert(browser.closes == 1 && process.manager.marks == 0 && success.calls == 0);
  assert(!operation->timeout_.callback);
  deadline_already_posted();
  base::Drain();
  assert(success.calls == 0);
  GlobalBrowserCollection::GetInstance()->browsers.clear();
  Profile private_profile;
  private_profile.path = "@Work";
  profile.private_profiles = {&private_profile};
  operation->OnBrowserClosed(&browser);
  base::Drain();
  assert(ProfileDestroyer::destroyed == 1 && process.manager.marks == 0);
  operation->drain_.callback();
  assert(ProfileDestroyer::destroyed == 1);
  profile.private_profiles.clear();
  process.manager.keepalives[ProfileKeepAliveOrigin::kBrowserWindow] = 1;
  process.manager.keepalives[ProfileKeepAliveOrigin::kOffTheRecordProfile] = 1;
  operation->drain_.callback();
  base::Drain();
  assert(process.manager.marks == 0 && success.calls == 0);
  auto retirement_deadline_already_posted = operation->retirement_timeout_.callback;
  assert(retirement_deadline_already_posted);
  process.manager.keepalives.clear();
  operation->drain_.callback();
  assert(process.manager.marks == 1 && success.calls == 0);
  assert(!operation->retirement_timeout_.IsRunning());
  retirement_deadline_already_posted();
  deadline_already_posted();
  base::Drain();
  assert(success.calls == 0 && DeletingDesktopProfiles().contains("Work"));
  operation->OnProfileMarkedForPermanentDeletion(&private_profile);
  assert(success.calls == 0);
  marked.insert("Work");
  operation->OnProfileMarkedForPermanentDeletion(&profile);
  assert(success.calls == 0);
  base::Drain();
  assert(success.calls == 1 && success.deleted && DeletingDesktopProfiles().contains("Work"));
  DeletingDesktopProfiles().clear();
  marked.clear();
  GlobalBrowserCollection::GetInstance()->browsers = {&browser};
  Result cancelled;
  ProfileDeletion::Start(&profile, [&](Profile*) { return exclusive; }, {&cancelled});
  UnloadController::From(&browser)->Answer(false);
  base::Drain();
  assert(cancelled.calls == 1 && !cancelled.error.empty() && DeletingDesktopProfiles().empty());
  Result popup_arrival;
  ProfileDeletion::Start(&profile, [&](Profile*) { return exclusive; }, {&popup_arrival});
  operation = base::WeakPtrFactory<ProfileDeletion>::last;
  auto held_approval = UnloadController::From(&browser)->pending;
  BrowserWindowInterface foreign_popup{&profile};
  GlobalBrowserCollection::GetInstance()->browsers.push_back(&foreign_popup);
  exclusive = false;
  operation->OnBrowserCreated(&foreign_popup);
  base::Drain();
  held_approval(true);
  base::Drain();
  assert(popup_arrival.calls == 1 && !popup_arrival.error.empty());
  assert(foreign_popup.closes == 0 && browser.closes == 1 && DeletingDesktopProfiles().empty());
  exclusive = true;
  GlobalBrowserCollection::GetInstance()->browsers = {&browser};
  Result timeout;
  ProfileDeletion::Start(&profile, [&](Profile*) { return exclusive; }, {&timeout});
  operation = base::WeakPtrFactory<ProfileDeletion>::last;
  held_approval = UnloadController::From(&browser)->pending;
  operation->timeout_.callback();
  base::Drain();
  held_approval(true);
  base::Drain();
  assert(timeout.calls == 1 && !timeout.error.empty() && browser.closes == 1 && DeletingDesktopProfiles().empty());
  Result foreign;
  ProfileDeletion::Start(&profile, [](Profile*) { return false; }, {&foreign});
  base::Drain();
  assert(foreign.calls == 1 && !foreign.error.empty() && DeletingDesktopProfiles().empty());
  GlobalBrowserCollection::GetInstance()->browsers.clear();
  process.manager.keepalives[ProfileKeepAliveOrigin::kForeign] = 1;
  Result shared;
  ProfileDeletion::Start(&profile, [](Profile*) { return true; }, {&shared});
  base::Drain();
  assert(shared.calls == 1 && !shared.error.empty() && process.manager.marks == 1);
  assert(DeletingDesktopProfiles().empty());
  process.manager.keepalives.clear();
  process.manager.keepalives[ProfileKeepAliveOrigin::kBrowserWindow] = 1;
  Result retirement_timeout;
  ProfileDeletion::Start(&profile, [](Profile*) { return true; }, {&retirement_timeout});
  operation = base::WeakPtrFactory<ProfileDeletion>::last;
  base::Drain();
  assert(retirement_timeout.calls == 0 && process.manager.marks == 1);
  operation->retirement_timeout_.callback();
  base::Drain();
  assert(retirement_timeout.calls == 1 && !retirement_timeout.deleted &&
         !retirement_timeout.error.empty() && DeletingDesktopProfiles().empty());
  Result foreign_during_retirement;
  ProfileDeletion::Start(&profile, [](Profile*) { return true; }, {&foreign_during_retirement});
  operation = base::WeakPtrFactory<ProfileDeletion>::last;
  base::Drain();
  assert(foreign_during_retirement.calls == 0);
  process.manager.keepalives[ProfileKeepAliveOrigin::kForeign] = 1;
  operation->drain_.callback();
  base::Drain();
  assert(foreign_during_retirement.calls == 1 && !foreign_during_retirement.error.empty() &&
         process.manager.marks == 1 && DeletingDesktopProfiles().empty());
  process.manager.keepalives.clear();
  Result rejected_after_handoff;
  ProfileDeletion::Start(&profile, [&](Profile*) { return exclusive; }, {&rejected_after_handoff});
  base::Drain();
  assert(!cancellation.expired());
  (*cancellation.lock())("Another");
  assert(rejected_after_handoff.calls == 0 && DeletingDesktopProfiles().contains("Work"));
  (*cancellation.lock())("Work");
  base::Drain();
  assert(rejected_after_handoff.calls == 1 && !rejected_after_handoff.deleted && DeletingDesktopProfiles().empty());
}
