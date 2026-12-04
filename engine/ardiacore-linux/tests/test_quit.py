import pathlib
import platform
import shutil
import subprocess
import tempfile
import unittest

from support import VALUES, method as extract

ROOT = pathlib.Path(__file__).resolve().parents[1]
LINUX = ROOT / 'src' / 'ardia' / 'linux'
HOST = (LINUX / 'ac_linux_host.cc').read_text()
APP_HOST = (LINUX / 'ac_linux_app_host.cc').read_text()
BRANCH = '  if (method == "ArdiaShell.quit" || method == "ArdiaShell.downloadsInProgress")'

HARNESS = r'''#include <cassert>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <vector>
#include "base/values.h"

#define FROM_HERE 0
int exits = 0;
int downloads = 0;
int browser_windows = 0;
int app_stops = 0;
int browser_closes = 0;
int allowed_closes = 0;
bool app_borrowed = false;
bool watch_final_keep_alive = false;
std::vector<std::function<void()>> posted;
namespace chrome {
void AttemptExit() { ++exits; }
void CloseAllBrowsersAndQuit() {
  assert(!app_borrowed);
  ++browser_closes;
  if (watch_final_keep_alive && browser_windows != 0) {
    browser_windows = 0;
    ++app_stops;
  }
}
}
struct ChromeDevToolsManagerDelegate {
  static void AllowBrowserToClose() { ++allowed_closes; }
};
struct DownloadCoreService { static int BlockingShutdownCountAllProfiles() { return downloads; } };
namespace base {
template <class> class OnceCallback;
template <class R, class... A> class OnceCallback<R(A...)> {
 public:
  template <class F> OnceCallback(F fn) : fn_(std::move(fn)) {}
  R Run(A... args) && { auto fn = std::move(fn_); return fn(std::forward<A>(args)...); }
 private:
  std::function<R(A...)> fn_;
};
inline std::function<void()> BindOnce(void (*fn)()) { return fn; }
template <class T> std::function<void()> BindOnce(void (T::*fn)(), T* owner) {
  return [fn, owner] { (owner->*fn)(); };
}
struct SingleThreadTaskRunner {
  static SingleThreadTaskRunner* GetCurrentDefault() { static SingleThreadTaskRunner runner; return &runner; }
  void PostTask(int, std::function<void()> task) { posted.push_back(std::move(task)); }
};
}

enum class AppPhase { kStarting, kRunning };
enum class KeepAliveOrigin { APP_CONTROLLER };
enum class KeepAliveRestartOption { DISABLED };
struct ScopedKeepAlive {
  ScopedKeepAlive(KeepAliveOrigin, KeepAliveRestartOption) {}
  ~ScopedKeepAlive() {
    if (watch_final_keep_alive && browser_windows == 0) {
      assert(!app_borrowed);
      ++app_stops;
    }
  }
};
struct Lifecycle {
  AppPhase phase() const { return AppPhase::kRunning; }
};
Lifecycle TheLifecycle() { return {}; }

struct LinuxAppHost {
  struct Timer { void Stop() {} } terminate_check_timer_;
  std::optional<int> pending_terminate_attempt_ = 1;
  base::SingleThreadTaskRunner* ui_task_runner_ = base::SingleThreadTaskRunner::GetCurrentDefault();
  struct WeakFactory {
    LinuxAppHost* owner;
    LinuxAppHost* GetWeakPtr() { return owner; }
  } weak_factory_{this};
  bool quit_committed_ = true;
  std::unique_ptr<ScopedKeepAlive> keep_alive_;
  int cancelled = 0;
  int shutting_down = 0;

  void Emit(std::string_view topic, base::DictValue payload) {
    assert(topic == "bridge");
    const auto& event = *payload.FindString("event");
    if (event == "quitCancelled") {
      assert(!quit_committed_ && keep_alive_);
      ++cancelled;
    } else {
      assert(event == "willShutDown" && quit_committed_ && keep_alive_);
      ++shutting_down;
    }
  }

APP_QUIT_METHODS
};

struct Reply { bool called = false; bool ok = false; base::Value value; };

Reply Invoke(const std::string& method, base::ListValue values) {
  Reply reply;
  base::OnceCallback<void(bool, base::Value)> done([&reply](bool ok, base::Value value) {
    reply.called = true; reply.ok = ok; reply.value = std::move(value);
  });
  [&] {
BRANCH
  }();
  return reply;
}

int main() {
  LinuxAppHost app_quit;
  app_quit.OnClosingAllBrowsers(true);
  assert(app_quit.quit_committed_ && !app_quit.keep_alive_ && app_quit.cancelled == 0);
  app_quit.OnClosingAllBrowsers(false);
  assert(!app_quit.quit_committed_ && app_quit.keep_alive_ && app_quit.cancelled == 1);
  app_quit.OnClosingAllBrowsers(false);
  assert(app_quit.cancelled == 1);

  downloads = 3;
  auto count = Invoke("ArdiaShell.downloadsInProgress", base::ListValue());
  assert(count.called && count.ok && count.value.is_int() && count.value.GetInt() == 3);
  assert(exits == 0 && posted.empty());
  auto refused = Invoke("ArdiaShell.downloadsInProgress", base::ListValue().Append(base::Value("x")));
  assert(refused.called && !refused.ok);
  auto quit = Invoke("ArdiaShell.quit", base::ListValue());
  assert(quit.called && quit.ok && quit.value.is_none());
  assert(exits == 0 && posted.size() == 1);
  posted.front()();
  assert(exits == 1);
  posted.clear();
  auto bad = Invoke("ArdiaShell.quit", base::ListValue().Append(base::Value(true)));
  assert(bad.called && !bad.ok && posted.empty() && exits == 1);
  auto other = Invoke("ArdiaShell.copyText", base::ListValue());
  assert(!other.called && posted.empty());

  for (const int windows : {0, 1}) {
    browser_windows = windows;
    app_stops = browser_closes = allowed_closes = 0;
    watch_final_keep_alive = true;
    LinuxAppHost app;
    app.keep_alive_ = std::make_unique<ScopedKeepAlive>(
        KeepAliveOrigin::APP_CONTROLLER, KeepAliveRestartOption::DISABLED);
    app_borrowed = true;
    app.CommitQuit();
    assert(app.keep_alive_ && app.quit_committed_ && !app.pending_terminate_attempt_);
    assert(app.shutting_down == 1 && posted.size() == 1);
    assert(app_stops == 0 && browser_closes == 0 && allowed_closes == 0);
    app_borrowed = false;
    posted.front()();
    posted.clear();
    assert(!app.keep_alive_ && app_stops == 1);
    assert(browser_closes == 1 && allowed_closes == 1);
    watch_final_keep_alive = false;
  }

  browser_windows = 0;
  app_stops = browser_closes = allowed_closes = 0;
  watch_final_keep_alive = true;
  LinuxAppHost cancelled_quit;
  cancelled_quit.keep_alive_ = std::make_unique<ScopedKeepAlive>(
      KeepAliveOrigin::APP_CONTROLLER, KeepAliveRestartOption::DISABLED);
  app_borrowed = true;
  cancelled_quit.CommitQuit();
  cancelled_quit.OnClosingAllBrowsers(false);
  assert(cancelled_quit.keep_alive_ && !cancelled_quit.quit_committed_ && cancelled_quit.cancelled == 1);
  app_borrowed = false;
  posted.front()();
  posted.clear();
  assert(cancelled_quit.keep_alive_ && app_stops == 0 && browser_closes == 0 && allowed_closes == 0);
  watch_final_keep_alive = false;
}
'''


