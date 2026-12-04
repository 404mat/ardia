#!/usr/bin/env python3
import pathlib
import sys
import tarfile
import tempfile
import unittest

sys.dont_write_bytecode = True
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import linux_formats
import package


def make_fake_engine(directory):
    directory.mkdir(parents=True, exist_ok=True)
    for name in package.REQUIRED:
        if name == 'locales':
            (directory / name).mkdir(exist_ok=True)
            (directory / name / 'en-US.pak').write_bytes(b'locale')
        else:
            (directory / name).write_bytes(b'runtime')
    (directory / 'chrome').chmod(0o755)
    return directory


class LinuxGpuiPackageTests(unittest.TestCase):
    def test_packages_libardia_app_plugin_host_and_ublock_without_legacy_ui(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(b'gpui-app-so')
            plugin_host = root / 'ardia-plugin-host'
            plugin_host.write_bytes(b'plugin-host')
            plugin_host.chmod(0o755)
            ubo = root / 'ubo'
            (ubo / 'js').mkdir(parents=True)
            (ubo / '_metadata').mkdir()
            (ubo / '_metadata/verified_contents.json').write_text('{}')
            (ubo / 'manifest.json').write_text('{"manifest_version": 2, "key": "testkey", "version": "1.77.2.33"}')
            (ubo / 'js/background.js').write_text('ok')
            archive = package.package(
                engine,
                app_lib,
                root / 'Ardia-0.2.50-linux-x64.tar.xz',
                content_blocker=ubo,
                version='0.2.50',
                plugin_host=plugin_host,
            )
            with tarfile.open(archive) as packed:
                names = set(packed.getnames())
                self.assertIn('ardia/lib/ardia/libardia_app.so', names)
                self.assertIn('ardia/lib/ardia/ardia-plugin-host', names)
                self.assertIn('ardia/lib/ardia/Resources/Extensions/ublock/manifest.json', names)
                self.assertIn('ardia/lib/ardia/Resources/Extensions/ublock.fingerprint', names)
                self.assertIn('ardia/lib/ardia/VERSION', names)
                self.assertFalse(any('ardia-ui' in name for name in names))
                self.assertFalse(any('_metadata' in name for name in names))
                self.assertFalse(any('extensions/ublock' in name for name in names))

    def test_refuses_missing_app_lib_or_retired_ui_or_non_executable_plugin_host(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            empty_lib = root / 'empty.so'
            empty_lib.write_bytes(b'')
            with self.assertRaisesRegex(ValueError, 'no GPUI app library'):
                package.package(engine, empty_lib, root / 'empty.tar.xz')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(b'gpui')
            bad_host = root / 'ardia-plugin-host'
            bad_host.write_bytes(b'not-exec')
            bad_host.chmod(0o644)
            with self.assertRaisesRegex(ValueError, 'no executable ardia-plugin-host'):
                package.package(engine, app_lib, root / 'badhost.tar.xz', plugin_host=bad_host)
            (engine / 'ardia-ui').mkdir()
            with self.assertRaisesRegex(ValueError, 'retired ardia-ui'):
                package.package(engine, app_lib, root / 'legacy.tar.xz')

    def test_refuses_an_app_library_or_plugin_host_that_needs_a_newer_glibc(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            new_glibc = root / 'libardia_app_host.so'
            new_glibc.write_bytes(b'\x7fELF\x00GLIBC_2.2.5\x00GLIBC_2.39\x00')
            with self.assertRaisesRegex(ValueError, 'needs glibc 2.39, newer than the 2.28'):
                package.package(engine, new_glibc, root / 'new.tar.xz')
            old_glibc = root / 'old.so'
            old_glibc.write_bytes(b'\x7fELF\x00GLIBC_2.2.5\x00GLIBC_2.28\x00')
            host = root / 'ardia-plugin-host'
            host.write_bytes(b'\x7fELF\x00GLIBC_2.34\x00')
            host.chmod(0o755)
            with self.assertRaisesRegex(ValueError, 'ardia-plugin-host needs glibc 2.34'):
                package.package(engine, old_glibc, root / 'host.tar.xz', plugin_host=host)

    def test_gpui_sonames_are_mapped_for_deb_depends(self):
        for soname in (
            'libfontconfig.so.1',
            'libfreetype.so.6',
            'libX11-xcb.so.1',
            'libxkbcommon-x11.so.0',
            'libvulkan.so.1',
            'libssl.so.3',
            'libcrypto.so.3',
            'libwayland-client.so.0',
        ):
            self.assertIn(soname, linux_formats.SONAME_PACKAGES)


if __name__ == '__main__':
    unittest.main()
