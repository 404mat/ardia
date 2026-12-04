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
        watcher = added_body(additions, 'void WaylandEventWatcher::SetSharedDisplayDispatch')
        fixture = r'''
#include <cassert>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <utility>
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
void fixture_queue_implementation() {}
#define WAYLAND_VERSION "1.26.0"
#ifndef FIXTURE_CFI_ICALL
#define FIXTURE_CFI_ICALL 0
#endif
#define FIXTURE_FEATURE_cfi_icall_sanitizer FIXTURE_CFI_ICALL
#define HAS_FEATURE(FEATURE) FIXTURE_FEATURE_##FEATURE
char ArdiaWaylandClientBuildVersion[] = WAYLAND_VERSION;
const char other_marker[] = WAYLAND_VERSION;
constexpr void* RTLD_DEFAULT = nullptr;
constexpr int RTLD_NOW = 1;
constexpr int RTLD_LOCAL = 2;
int library_opens = 0;
void* dlopen(const char* name, int) {
  ++library_opens;
  assert(std::strcmp(name, "libwayland-client.so.0") == 0);
  return std::getenv("MISSING") ? nullptr : reinterpret_cast<void*>(2);
}
void* dlsym(void* handle, const char* name) {
  if (std::strcmp(name, "ArdiaWaylandClientBuildVersion") == 0) {
    return std::getenv("NO_MARKER") ? nullptr : std::getenv("OTHER_MARKER") ? const_cast<char*>(other_marker) : ArdiaWaylandClientBuildVersion;
  }
  assert(std::strcmp(name, "wl_display_create_queue") == 0);
  if (handle == RTLD_DEFAULT && std::getenv("NO_DEFAULT")) return nullptr;
  return handle == RTLD_DEFAULT && std::getenv("DIFFERENT") ? reinterpret_cast<void*>(1)
                                 : reinterpret_cast<void*>(&fixture_queue_implementation);
}
int dlclose(void*) { return 0; }
struct Connection { void* shared_display() { return this; } };
namespace base { using RepeatingClosure = std::function<void()>; }
struct WaylandEventWatcher {
  base::RepeatingClosure shared_display_dispatch_;
  bool watching = false;
  int starts = 0;
  void StartProcessingEvents() { if (!watching) { watching = true; ++starts; } }
  void SetSharedDisplayDispatch(base::RepeatingClosure dispatch);
  void ReadCompositor() { if (watching && shared_display_dispatch_) shared_display_dispatch_(); }
};
'''
        fixture += surface + '\n' + output + '\n' + watcher + '\n'
        fixture += 'struct Platform { Connection* connection_; ' + display + ' };\n'
        fixture += r'''
int run() {
  WaylandEventWatcher watcher;
  watcher.SetSharedDisplayDispatch({});
  assert(!watcher.watching);
  int registry_replies = 0;
  watcher.SetSharedDisplayDispatch([&] { ++registry_replies; });
  watcher.ReadCompositor();
  assert(registry_replies == 1 && watcher.starts == 1);
  watcher.SetSharedDisplayDispatch([&] { registry_replies += 2; });
  watcher.ReadCompositor();
  assert(registry_replies == 3 && watcher.starts == 1);
  watcher.SetSharedDisplayDispatch({});
  watcher.ReadCompositor();
  assert(watcher.watching && watcher.starts == 1 && registry_replies == 3);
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
  if (std::getenv("WRONG_BUILD")) std::memcpy(ArdiaWaylandClientBuildVersion, "1.25.0", 7);
  Connection connection;
  Platform platform{&connection};
  const bool refused = std::getenv("UNAVAILABLE_DISPLAY") || std::getenv("MISSING") || std::getenv("DIFFERENT") || std::getenv("NO_MARKER") || std::getenv("WRONG_BUILD") || std::getenv("OTHER_MARKER") || std::getenv("NO_DEFAULT");
  assert(platform.GetSharedWaylandDisplay() == (refused ? nullptr : &connection));
  if (std::getenv("UNAVAILABLE_DISPLAY")) assert(library_opens == 0);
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
            variables = ['MISSING', 'DIFFERENT', 'NO_MARKER', 'WRONG_BUILD', 'OTHER_MARKER', 'NO_DEFAULT']
            for shared, cfi_icall in [(False, False), (True, False), (True, True)]:
                subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra',
                                '-Werror', '-no-pie', '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                                *(['-DARDIA_USE_SHARED_WAYLAND_CLIENT'] if shared else []),
                                *(['-DFIXTURE_CFI_ICALL=1'] if cfi_icall else []),
                                str(source), '-o', str(binary)], check=True)
                for variable in [None, *variables]:
                    env = dict(os.environ)
                    for key in [*variables, 'UNAVAILABLE_DISPLAY']:
                        env.pop(key, None)
                    if not shared or cfi_icall:
                        env['UNAVAILABLE_DISPLAY'] = '1'
                    if variable:
                        env[variable] = '1'
                    subprocess.run([str(binary)], env=env, check=True)


    def test_embedded_page_claim_scale_stacking_and_teardown(self):
        patch = ROOT / 'engine/patches/chromium-linux-wayland-embedded-page.patch'
        additions = '\n'.join(line[1:] for line in patch.read_text().splitlines()
                              if line.startswith('+') and not line.startswith('+++'))
        methods = '\n'.join(added_body(additions, signature) for signature in [
            'bool WaylandToplevelWindow::ClaimEmbeddedPage()',
            'void* WaylandToplevelWindow::EmbeddedPageSurface()',
            'bool WaylandToplevelWindow::PlaceEmbeddedPage(',
            'void WaylandToplevelWindow::HideEmbeddedPage()',
        ])
        fixture = r'''
