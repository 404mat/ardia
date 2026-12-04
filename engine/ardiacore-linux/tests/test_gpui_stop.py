import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest

from support import method

ROOT = Path(__file__).resolve().parents[1]
HOST = Path(os.environ.get('ARDIA_GPUI_HOST_SOURCE', ROOT / 'src/ardia/linux/ac_linux_app_host.cc'))


class GpuiStopTests(unittest.TestCase):
    def test_reentrant_and_post_loop_stop_never_revisit_destroyed_native_windows(self):
        source = HOST.read_text()
        stop = method(source, '  void StopLibrary()')
        stop += '\n' + method(source, '  void StopWatchingBrowsers()')
        fixture = r'''
#include <cassert>
#include <functional>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <utility>

enum class AppPhase { kIdle, kStarting, kRunning, kStopping, kStopped };
struct Lifecycle {
  AppPhase state = AppPhase::kRunning;
  AppPhase phase() const { return state; }
  bool BeginStop() { const bool running = state == AppPhase::kRunning; state = AppPhase::kStopping; return running; }
  void FinishStop() { state = AppPhase::kStopped; }
};
Lifecycle& TheLifecycle() { static Lifecycle lifecycle; return lifecycle; }
struct Observer { void Reset() {} };
struct Timer { void Stop() {} };
struct Registry { void StopAll() {} };
struct Media { void CancelPendingPictureInPicture() {} };
struct AppTabObserver {
  static AppTabObserver* FromWebContents(void*) { return nullptr; }
  Media* media() { return nullptr; }
};
void* g_ardia_devtools_dock_changed = nullptr;
void* g_ardia_open_action_popup = nullptr;
void* g_ardia_extension_side_panel = nullptr;
void* g_ardia_linux_defer_quit = nullptr;
void* g_ardia_linux_before_shutdown = nullptr;
void ac_engine_set_event_sink(void*, void*) {}
void CallIntoApp(const std::function<void()>& function) { function(); }
struct Capture { void Stop() {} };
struct TabStripModelObserver { static void StopObservingAll(void*) {} };
struct WeakFactory { void InvalidateWeakPtrs() {} };
struct Host {
  WeakFactory weak_factory_;
  bool library_stopped_ = false;
  bool browsers_live = true;
  int native_visits = 0;
  int detached = 0;
  int stopped = 0;
  bool quit_committed_ = false;
  std::map<void*, int> pending_extension_popups_;
  std::map<std::string, int> extension_surfaces_;
  Observer pip_observation_;
  std::map<std::string, void*> tabs_;
  std::optional<int> closing_all_browsers_subscription_;
  Timer terminate_check_timer_;
  std::optional<int> pending_terminate_attempt_;
  Registry fd_watches_;
  std::unique_ptr<Capture> capture_;
  std::function<void()> stop_fn_;
  void* event_sink_ = nullptr;
  void* event_sink_context_ = nullptr;
  void* question_handler_ = nullptr;
  void* question_handler_context_ = nullptr;
  void* display_dispatch_ = nullptr;
  void* display_dispatch_context_ = nullptr;
  Observer browser_observation_;
  std::map<void*, int> hosted_;
  std::set<void*> foreign_, popup_browsers_;
  std::map<int, int> offers_, keyboard_wanted_;
  std::unique_ptr<int> keep_alive_;
  void SetScrollObserver(bool) { assert(browsers_live); ++native_visits; }
  void FailExtensionPopup(void*) { assert(false); }
  void DetachAllWindows() { assert(browsers_live); ++detached; }
  ARDIA_STOP
};
int main() {
  Host host;
  host.hosted_[&host] = 1;
  host.stop_fn_ = [&] { ++host.stopped; host.StopLibrary(); };
  host.StopLibrary();
  assert(host.stopped == 1 && host.detached == 1 && host.native_visits == 1);
  assert(host.hosted_.empty() && TheLifecycle().phase() == AppPhase::kStopped);
  host.browsers_live = false;
  host.StopLibrary();
  assert(host.stopped == 1 && host.detached == 1 && host.native_visits == 1);
}
'''.replace('ARDIA_STOP', stop)
        with tempfile.TemporaryDirectory(prefix='ardia-host-stop-') as directory:
            scratch = Path(directory)
            unit = scratch / 'stop.cc'
            unit.write_text(fixture)
            binary = scratch / 'stop'
            compiled = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-g',
                *(['-no-pie'] if platform.system() == 'Linux' else []),
                str(unit), '-o', str(binary),
            ], capture_output=True, text=True, timeout=120)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
