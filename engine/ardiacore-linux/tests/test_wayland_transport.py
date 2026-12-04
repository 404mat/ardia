import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
PATCH = ROOT / 'engine/patches/chromium-linux-wayland-shared-display.patch'


def added_body(source, signature):
    start = source.index(signature)
    brace = source.index('{', start)
    depth = 1
    end = brace + 1
    while depth:
        depth += (source[end] == '{') - (source[end] == '}')
        end += 1
    return source[start:end]


class WaylandTransport(unittest.TestCase):
    def test_foreign_objects_and_library_identity(self):
        additions = '\n'.join(line[1:] for line in PATCH.read_text().splitlines()
                              if line.startswith('+') and not line.startswith('+++'))
        surface = added_body(additions, 'WaylandSurface* WaylandSurface::FromNativeSurface')
        output = added_body(additions, 'WaylandOutput* WaylandOutput::FromNativeOutput')
        display = added_body(additions, 'void* GetSharedWaylandDisplay() override').replace(' override', '')
        fixture = r'''
#include <cassert>
#include <cstdlib>
#include <cstring>
namespace fixture {
struct wl_proxy { const char* const* tag; void* data; };
using wl_surface = wl_proxy;
using wl_output = wl_proxy;
const char* const* wl_proxy_get_tag(wl_proxy* proxy) { return proxy->tag; }
void* wl_proxy_get_user_data(wl_proxy* proxy) { return proxy->data; }
void* wl_output_get_user_data(wl_output* proxy) { return proxy->data; }
const char* const kArdiaOzoneSurfaceTag[] = {"ardia-ozone-surface", nullptr};
const char* const kArdiaOzoneOutputTag[] = {"ardia-ozone-output", nullptr};
struct WaylandSurface { static WaylandSurface* FromNativeSurface(wl_surface*); };
struct WaylandOutput { static WaylandOutput* FromNativeOutput(wl_output*); };
void wl_display_create_queue() {}
constexpr int RTLD_NOW = 1;
constexpr int RTLD_LOCAL = 2;
void* dlopen(const char* name, int) {
  assert(std::strcmp(name, "libwayland-client.so.0") == 0);
  return std::getenv("MISSING") ? nullptr : reinterpret_cast<void*>(2);
}
void* dlsym(void*, const char* name) {
  assert(std::strcmp(name, "wl_display_create_queue") == 0);
  return std::getenv("DIFFERENT") ? reinterpret_cast<void*>(1)
                                 : reinterpret_cast<void*>(&wl_display_create_queue);
}
int dlclose(void*) { return 0; }
struct Connection { void* shared_display() { return this; } };
'''
        fixture += surface + '\n' + output + '\n'
        fixture += 'struct Platform { Connection* connection_; ' + display + ' };\n'
        fixture += r'''
int run() {
  assert(!WaylandSurface::FromNativeSurface(nullptr));
  assert(!WaylandOutput::FromNativeOutput(nullptr));
  wl_proxy foreign{nullptr, reinterpret_cast<void*>(1)};
  assert(!WaylandSurface::FromNativeSurface(&foreign));
  assert(!WaylandOutput::FromNativeOutput(&foreign));
  WaylandSurface surface;
  WaylandOutput output;
  wl_proxy ours{kArdiaOzoneSurfaceTag, &surface};
  wl_proxy our_output{kArdiaOzoneOutputTag, &output};
  assert(WaylandSurface::FromNativeSurface(&ours) == &surface);
  assert(WaylandOutput::FromNativeOutput(&our_output) == &output);
  assert(!WaylandSurface::FromNativeSurface(&our_output));
  assert(!WaylandOutput::FromNativeOutput(&ours));
  Connection connection;
  Platform platform{&connection};
  const bool refused = std::getenv("MISSING") || std::getenv("DIFFERENT");
  assert(platform.GetSharedWaylandDisplay() == (refused ? nullptr : &connection));
  platform.connection_ = nullptr;
  assert(!platform.GetSharedWaylandDisplay());
  return 0;
}
}
int main() { return fixture::run(); }
'''
        with tempfile.TemporaryDirectory(prefix='wayland-transport-') as folder:
            source = Path(folder) / 'fixture.cc'
            binary = Path(folder) / 'fixture'
            source.write_text(fixture)
            subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra',
                            '-Werror', '-no-pie', '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                            str(source), '-o', str(binary)], check=True)
            for variable in [None, 'MISSING', 'DIFFERENT']:
                env = dict(os.environ)
                env.pop('MISSING', None)
                env.pop('DIFFERENT', None)
                if variable:
                    env[variable] = '1'
                subprocess.run([str(binary)], env=env, check=True)


if __name__ == '__main__':
    unittest.main()
