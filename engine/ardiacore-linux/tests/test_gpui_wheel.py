import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest

from support import VALUES, method

ROOT = Path(__file__).resolve().parents[1]


class GpuiWheelTests(unittest.TestCase):
    def test_native_wheel_units_phases_and_untrusted_numeric_bounds(self):
        source = (ROOT / 'src/ardia/linux/ac_linux_app_host.cc').read_text()
        helpers = method(source, 'std::string StringArg(')
        helpers += '\nusing PageWheel = blink::WebMouseWheelEvent;\n'
        for signature in ['std::optional<PageWheel::Phase> ParseWheelPhase(', 'std::string WheelPhaseName(',
                          'std::optional<PageWheel> ParsePageWheel(', 'base::DictValue PageWheelData(']:
            helpers += method(source, signature) + '\n'
        core = (ROOT / 'src/ardia/linux/ac_linux_app_core.cc').read_text()
        helpers += method(core, 'std::optional<uint64_t> ParseDecimalUint64(') + '\n'
        helpers += method(core, 'std::optional<int> CheckedInt(') + '\n'
        helpers += method(source, 'std::optional<int> OptionalIntArg(') + '\n'
        helpers += method(source, 'struct CaptureBlockQuery') + ';\n'
        helpers += method(source, 'std::optional<CaptureBlockQuery> ParseCaptureBlockQuery(') + '\n'
        values = VALUES.replace('  const DictValue* FindDict(std::string_view key) const {', '''  std::optional<double> FindDouble(std::string_view key) const {
    const auto* value = Find(key);
    return value && (value->is_double() || value->is_int()) ? std::optional(value->GetDouble()) : std::nullopt;
  }
  std::optional<int> FindInt(std::string_view key) const {
    const auto* value = Find(key);
    return value && value->is_int() ? std::optional(value->GetInt()) : std::nullopt;
  }
  std::optional<bool> FindBool(std::string_view key) const {
    const auto* value = Find(key);
    return value && value->is_bool() ? std::optional(value->GetBool()) : std::nullopt;
  }
  template<class T> requires (std::is_same_v<T, bool> || std::is_floating_point_v<T>)
  Value* Set(std::string_view key, T value) & { return Set(key, Value(value)); }
  const DictValue* FindDict(std::string_view key) const {''', 1)
        values = values.replace('#include <cstddef>', '#include <cstddef>\n#include <optional>')
        fixture = (ROOT / 'tests/fixtures/gpui_wheel.cc').read_text()
        with tempfile.TemporaryDirectory(prefix='ardia-gpui-wheel-') as directory:
            scratch = Path(directory)
            (scratch / 'values.h').write_text(values)
            unit = scratch / 'wheel.cc'
            unit.write_text(fixture.replace('ARDIA_WHEEL_HELPERS', helpers))
            binary = scratch / 'wheel'
            compiled = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-g',
                *(['-no-pie'] if platform.system() == 'Linux' else []),
                '-I', str(scratch), str(unit), '-o', str(binary),
            ], capture_output=True, text=True, timeout=120)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
