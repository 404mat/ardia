import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

SOURCE = Path(__file__).parent / 'src/ardia/win/input.cc'


class TouchpadPhaseTests(unittest.TestCase):
    def test_actual_bridge_finishes_direct_scroll_at_inertia_without_idle_completion(self):
        source = SOURCE.read_text()
        helper = re.search(r'Wheel::Phase DirectPhase\(const Wheel& event\) \{.*?\n\}', source, re.S)
        intercept = source[source.index('bool Intercept('):source.index('\nvoid ScrollAck(')]
        phase = re.search(r'  const auto phase = .*?;', intercept).group()
        fixture = r'''
#include <cassert>
#include <cstdio>
namespace ui {
enum class ScrollGranularity { kScrollByPrecisePixel, kScrollByPixel, kScrollByPage };
}
struct Wheel {
  enum Phase { kPhaseNone, kPhaseMayBegin, kPhaseBegan, kPhaseChanged,
               kPhaseStationary, kPhaseEnded, kPhaseCancelled };
  Phase phase = kPhaseNone;
  Phase momentum_phase = kPhaseNone;
  bool has_synthetic_phase = false;
  ui::ScrollGranularity delta_units = ui::ScrollGranularity::kScrollByPrecisePixel;
};
HELPER
Wheel::Phase Observe(const Wheel& event) {
PHASE
  return phase;
}
int main() {
  Wheel event;
  event.momentum_phase = Wheel::kPhaseBegan;
  assert(Observe(event) == Wheel::kPhaseEnded);
  std::puts("explicit precise inertia boundary ends direct scroll");
  for (auto phase : {Wheel::kPhaseMayBegin, Wheel::kPhaseBegan, Wheel::kPhaseChanged,
                    Wheel::kPhaseStationary, Wheel::kPhaseEnded, Wheel::kPhaseCancelled}) {
    event.phase = phase;
    assert(Observe(event) == phase);
  }
  std::puts("explicit direct phases including cancellation retain precedence");
  event.phase = Wheel::kPhaseNone;
  for (auto momentum : {Wheel::kPhaseNone, Wheel::kPhaseMayBegin, Wheel::kPhaseChanged,
                       Wheel::kPhaseEnded, Wheel::kPhaseCancelled}) {
    event.momentum_phase = momentum;
    assert(Observe(event) == Wheel::kPhaseNone);
  }
  std::puts("no idle or momentum-end history completion");
  event.momentum_phase = Wheel::kPhaseBegan;
  for (auto units : {ui::ScrollGranularity::kScrollByPixel, ui::ScrollGranularity::kScrollByPage}) {
    event.delta_units = units;
    assert(Observe(event) == Wheel::kPhaseNone);
  }
  event.delta_units = ui::ScrollGranularity::kScrollByPrecisePixel;
  event.has_synthetic_phase = true;
  for (auto phase : {Wheel::kPhaseNone, Wheel::kPhaseBegan, Wheel::kPhaseChanged, Wheel::kPhaseEnded}) {
    event.phase = phase;
    assert(Observe(event) == Wheel::kPhaseNone);
  }
  std::puts("discrete wheel and Chromium synthetic phases cannot complete history");
}
'''.replace('HELPER', helper.group() if helper else '').replace('PHASE', phase)
        fixture = '#include <initializer_list>\n' + fixture
        with tempfile.TemporaryDirectory(prefix='ardia-win-touchpad-') as directory:
            scratch = Path(directory)
            unit = scratch / 'input.cc'
            unit.write_text(fixture)
            binary = scratch / 'input'
            compiled = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                str(unit), '-o', str(binary),
            ], capture_output=True, text=True, timeout=60)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            print(result.stdout, end='')


if __name__ == '__main__':
    unittest.main()
