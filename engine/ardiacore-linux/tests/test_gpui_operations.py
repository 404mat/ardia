import os
import platform
from pathlib import Path
import subprocess
import tempfile
import unittest

from support import VALUES, method

ROOT = Path(__file__).resolve().parents[1]
HOST = Path(os.environ.get('ARDIA_GPUI_HOST_SOURCE', ROOT / 'src/ardia/linux/ac_linux_app_host.cc'))


class GpuiOperationsTests(unittest.TestCase):
    def test_duplicate_and_restore_use_the_owned_window_exact_profile_and_chromium_history(self):
        source = HOST.read_text()
        functions = method(source, '  void DispatchWindowOp(')
        if '  void OpenCopiedTab(' in source:
            functions = method(source, '  void OpenCopiedTab(') + functions
        functions += method(source, '  void DispatchProfileOp(')
        fixture = (ROOT / 'tests/fixtures/gpui_operations.cc').read_text()
        with tempfile.TemporaryDirectory(prefix='ardia-gpui-operations-') as directory:
            scratch = Path(directory)
            (scratch / 'values.h').write_text(VALUES.replace('  Value* Set(std::string_view key, Value&& value) & {', '  template<class T> requires (std::is_same_v<T, bool> || std::is_same_v<T, int>)\n  Value* Set(std::string_view key, T value) & { return Set(key, Value(value)); }\n  Value* Set(std::string_view key, Value&& value) & {'))
            unit = scratch / 'operations.cc'
            unit.write_text(fixture.replace('ARDIA_HOST_METHODS', functions))
            binary = scratch / 'operations'
            compiled = subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                            '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-g',
                            *(['-no-pie'] if platform.system() == 'Linux' else []), '-I', str(scratch),
                            str(unit), '-o', str(binary)], capture_output=True, text=True, timeout=120)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