#include <cassert>
#include <cmath>
#include <memory>
namespace gfx {
struct Rect {
  int left = 0, top = 0, width = 0, height = 0;
  Rect() = default;
  Rect(int x, int y, int w, int h) : left(x), top(y), width(w), height(h) {}
  explicit Rect(const Rect& other) = default;
  bool IsEmpty() const { return width <= 0 || height <= 0; }
  int x() const { return left; }
  int y() const { return top; }
  Rect size() const { return Rect(0, 0, width, height); }
};
}
struct wl_surface {};
struct wl_subsurface { int x = 0, y = 0; wl_surface* above = nullptr; bool desync = false; };
int created = 0;
wl_subsurface* wl_subcompositor_get_subsurface(void*, wl_surface*, wl_surface*) {
  ++created; return new wl_subsurface;
}
void wl_subsurface_set_desync(wl_subsurface* surface) { surface->desync = true; }
void wl_subsurface_set_position(wl_subsurface* surface, int x, int y) { surface->x = x; surface->y = y; }
void wl_subsurface_place_above(wl_subsurface* surface, wl_surface* sibling) { surface->above = sibling; }
struct Surface { wl_surface native; wl_surface* surface() { return &native; } };
struct Connection { int flushes = 0; void* subcompositor() { return this; } void Flush() { ++flushes; } };
struct WaylandWindow {
  int shown = 0, hidden = 0;
  void Show(bool) { ++shown; }
  void Hide() { ++hidden; }
};
struct WaylandToplevelWindow : WaylandWindow {
  std::unique_ptr<int> xdg_toplevel_;
  bool embedded_page_ = false;
  float embedded_scale_ = 1;
  std::unique_ptr<wl_subsurface> embedded_subsurface_;
  wl_surface* embedded_parent_ = nullptr;
  Surface root;
  Connection conn;
  float scale = 0;
  gfx::Rect bounds;
  bool configured = false;
  Surface* root_surface() { return &root; }
  Connection* connection() { return &conn; }
  void SetWindowScale(float value) { scale = value; }
  void SetBoundsInDIP(gfx::Rect value) { bounds = value; }
  void OnSurfaceConfigureEvent() { configured = true; }
  bool AsWeakPtr() { return true; }
  bool ClaimEmbeddedPage();
  void* EmbeddedPageSurface();
  bool PlaceEmbeddedPage(void*, const gfx::Rect&, float, void*);
  void HideEmbeddedPage();
};
'''
        fixture += methods
        fixture += r'''
int main() {
  WaylandToplevelWindow page;
  wl_surface parent, other_parent, sibling;
  assert(!page.EmbeddedPageSurface());
  assert(!page.PlaceEmbeddedPage(&parent, gfx::Rect(20, 30, 800, 600), 1.5, nullptr));
  page.xdg_toplevel_ = std::make_unique<int>(1);
  assert(!page.ClaimEmbeddedPage());
  page.xdg_toplevel_.reset();
  assert(page.ClaimEmbeddedPage());
  assert(page.EmbeddedPageSurface() == page.root.surface());
  assert(page.PlaceEmbeddedPage(&parent, gfx::Rect(20, 30, 800, 600), 1.5, nullptr));
  assert(created == 1 && page.embedded_subsurface_->desync);
  assert(page.embedded_subsurface_->x == 20 && page.embedded_subsurface_->y == 30);
  assert(page.embedded_subsurface_->above == &parent);
  assert(page.scale == 1.5 && page.bounds.width == 800 && page.bounds.height == 600);
  assert(page.bounds.x() == 0 && page.bounds.y() == 0);
  assert(page.configured && page.shown == 1 && !page.xdg_toplevel_);
  assert(page.PlaceEmbeddedPage(&parent, gfx::Rect(1, 2, 400, 300), 2, &sibling));
  assert(created == 1 && page.embedded_subsurface_->above == &sibling);
  assert(!page.PlaceEmbeddedPage(nullptr, gfx::Rect(1, 2, 400, 300), 2, nullptr));
  assert(!page.PlaceEmbeddedPage(&parent, gfx::Rect(1, 2, 0, 300), 2, nullptr));
  assert(!page.PlaceEmbeddedPage(&parent, gfx::Rect(1, 2, 400, 300), NAN, nullptr));
  assert(!page.PlaceEmbeddedPage(page.root.surface(), gfx::Rect(1, 2, 400, 300), 2, nullptr));
  assert(page.PlaceEmbeddedPage(&other_parent, gfx::Rect(1, 2, 400, 300), 2, nullptr));
  assert(created == 2 && page.embedded_parent_ == &other_parent);
  page.HideEmbeddedPage();
  assert(!page.embedded_parent_ && !page.embedded_subsurface_);
}
'''
        with tempfile.TemporaryDirectory(prefix='wayland-page-') as folder:
            source = Path(folder) / 'fixture.cc'
            binary = Path(folder) / 'fixture'
            source.write_text(fixture)
            subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra',
                            '-Werror', '-no-pie', '-fsanitize=address,undefined',
                            '-fno-omit-frame-pointer', str(source), '-o', str(binary)], check=True)
            subprocess.run([str(binary)], check=True)

if __name__ == '__main__':
    unittest.main()
