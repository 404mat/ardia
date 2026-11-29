import pathlib
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
SOURCE = TESTS.parent / 'src'


class IconPolicyTests(unittest.TestCase):
    def test_icon_fetch_policy_blocks_local_destinations_credentials_and_vector_bodies(self):
        compiler = shutil.which('clang++') or shutil.which('c++')
        if compiler is None:
            self.skipTest('C++ compiler is unavailable')
        with tempfile.TemporaryDirectory(prefix='ardia-icon-policy-test-') as scratch:
            binary = pathlib.Path(scratch) / 'icon_policy'
            subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-UNDEBUG', '-I', str(SOURCE),
                            str(TESTS / 'icon_policy_test.cc'), '-o', str(binary)], check=True)
            subprocess.run([str(binary)], check=True)


if __name__ == '__main__':
    unittest.main()
