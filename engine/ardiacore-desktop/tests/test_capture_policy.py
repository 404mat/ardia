import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class CapturePolicyTests(unittest.TestCase):
    def test_capture_allocation_stride_and_crop_bounds(self):
        with tempfile.TemporaryDirectory(prefix='ardia-capture-policy-') as directory:
            binary = Path(directory) / 'capture-policy'
            compiled = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                *(['-no-pie'] if platform.system() == 'Linux' else []),
                '-I', str(ROOT / 'src'), str(ROOT / 'tests/capture_policy_test.cc'), '-o', str(binary),
            ], capture_output=True, text=True, timeout=120)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
