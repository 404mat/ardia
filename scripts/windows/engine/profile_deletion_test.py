import os
from pathlib import Path
import subprocess
import tempfile
import unittest

SOURCE = Path(__file__).parent / 'src/ardia/win/profiles.cc'


def method(source, signature):
    start = source.index(signature)
    opening = source.index('{', start)
    depth = 1
    end = opening + 1
    while depth:
        depth += (source[end] == '{') - (source[end] == '}')
        end += 1
    return source[start:end]


class ProfileDeletionTests(unittest.TestCase):
    def test_actual_mark_completion_without_fallback_callback(self):
        source = SOURCE.read_text()
        methods = '\n'.join(method(source, signature) for signature in (
            '  void OnProfileMarkedForPermanentDeletion(',
            '  void OnDeletionCancelled(',
            '  void OnProfileManagerDestroying()',
            '  void Finish(',
            '  void TryFinishDeletion()',
            '  void RequestDeletion()',
        ) if signature in source)
        fixture = r'''
#include <cassert>
#include <functional>
#include <memory>
#include <set>
#include <string_view>
#include <utility>

struct Profile {
  int path;
  int GetPath() const { return path; }
};
struct ProfileManagerObserver {
  virtual ~ProfileManagerObserver() = default;
  virtual void OnProfileMarkedForPermanentDeletion(Profile*) {}
  virtual void OnProfileManagerDestroying() {}
};
namespace base {
using FilePath = int;
using CallbackListSubscription = std::shared_ptr<std::function<void(const FilePath&)>>;
template<class T> T* Unretained(T* p) { return p; }
template<class F, class T> auto BindRepeating(F fn, T* p) {
  return [fn, p](const FilePath& path) { std::invoke(fn, p, path); };
}
struct DictValue {
  bool deleted = false;
  auto& Set(const char*, bool value) { deleted = value; return *this; }
};
template<class Function, class Argument> auto BindOnce(Function function, Argument argument) {
  return [function, argument](Profile* profile) { function(argument, profile); };
}
}
std::weak_ptr<std::function<void(const base::FilePath&)>> cancellation;
base::CallbackListSubscription AddProfileDeletionCancelledCallback(std::function<void(const base::FilePath&)> fn) {
  auto registered = std::make_shared<decltype(fn)>(std::move(fn));
  cancellation = registered;
  return registered;
}
struct Reply {
  std::function<void(base::DictValue)> callback;
  explicit operator bool() const { return bool(callback); }
  void Run(base::DictValue value) { auto local = std::move(callback); local(value); }
};
std::set<int>& Marked() { static std::set<int> value; return value; }
std::set<int>& DeletingProfiles() { static std::set<int> value; return value; }
bool IsProfileDirectoryMarkedForDeletion(int path) { return Marked().contains(path); }
struct ProfileMetrics { enum { DELETE_PROFILE_SETTINGS }; };
struct Helper {
  int mode = 0;
  std::function<void(Profile*)> callback;
  void MaybeScheduleProfileForDeletion(int path, std::function<void(Profile*)> next, int) {
    if (mode == 0) { Marked().insert(path); return; }
    callback = std::move(next);
    if (mode == 2) callback(nullptr);
  }
};
struct ProfileManager {
  ProfileManagerObserver* observer = nullptr;
  Helper helper;
  auto& GetDeleteProfileHelper() { return helper; }
  struct Storage {
    int present = 1;
    int* GetProfileAttributesWithPath(int path) { return Marked().contains(path) ? nullptr : &present; }
  } storage;
  auto& GetProfileAttributesStorage() { return storage; }
  void Mark(int path) {
    Marked().insert(path);
    Profile profile{path};
    if (observer) observer->OnProfileMarkedForPermanentDeletion(&profile);
  }
};
struct Process {
  ProfileManager manager;
  ProfileManager* profile_manager() { return &manager; }
};
Process process;
Process* g_browser_process = &process;
struct Observation {
  ProfileManagerObserver* owner;
  ProfileManager* source = nullptr;
  void Observe(ProfileManager* manager) { source = manager; source->observer = owner; }
  void Reset() { if (source) source->observer = nullptr; source = nullptr; }
};
struct NoObservation { void Reset() {} };
struct Host {
  static Host* Get() { static Host host; return &host; }
  void ForgetProfile(Profile*) {}
};
class ProfileDeletion : public ProfileManagerObserver, public std::enable_shared_from_this<ProfileDeletion> {
 public:
  int path_ = 17;
  Reply reply_;
  base::CallbackListSubscription deletion_cancelled_;
  std::shared_ptr<ProfileDeletion> pending_mark_;
  std::shared_ptr<Profile> original_;
  NoObservation observation_;
  Observation mark_observation_{this};
  void Fail(std::string_view) { Finish({false}); }
METHODS
};
int main() {
  auto& manager = process.manager;
  auto reset = [&] {
    manager.helper.callback = {};
    assert(!manager.observer);
    Marked().clear();
    DeletingProfiles().clear();
  };
  for (int mode : {0, 1, 2, 3}) {
    reset();
    manager.helper.mode = mode;
    int replies = 0;
    bool deleted = false;
    auto request = std::make_shared<ProfileDeletion>();
    request->reply_.callback = [&](base::DictValue value) { ++replies; deleted = value.deleted; };
    DeletingProfiles().insert(17);
    request->RequestDeletion();
    if (mode == 0) {
      assert(replies == 1 && deleted && !DeletingProfiles().contains(17));
    } else if (mode == 3) {
      manager.helper.callback = {};
      assert(!cancellation.expired());
      (*cancellation.lock())(99);
      assert(replies == 0 && DeletingProfiles().contains(17));
      (*cancellation.lock())(17);
      assert(replies == 1 && !deleted && !DeletingProfiles().contains(17) && cancellation.expired());
    } else {
      assert(replies == 0 && DeletingProfiles().contains(17));
      std::weak_ptr<ProfileDeletion> alive = request;
      request.reset();
      assert(!alive.expired());
      manager.Mark(99);
      assert(replies == 0 && DeletingProfiles().contains(17));
      manager.Mark(17);
      assert(replies == 1 && deleted && !DeletingProfiles().contains(17));
      if (manager.helper.callback) manager.helper.callback(nullptr);
      assert(replies == 1);
      manager.helper.callback = {};
      assert(alive.expired());
    }
    request.reset();
  }
  reset();
  manager.helper.mode = 1;
  int replies = 0;
  auto request = std::make_shared<ProfileDeletion>();
  request->reply_.callback = [&](base::DictValue value) { ++replies; assert(!value.deleted); };
  DeletingProfiles().insert(17);
  request->RequestDeletion();
  manager.observer->OnProfileManagerDestroying();
  assert(replies == 1 && !manager.observer && !DeletingProfiles().contains(17));
  manager.Mark(17);
  manager.helper.callback(nullptr);
  assert(replies == 1);
  reset();
}
'''.replace('METHODS', methods)
        with tempfile.TemporaryDirectory(prefix='ardia-profile-mark-') as directory:
            scratch = Path(directory)
            cpp = scratch / 'profile.cc'
            binary = scratch / 'profile'
            cpp.write_text(fixture)
            compiled = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-no-pie',
                str(cpp), '-o', str(binary),
            ], capture_output=True, text=True, timeout=120)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
