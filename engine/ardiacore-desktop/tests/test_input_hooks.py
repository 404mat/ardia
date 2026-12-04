import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
PATCH = ROOT.parent / 'patches/chromium-desktop-page-input.patch'


class DesktopInputHookTests(unittest.TestCase):
    def test_only_registered_live_views_can_reserve_history_and_forwarding_bypasses_questions(self):
        added = '\n'.join(line[1:] for line in PATCH.read_text().splitlines()
                          if line.startswith('+') and not line.startswith('+++'))
        registry = added[added.index('namespace {\nstruct ArdiaHistoryReservation'):]
        registry = registry[:registry.index('\n#endif')]
        forwarding = added[added.index('namespace {\nthread_local bool'):]
        forwarding = forwarding[:forwarding.index('\n#endif')]
        fixture = r'''
#include <cassert>
#include <functional>
#include <map>
#include <memory>
#define CONTENT_EXPORT
namespace base {
using RepeatingClosure = struct Closure {
  std::function<void()> fn;
  void Run() { fn(); }
};
template<class T> struct NoDestructor {
  T value;
  T& operator*() { return value; }
};
template<class T> struct AutoReset {
  T* target;
  T before;
  AutoReset(T* target, T value) : target(target), before(*target) { *target = value; }
  ~AutoReset() { *target = before; }
};
}
namespace blink { struct WebMouseWheelEvent {}; }
namespace content {
struct RenderWidgetHostView {};
struct RenderWidgetHost {
  RenderWidgetHostView* view;
  auto* GetView() { return view; }
};
struct RenderWidgetHostImpl {
  static RenderWidgetHostImpl* From(RenderWidgetHost*) { static RenderWidgetHostImpl host; return &host; }
  void ForwardWheelEvent(const blink::WebMouseWheelEvent&);
};
FORWARDING
inline int dispatched = 0;
inline int questioned = 0;
void RenderWidgetHostImpl::ForwardWheelEvent(const blink::WebMouseWheelEvent&) {
  if (!g_ardia_forwarding_page_wheel) ++questioned;
  ++dispatched;
}
REGISTRY
}
int main() {
  using namespace content;
  RenderWidgetHostView attached, foreign, replacement;
  RenderWidgetHost host{&attached}, outside{&foreign};
  int cancellations = 0;
  assert(!ArdiaSetDesktopHistoryReserved(&outside, true));
  assert(!ArdiaDesktopHistoryReserved(nullptr));
  ArdiaHistoryReservations().emplace(&attached, ArdiaHistoryReservation{false, {[&] { ++cancellations; }}});
  assert(ArdiaSetDesktopHistoryReserved(&host, true));
  assert(ArdiaDesktopHistoryReserved(&host) && cancellations == 1);
  assert(ArdiaSetDesktopHistoryReserved(&host, true) && cancellations == 1);
  assert(ArdiaSetDesktopHistoryReserved(&host, false));
  assert(!ArdiaDesktopHistoryReserved(&host));
  assert(ArdiaSetDesktopHistoryReserved(&host, true) && cancellations == 2);
  host.view = &replacement;
  assert(!ArdiaDesktopHistoryReserved(&host));
  assert(!ArdiaSetDesktopHistoryReserved(&host, true));
  host.view = &attached;
  ArdiaHistoryReservations().erase(&attached);
  assert(!ArdiaDesktopHistoryReserved(&host));
  assert(!ArdiaSetDesktopHistoryReserved(&host, true));
  ArdiaForwardDesktopPageWheel(&host, {});
  assert(dispatched == 1 && questioned == 0 && !g_ardia_forwarding_page_wheel);
  RenderWidgetHostImpl::From(&host)->ForwardWheelEvent({});
  assert(dispatched == 2 && questioned == 1);
}
'''.replace('REGISTRY', registry).replace('FORWARDING', forwarding)
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-input-') as directory:
            scratch = Path(directory)
            source = scratch / 'input.cc'
            source.write_text(fixture)
            binary = scratch / 'input'
            compiled = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-g',
                *(['-no-pie'] if platform.system() == 'Linux' else []),
                str(source), '-o', str(binary),
            ], capture_output=True, text=True, timeout=120)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