class QuitRouteTests(unittest.TestCase):
    def test_quit_routes_and_committed_quit_cancellation_run_production_code(self):
        compiler = shutil.which('clang++') or shutil.which('c++')
        self.assertIsNotNone(compiler)
        branch = extract(HOST, BRANCH)
        app_quit_methods = '\n'.join(extract(APP_HOST, signature) for signature in (
            '  void OnClosingAllBrowsers(bool closing)',
            '  void EmitQuitCancelled()',
            '  void CommitQuit()',
            '  void FinishCommittedQuit()',
        ))
        with tempfile.TemporaryDirectory(prefix='ardia-quit-') as directory:
            root = pathlib.Path(directory)
            (root / 'base').mkdir()
            (root / 'base/values.h').write_text(VALUES)
            source = HARNESS.replace('BRANCH', branch).replace('APP_QUIT_METHODS', app_quit_methods)
            (root / 'main.cc').write_text(source)
            binary = root / 'quit'
            built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Werror', '-fsanitize=address,undefined',
                                    *(['-no-pie'] if platform.system() == 'Linux' else []),
                                    '-fno-omit-frame-pointer', '-I', str(root), str(root / 'main.cc'), '-o', str(binary)],
                                   capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=20)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)


if __name__ == '__main__':
    unittest.main()
