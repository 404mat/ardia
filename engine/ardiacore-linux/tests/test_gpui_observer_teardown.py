import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest

from support import method

ROOT = Path(__file__).resolve().parents[1]
HOST = Path(os.environ.get('ARDIA_GPUI_HOST_SOURCE', ROOT / 'src/ardia/linux/ac_linux_app_host.cc'))


class GpuiObserverTeardownTests(unittest.TestCase):
    def test_tab_owned_popup_helper_can_die_before_web_contents(self):
        source = HOST.read_text()
        teardown = method(source, 'void AppTabObserver::WebContentsDestroyed()').replace('AppTabObserver::', '')
        teardown += '\n' + method(source, 'void AppTabObserver::SendBlockedPopup(').replace('AppTabObserver::', '')
        teardown += '\n' + method(source, 'blocked_content::PopupBlockerTabHelper* AppTabObserver::LivePopups()').replace('AppTabObserver::', '')
        fixture = r'''
#include <cassert>
#include <cstdint>
#include <utility>
#include <map>
namespace base { struct DictValue {}; }
struct AppTabObserver;
struct WebContents {};
namespace blocked_content {
struct PopupBlockerTabHelper {
  bool live = true;
  int removals = 0;
  inline static PopupBlockerTabHelper* current = nullptr;
  static PopupBlockerTabHelper* FromWebContents(WebContents*) { return current; }
  PopupBlockerTabHelper* manager() { assert(live); return this; }
  std::map<int, int> GetBlockedPopupRequests() { assert(live); return {{1, 1}}; }
  void RemoveObserver(AppTabObserver*) { assert(live); ++removals; }
};
}
struct Subscription { int resets = 0; void Reset() { ++resets; } };
struct Source {
  int removals = 0;
  void RemoveObserver(AppTabObserver*) { ++removals; }
  void CancelPendingPictureInPicture() {}
};
struct Host {
  int destroyed = 0;
  void TabDestroyed(AppTabObserver*) { ++destroyed; }
};
Host& TheHost() { static Host host; return host; }
struct AppTabObserver {
  WebContents contents;
  Source* media_ = nullptr;
  Subscription audible_subscription_;
  Subscription favicon_observation_;
  blocked_content::PopupBlockerTabHelper* popups_ = nullptr;
  Source* zoom_ = nullptr;
  Source* find_helper_ = nullptr;
  int sent = 0;
  void Send(const char*, base::DictValue) { ++sent; }
  WebContents* web_contents() { return &contents; }
  ARDIA_TEARDOWN
};
int main() {
  blocked_content::PopupBlockerTabHelper helper;
  Source zoom, find;
  AppTabObserver live;
  live.popups_ = &helper;
  live.zoom_ = &zoom;
  live.find_helper_ = &find;
  blocked_content::PopupBlockerTabHelper::current = &helper;
  live.SendBlockedPopup(1, {});
  assert(live.sent == 1);
  live.WebContentsDestroyed();
  assert(helper.removals == 1 && zoom.removals == 1 && find.removals == 1);
  assert(!live.zoom_ && !live.find_helper_);
  AppTabObserver tab_ended_first;
  tab_ended_first.popups_ = &helper;
  blocked_content::PopupBlockerTabHelper::current = nullptr;
  helper.live = false;
  tab_ended_first.SendBlockedPopup(1, {});
  assert(tab_ended_first.sent == 0);
  tab_ended_first.WebContentsDestroyed();
  assert(helper.removals == 1 && !tab_ended_first.popups_);
  assert(TheHost().destroyed == 2);
}
'''.replace('ARDIA_TEARDOWN', teardown)
        with tempfile.TemporaryDirectory(prefix='ardia-observer-teardown-') as directory:
            scratch = Path(directory)
            unit = scratch / 'teardown.cc'
            unit.write_text(fixture)
            binary = scratch / 'teardown'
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
