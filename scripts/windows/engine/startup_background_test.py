from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent
WIN = ROOT / 'src/ardia/win'
CORE = ROOT.parents[2] / 'engine/ardiacore/src'

FIXTURE = r"""
#include <cassert>
#include <set>
#include <string>
#include <string_view>

#include "ardia/core/ac_launch_switches.h"
#include "ardia/win/main.h"

namespace base {
class CommandLine {
 public:
  static CommandLine* ForCurrentProcess() {
    static CommandLine current;
    return &current;
  }

  bool HasSwitch(std::string_view name) const { return switches.contains(name); }
  std::set<std::string_view> switches;
};
}

namespace ardia_win {
std::wstring environment;
std::wstring Environment(const wchar_t* name) {
  assert(std::wstring_view(name) == L"ARDIA_BACKGROUND");
  return environment;
}
"""

SCENARIOS = r"""
}

int main() {
  using ardia_win::IsBackgroundLaunch;
  auto& switches = base::CommandLine::ForCurrentProcess()->switches;
  assert(!IsBackgroundLaunch());
  switches = {"background"};
  assert(IsBackgroundLaunch());
  switches = {ardiacore::kBackgroundSwitch};
  assert(IsBackgroundLaunch());
  switches.clear();
  ardia_win::environment = L"1";
  assert(IsBackgroundLaunch());
  ardia_win::environment = L"0";
  assert(!IsBackgroundLaunch());
  switches = {"background"};
  assert(IsBackgroundLaunch());
}
"""


def function(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n}', start) + 2]


class StartupBackground(unittest.TestCase):
    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_background_aliases_suppress_startup_dialogs(self):
        main = (WIN / 'main.cc').read_text()
        webui = (WIN / 'webui/webui_shell.cc').read_text()
        for source, signature in [
            (main, 'void ShowStartFailureAndQuit'),
            (main, 'void ShowRecoveryNotice'),
            (webui, 'void RefuseMissingBundle'),
            (webui, 'void RefuseIncompleteMigration'),
        ]:
            self.assertIn('IsBackgroundLaunch()', function(source, signature))

        policy = '\n'.join(function(main, signature) for signature in
                           ('bool Set(', 'bool IsBackgroundLaunch()'))
        with tempfile.TemporaryDirectory(prefix='ardia-windows-startup-') as directory:
            cpp = Path(directory) / 'fixture.cc'
            binary = Path(directory) / 'fixture'
            cpp.write_text(FIXTURE + policy + SCENARIOS)
            subprocess.run(['clang++', '-std=c++20', '-I', str(ROOT / 'src'),
                            '-I', str(CORE), str(cpp), '-o', str(binary)], check=True)
            subprocess.run([str(binary)], check=True)
