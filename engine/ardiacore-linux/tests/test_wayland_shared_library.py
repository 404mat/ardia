import importlib.util
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
PATCH = ROOT / 'engine/patches/chromium-linux-wayland-shared-library.patch'


def added_file(path):
    patch = PATCH.read_text()
    start = patch.index('--- a/' + path + '\n')
    end = patch.find('\n--- a/', start + 1)
    section = patch[start:end if end >= 0 else None]
    return '\n'.join(line[1:] for line in section.splitlines()
                     if line.startswith('+') and not line.startswith('+++'))


def scanner_wrapper():
    added = added_file('third_party/wayland/wayland_scanner_wrapper.py')
    return added


class WaylandSharedLibrary(unittest.TestCase):
    def test_pinned_client_is_separate_from_bundled_server_and_hidden_objects(self):
        build = added_file('third_party/wayland/BUILD.gn')
        start = build.index('shared_library("ardia_wayland_client")')
        end = build.index('group("wayland_client")', start)
        client = build[start:end]
        for source in ['connection.c', 'wayland-client.c', 'wayland-os.c', 'wayland-util.c']:
            self.assertIn(f'"src/src/{source}"', client)
        for hidden in [':wayland_private', ':wayland_util', ':wayland_protocol_c',
                       ':wayland_server', ':wayland_build_workaround_hide_symbols']:
            self.assertNotIn(f'"{hidden}"', client)
        self.assertIn('output_name = "wayland-client"', client)
        self.assertIn('output_extension = "so.0"', client)
        self.assertIn('"//build/config/gcc:rpath_for_built_shared_libraries"', client)
        self.assertIn('"--public-code"', build)
        self.assertNotIn('ARDIA_USE_SHARED_WAYLAND_CLIENT', build)
        ozone = added_file('ui/ozone/platform/wayland/BUILD.gn')
        self.assertIn('import("//third_party/wayland/features.gni")', ozone)
        self.assertIn('if (ardia_use_shared_wayland_client)', ozone)
        self.assertIn('defines += [ "ARDIA_USE_SHARED_WAYLAND_CLIENT" ]', ozone)
        self.assertNotIn('public_configs', ozone)
        self.assertIn('public_deps = [ ":ardia_wayland_client" ]', build)
        self.assertIn('ardia_use_shared_wayland_client = false',
                      added_file('third_party/wayland/features.gni'))
        self.assertIn('"public-code" if options.public_code else private_code_type',
                      scanner_wrapper())

    def test_packaged_soname_is_one_instance_for_engine_and_dynamic_app(self):
        compiler = os.environ.get('CC', 'cc')
        library = r'''
#include <stddef.h>
static int owner;
__attribute__((visibility("default"))) void* wl_display_create_queue(void* display) {
  return display == &owner ? &owner : NULL;
}
__attribute__((visibility("default"))) void* ardia_test_display_owner(void) { return &owner; }
'''
        plugin = r'''
#include <dlfcn.h>
#include <string.h>
__attribute__((visibility("default"))) int check_shared(const void* anchor, void* display) {
  void* library = dlopen("libwayland-client.so.0", RTLD_NOW | RTLD_LOCAL);
  if (!library) return 1;
  void* symbol = dlsym(library, "wl_display_create_queue");
  void* (*queue)(void*) = symbol;
  const char* version = dlsym(library, "ArdiaWaylandClientBuildVersion");
  int result = !symbol || symbol != dlsym(RTLD_DEFAULT, "wl_display_create_queue") ||
               version != anchor || !version || strcmp(version, "1.26.0") != 0 ||
               !queue || queue(display) != display;
  dlclose(library);
  return result;
}
'''
        engine = r'''
#include <dlfcn.h>
#include <stdio.h>
extern const char ArdiaWaylandClientBuildVersion[];
void* ardia_test_display_owner(void);
int main(int count, char** args) {
  if (count != 2 && count != 3) return 1;
  void* app = dlopen(args[1], RTLD_NOW | RTLD_LOCAL);
  if (!app) return 2;
  int (*check)(const void*, void*) = dlsym(app, "check_shared");
  const void* anchor = ArdiaWaylandClientBuildVersion;
  if (count == 3) {
    void* duplicate = dlopen(args[2], RTLD_NOW | RTLD_LOCAL);
    if (!duplicate) return 3;
    anchor = dlsym(duplicate, "ArdiaWaylandClientBuildVersion");
    if (!anchor || anchor == ArdiaWaylandClientBuildVersion) return 4;
    if (!check || !check(anchor, ardia_test_display_owner())) return 5;
    dlclose(duplicate);
    puts("duplicate marker rejected");
    return 0;
  }
  int result = !check || check(anchor, ardia_test_display_owner());
  dlclose(app);
  if (!result) puts("same pinned library instance");
  return result;
}
'''
        with tempfile.TemporaryDirectory(prefix='wayland-shared-library-') as folder:
            folder = Path(folder)
            original = folder / 'build'
            original.mkdir()
            for name, source in [('client', library), ('app', plugin), ('chrome', engine)]:
                (folder / (name + '.c')).write_text(source)
            (folder / 'wayland-util.h').write_text('#define WL_EXPORT __attribute__((visibility("default")))\n')
            (folder / 'wayland-version.h').write_text('#define WAYLAND_VERSION "1.26.0"\n')
            marker = ROOT / 'engine/ardiacore-linux/src/ardia/linux/ac_linux_wayland_client_build.c'
            native = original / 'libwayland-client.so.0'
            subprocess.run([compiler, '-shared', '-fPIC', '-fvisibility=hidden',
                            '-Wl,-soname,libwayland-client.so.0', '-I', str(folder),
                            str(folder / 'client.c'), str(marker),
                            '-o', str(native)], check=True)
            symbols = subprocess.check_output(['readelf', '--dyn-syms', '--wide', str(native)], text=True)
            self.assertRegex(symbols, r'OBJECT\s+GLOBAL\s+DEFAULT\s+\d+ ArdiaWaylandClientBuildVersion')
            subprocess.run([compiler, '-shared', '-fPIC', str(folder / 'app.c'), '-ldl',
                            '-o', str(folder / 'libardia_app_test.so')], check=True)
            subprocess.run([compiler, '-fPIC', '-pie', str(folder / 'chrome.c'), str(native), '-ldl',
                            '-Wl,-rpath,$ORIGIN', '-o', str(original / 'chrome')], check=True)
            spec = importlib.util.spec_from_file_location('runtime_files', ROOT / 'scripts/linux/runtime_files.py')
            runtime = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(runtime)
            for name in runtime.REQUIRED:
                if name == 'chrome':
                    continue
                path = original / name
                if name == 'locales':
                    path.mkdir()
                else:
                    path.write_bytes(b'fixture')
            packaged = folder / 'relocated' / 'lib' / 'ardia'
            names = runtime.copy(original, packaged)
            self.assertIn(native.name, names)
            self.assertIn(packaged / native.name, runtime.strippable(packaged))
            dynamic = subprocess.check_output(['readelf', '-d', str(packaged / 'chrome')], text=True)
            self.assertIn('Shared library: [libwayland-client.so.0]', dynamic)
            self.assertIn('[$ORIGIN]', dynamic)
            relocations = subprocess.check_output(['readelf', '-r', str(packaged / 'chrome')], text=True)
            self.assertNotIn('R_X86_64_COPY', relocations)
            env = dict(os.environ)
            env.pop('LD_LIBRARY_PATH', None)
            env.pop('LD_PRELOAD', None)
            result = subprocess.run([str(packaged / 'chrome'), str(folder / 'libardia_app_test.so')],
                                    cwd=folder, env=env, capture_output=True, text=True, check=True)
            self.assertEqual(result.stdout, 'same pinned library instance\n')
            duplicate = folder / 'duplicate' / native.name
            duplicate.parent.mkdir()
            shutil.copyfile(native, duplicate)
            result = subprocess.run([str(packaged / 'chrome'), str(folder / 'libardia_app_test.so'), str(duplicate)],
                                    cwd=folder, env=env, capture_output=True, text=True, check=True)
            self.assertEqual(result.stdout, 'duplicate marker rejected\n')
            for name, source in [
                ('queue', '__attribute__((visibility("default"))) void* wl_display_create_queue(void* display) { return display; }'),
                ('marker', '__attribute__((visibility("default"))) const char ArdiaWaylandClientBuildVersion[] = "1.26.0";'),
            ]:
                source_path = folder / (name + '.c')
                source_path.write_text(source)
                preload = folder / (name + '.so')
                subprocess.run([compiler, '-shared', '-fPIC', str(source_path), '-o', str(preload)], check=True)
                result = subprocess.run([str(packaged / 'chrome'), str(folder / 'libardia_app_test.so')],
                                        cwd=folder, env={**env, 'LD_PRELOAD': str(preload)}, capture_output=True, text=True)
                self.assertEqual(result.returncode, 1, name + result.stdout + result.stderr)


if __name__ == '__main__':
    sys.dont_write_bytecode = True
    unittest.main()
