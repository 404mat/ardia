import datetime
import pathlib
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import linux_formats


class PluginSandboxDependencyTest(unittest.TestCase):
    def runtime(self, scratch, launcher):
        runtime = pathlib.Path(scratch) / 'tree' / 'usr' / 'lib' / 'ardia'
        runtime.mkdir(parents=True)
        if launcher:
            (runtime / linux_formats.PLUGIN_LAUNCHER).write_bytes(b'launcher')
        return runtime

    def test_a_package_with_the_plugin_launcher_needs_bubblewrap(self):
        with tempfile.TemporaryDirectory() as scratch:
            runtime = self.runtime(scratch, True)
            self.assertEqual(linux_formats.plugin_sandbox_packages(runtime), ['bubblewrap'])
            spec = linux_formats.rpm_spec('0.3.0', set(), pathlib.Path(scratch) / 'tree', datetime.datetime(2026, 12, 4, tzinfo=datetime.timezone.utc))
            self.assertIn('Requires: bubblewrap', spec.splitlines())

    def test_a_package_without_the_launcher_needs_no_sandbox(self):
        with tempfile.TemporaryDirectory() as scratch:
            runtime = self.runtime(scratch, False)
            self.assertEqual(linux_formats.plugin_sandbox_packages(runtime), [])
            spec = linux_formats.rpm_spec('0.3.0', set(), pathlib.Path(scratch) / 'tree', datetime.datetime(2026, 12, 4, tzinfo=datetime.timezone.utc))
            self.assertNotIn('Requires: bubblewrap', spec.splitlines())



class CompressionTest(unittest.TestCase):
    def test_release_packages_keep_full_compression(self):
        deb = linux_formats.dpkg_deb_command('/tree', '/out/ardia.deb')
        self.assertEqual(deb, ['dpkg-deb', '--root-owner-group', '-Zxz', '--build', '/tree', '/out/ardia.deb'])
        squashfs = linux_formats.mksquashfs_command('/tools/mksquashfs', '/AppDir', '/out/Ardia.AppImage', 4096)
        self.assertEqual(squashfs[1:5], ['/AppDir', '/out/Ardia.AppImage', '-offset', '4096'])
        self.assertEqual(squashfs[squashfs.index('-comp'):], ['-comp', 'zstd', '-Xcompression-level', '19', '-b', '1048576'])
        self.assertEqual(linux_formats.RPM_PAYLOAD, 'w19T.zstdio')

    def test_fast_packages_compress_at_the_lowest_levels(self):
        deb = linux_formats.dpkg_deb_command('/tree', '/out/ardia.deb', fast=True)
        self.assertEqual(deb, ['dpkg-deb', '--root-owner-group', '-Zzstd', '-z1', '--build', '/tree', '/out/ardia.deb'])
        squashfs = linux_formats.mksquashfs_command('/tools/mksquashfs', '/AppDir', '/out/Ardia.AppImage', 4096, fast=True)
        self.assertEqual(squashfs[squashfs.index('-comp'):], ['-comp', 'zstd', '-Xcompression-level', '1', '-b', '1048576'])
        self.assertEqual(linux_formats.RPM_FAST_PAYLOAD, 'w1T.zstdio')

    def test_release_sh_never_packages_fast(self):
        release = (pathlib.Path(__file__).resolve().parent / 'release.sh').read_text()
        self.assertNotIn('--fast', release)


if __name__ == '__main__':
    unittest.main()
