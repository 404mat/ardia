import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from support import method

ROOT = Path(__file__).resolve().parents[1]


class CompositorTests(unittest.TestCase):
    def test_widget_visibility_starts_beneath_an_unmapped_parent_without_activation(self):
        source = (ROOT / 'src/ardia/linux/ac_linux_x11_host.cc').read_text()
        prepare = method(source, 'bool PrepareX11PageWindow(')
        fixture = r'''
#include <cassert>
#include <cstdint>
#include <map>
#define BUILDFLAG(x) 1
namespace x11 {
enum class Window : uint32_t { None, Root, Page };
enum class WindowClass { InputOutput };
using Bool32 = bool;
struct Result { bool error = false; Result Sync() { return *this; } };
struct Create { Window wid, parent; int x, y, width, height; WindowClass c_class; bool override_redirect; };
struct One { Window window; };
struct Reparent { Window window, parent; int x, y; };
struct Node { Window parent = Window::None; bool mapped = false; };
struct Connection {
  bool ready = true, fail_create = false, fail_reparent = false;
  uint32_t sequence = 10;
  std::map<Window, Node> windows{{Window::Root, {Window::None, true}}, {Window::Page, {Window::Root, true}}};
  template<class T> T GenerateId() { return static_cast<T>(sequence++); }
  Window default_root() { return Window::Root; }
  Result CreateWindow(Create args) {
    if (fail_create) return {true};
    assert(args.width == 1 && args.height == 1 && args.override_redirect);
    windows[args.wid] = {args.parent, false};
    return {};
  }
  Result UnmapWindow(One args) { windows[args.window].mapped = false; return {}; }
  Result ReparentWindow(Reparent args) {
    if (fail_reparent) return {true};
    assert(!windows[args.window].mapped);
    windows[args.window].parent = args.parent;
    return {};
  }
};
}
x11::Connection connection;
x11::Connection* ActiveX11Connection() { return connection.ready ? &connection : nullptr; }
constexpr int16_t kParkedX11Coord = -32000;
struct BaseWindow {
  bool aura_visible = false, activated = false;
  int shown = 0;
  void ShowInactive() {
    const auto& page = connection.windows[x11::Window::Page];
    assert(page.parent != x11::Window::Root && page.parent != x11::Window::None);
    assert(!connection.windows[page.parent].mapped);
    aura_visible = true;
    ++shown;
    connection.windows[x11::Window::Page].mapped = true;
  }
};
struct BrowserWindowInterface {
  uint32_t xid = static_cast<uint32_t>(x11::Window::Page);
  BaseWindow window;
  BaseWindow* GetWindow() { return &window; }
};
uint32_t X11WindowOf(BrowserWindowInterface* browser) { return browser ? browser->xid : 0; }
void ParkX11PageWindow(uint32_t xid) {
  const auto page = static_cast<x11::Window>(xid);
  connection.UnmapWindow({page});
  connection.ReparentWindow({page, connection.default_root(), kParkedX11Coord, kParkedX11Coord});
}
ARDIA_PREPARE
int main() {
  BrowserWindowInterface browser;
  assert(!PrepareX11PageWindow(nullptr));
  connection.ready = false;
  assert(!PrepareX11PageWindow(&browser));
  connection.ready = true;
  connection.fail_create = true;
  assert(!PrepareX11PageWindow(&browser));
  connection.fail_create = false;
  connection.fail_reparent = true;
  assert(!PrepareX11PageWindow(&browser));
  assert(browser.window.shown == 0);
  connection.fail_reparent = false;
  assert(PrepareX11PageWindow(&browser));
  assert(browser.window.shown == 1 && browser.window.aura_visible && !browser.window.activated);
  assert(connection.windows[x11::Window::Page].parent == x11::Window::Root);
  assert(!connection.windows[x11::Window::Page].mapped);
}
'''.replace('ARDIA_PREPARE', prepare)
        with tempfile.TemporaryDirectory(prefix='ardia-gpui-compositor-') as directory:
            scratch = Path(directory)
            unit = scratch / 'compositor.cc'
            unit.write_text(fixture)
            binary = scratch / 'compositor'
            compiled = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-fsanitize=address,undefined', '-no-pie',
                str(unit), '-o', str(binary),
            ], capture_output=True, text=True, timeout=30)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=10)
            self.assertEqual(ran.returncode, 0, ran.stderr)


if __name__ == '__main__':
    unittest.main()
