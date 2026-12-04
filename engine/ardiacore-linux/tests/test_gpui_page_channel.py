import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest

from support import method

ROOT = Path(__file__).resolve().parents[1]


class GpuiPageChannelTests(unittest.TestCase):
    def test_page_messages_keep_live_frame_permissions_and_document_budgets(self):
        source = (ROOT / 'src/ardia/linux/ac_linux_page_channel.cc').read_text()
        function = method(source, 'bool LinuxPageChannel::PostRaw(').replace('LinuxPageChannel::PostRaw', 'PostRaw')
        fixture = (ROOT / 'tests/fixtures/gpui_page_channel.cc').read_text().replace('ARDIA_PAGE_POST', function)
        with tempfile.TemporaryDirectory(prefix='ardia-gpui-page-channel-') as directory:
            scratch = Path(directory)
            unit = scratch / 'channel.cc'
            unit.write_text(fixture)
            binary = scratch / 'channel'
            compiled = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                *(['-no-pie'] if platform.system() == 'Linux' else []),
                str(unit), '-o', str(binary),
            ], capture_output=True, text=True, timeout=120)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
