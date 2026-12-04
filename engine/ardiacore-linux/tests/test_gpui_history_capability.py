import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_borderless_frame import preimages

ROOT = Path(__file__).resolve().parents[1]
PATCH = Path(os.environ.get('ARDIA_HOSTED_FEATURE_PATCH', ROOT.parent / 'patches/chromium-linux-hosted-browser-windows.patch'))


class HostedHistoryCapabilityTests(unittest.TestCase):
    def test_hidden_strip_retains_historical_tab_capability(self):
        patch = PATCH.read_text()
        controller = patch.split('--- a/chrome/browser/ui/views/frame/')[0]
        guard = '\n'.join(line[1:] for line in controller.splitlines()
                          if line.startswith('+') and not line.startswith('+++')
                          and 'bool g_ardia_linux_hosts_normal_windows' not in line)
        fixture = r'''
#include <cassert>
#include <vector>
#define BUILDFLAG(x) 1
bool g_ardia_linux_hosts_normal_windows = false;
struct BrowserWindowInterface { enum class Type { TYPE_NORMAL, TYPE_POPUP }; };
enum class WindowFeature { kFeatureTabStrip, kFeatureToolbar };
struct WindowFeatureController {
  BrowserWindowInterface::Type browser_type_;
  bool SupportsWindowFeatureImpl(WindowFeature feature, bool check_can_support) const {
    ARDIA_GUARD
    return true;
  }
  bool SupportsWindowFeature(WindowFeature feature) const { return SupportsWindowFeatureImpl(feature, false); }
  bool CanSupportWindowFeature(WindowFeature feature) const { return SupportsWindowFeatureImpl(feature, true); }
};
struct HistoricalTab { std::vector<int> entries; int selected; };
std::vector<HistoricalTab> restored;
void CloseTab(const WindowFeatureController& features, HistoricalTab tab) {
  if (features.CanSupportWindowFeature(WindowFeature::kFeatureTabStrip)) restored.push_back(tab);
}
int main() {
  WindowFeatureController normal{BrowserWindowInterface::Type::TYPE_NORMAL};
  WindowFeatureController popup{BrowserWindowInterface::Type::TYPE_POPUP};
  assert(normal.SupportsWindowFeature(WindowFeature::kFeatureTabStrip));
  g_ardia_linux_hosts_normal_windows = true;
  assert(!normal.SupportsWindowFeature(WindowFeature::kFeatureTabStrip));
  assert(!normal.SupportsWindowFeature(WindowFeature::kFeatureToolbar));
  assert(!normal.CanSupportWindowFeature(WindowFeature::kFeatureToolbar));
  CloseTab(normal, {{1, 2}, 0});
  assert(restored.size() == 1 && restored[0].entries.size() == 2 && restored[0].selected == 0);
  assert(popup.SupportsWindowFeature(WindowFeature::kFeatureTabStrip));
  assert(popup.CanSupportWindowFeature(WindowFeature::kFeatureTabStrip));
}
'''.replace('ARDIA_GUARD', guard)
        with tempfile.TemporaryDirectory(prefix='ardia-gpui-history-capability-') as directory:
            scratch = Path(directory)
            for path, text in preimages(patch).items():
                file = scratch / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(text)
            applied = subprocess.run(['git', 'apply', '--whitespace=nowarn', str(PATCH)], cwd=scratch,
                                     capture_output=True, text=True, timeout=20)
            self.assertEqual(applied.returncode, 0, applied.stderr)
            unit = scratch / 'feature.cc'
            unit.write_text(fixture)
            binary = scratch / 'feature'
            compiled = subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-fsanitize=address,undefined',
                                       '-no-pie', str(unit), '-o', str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == '__main__':
    unittest.main()
