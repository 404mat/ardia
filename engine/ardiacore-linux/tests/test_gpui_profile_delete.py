import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest

from support import VALUES, method

ROOT = Path(__file__).resolve().parents[1]


class GpuiProfileDeletionTests(unittest.TestCase):
    def test_close_drain_private_retirement_and_durable_completion(self):
        source = (ROOT / 'src/ardia/linux/ac_linux_app_host.cc').read_text()
        operation = method(source, 'class ProfileDeletion :').replace(' private:', ' public:') + ';'
        fixture = (ROOT / 'tests/fixtures/gpui_profile_delete.cc').read_text()
        with tempfile.TemporaryDirectory(prefix='ardia-profile-delete-') as directory:
            scratch = Path(directory)
            (scratch / 'values.h').write_text(VALUES.replace('  Value* Set(std::string_view key, Value&& value) & {', '  Value* Set(std::string_view key, bool value) & { return Set(key, Value(value)); }\n  Value* Set(std::string_view key, Value&& value) & {'))
            unit = scratch / 'delete.cc'
            unit.write_text(fixture.replace('ARDIA_PROFILE_DELETE', operation))
            binary = scratch / 'delete'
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
