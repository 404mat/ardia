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
  T* pointer;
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
};
using RepeatingTimer = OneShotTimer;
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
  Profile* profile;
  Profile* GetProfile() { return profile; }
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
enum class ProfileKeepAliveOrigin { kProfileDeletionProcess, kWaitingForFirstBrowserWindow, kForeign };
struct ScopedProfileKeepAlive { ScopedProfileKeepAlive(Profile*, ProfileKeepAliveOrigin) {} };
namespace ProfileMetrics { constexpr int DELETE_PROFILE_SETTINGS = 1; }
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
namespace chrome {
std::function<void(const base::FilePath&)> approved;
std::function<void(const base::FilePath&)> refused;
void CloseAllBrowsersWithProfile(Profile*, bool skip, auto success, auto aborted) {
  assert(!skip);
  approved = std::move(success);
  refused = std::move(aborted);
}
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
  Result success;
  ProfileDeletion::Start(&profile, [](Profile*) { return true; }, {&success});
  auto* operation = base::WeakPtrFactory<ProfileDeletion>::last;
  assert(DeletingDesktopProfiles().contains("Work"));
  Result duplicate;
  ProfileDeletion::Start(&profile, [](Profile*) { return true; }, {&duplicate});
  assert(duplicate.calls == 1 && !duplicate.error.empty());
  BrowserWindowInterface browser{&profile};
  GlobalBrowserCollection::GetInstance()->browsers = {&browser};
  chrome::approved("Work");
  base::Drain();
  assert(process.manager.marks == 0 && success.calls == 0);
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
  auto deadline_already_posted = operation->timeout_.callback;
  operation->drain_.callback();
  assert(process.manager.marks == 1 && success.calls == 0);
  assert(!operation->timeout_.callback);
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
  Result cancelled;
  ProfileDeletion::Start(&profile, [](Profile*) { return true; }, {&cancelled});
  chrome::refused("Work");
  chrome::approved("Work");
  base::Drain();
  assert(cancelled.calls == 1 && !cancelled.error.empty() && DeletingDesktopProfiles().empty());
  Result foreign;
  ProfileDeletion::Start(&profile, [](Profile*) { return false; }, {&foreign});
  base::Drain();
  assert(foreign.calls == 1 && !foreign.error.empty() && DeletingDesktopProfiles().empty());
  process.manager.keepalives[ProfileKeepAliveOrigin::kForeign] = 1;
  Result shared;
  ProfileDeletion::Start(&profile, [](Profile*) { return true; }, {&shared});
  chrome::approved("Work");
  base::Drain();
  assert(shared.calls == 1 && !shared.error.empty() && process.manager.marks == 1);
  assert(DeletingDesktopProfiles().empty());
}
