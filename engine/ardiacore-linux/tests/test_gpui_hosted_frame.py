import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FRAME = Path(os.environ.get('ARDIA_GPUI_FRAME_ROOT', ROOT / 'src'))


class HostedFrameTests(unittest.TestCase):
    def test_native_frame_geometry_never_calls_unimplemented_browser_defaults(self):
        stub = r'''
#pragma once
#include <cstdlib>
#include <memory>
namespace gfx {
struct Insets { bool IsEmpty() const { return true; } };
struct Point {};
struct Rect { int w = 1081, h = 761; bool operator==(const Rect&) const = default; };
}
struct SkRect { float w, h; static SkRect MakeWH(float w, float h) { return {w, h}; } };
struct SkRRect { SkRect rect; static SkRRect MakeRect(SkRect rect) { return {rect}; } };
struct BrowserWidget {};
struct BrowserView {};
struct BrowserFrameView {
  BrowserFrameView(BrowserWidget*, BrowserView*) {}
  virtual ~BrowserFrameView() = default;
  virtual int GetTopInset(bool) const = 0;
  virtual void UpdateThrobber(bool) = 0;
  virtual gfx::Rect GetBoundsForClientView() const = 0;
  virtual gfx::Rect GetWindowBoundsForClientBounds(const gfx::Rect&) const = 0;
  virtual int NonClientHitTest(const gfx::Point&) = 0;
  virtual gfx::Insets RestoredMirroredFrameBorderInsets() const { std::abort(); }
  virtual gfx::Insets GetInputInsets() const { std::abort(); }
  virtual SkRRect GetRestoredClipRegion() const { std::abort(); }
  gfx::Rect bounds() const { return {}; }
  int width() const { return 1081; }
  int height() const { return 761; }
};
'''
        main = r'''
#include <cassert>
#include "ardia/linux/ac_linux_hosted_frame_view.h"
int main() {
  auto frame = ardiacore::linux_app::CreateLinuxHostedFrameView(nullptr, nullptr);
  assert(frame->RestoredMirroredFrameBorderInsets().IsEmpty());
  assert(frame->GetInputInsets().IsEmpty());
  auto clip = frame->GetRestoredClipRegion();
  assert(clip.rect.w == 1081 && clip.rect.h == 761);
  assert(frame->GetTopInset(false) == 0);
  assert(frame->GetBoundsForClientView() == gfx::Rect());
}
'''
        with tempfile.TemporaryDirectory(prefix='ardia-gpui-frame-') as directory:
            scratch = Path(directory)
            for name, text in {
                'chrome/browser/ui/views/frame/browser_frame_view.h': stub,
                'ui/base/hit_test.h': '#pragma once\nconstexpr int HTCLIENT = 1;\n',
                'ui/base/metadata/metadata_header_macros.h': '#pragma once\n#define METADATA_HEADER(...)\n',
                'ui/base/metadata/metadata_impl_macros.h': '#pragma once\n#define BEGIN_METADATA(...)\n#define END_METADATA\n',
                'third_party/skia/include/core/SkRRect.h': '#pragma once\n',
            }.items():
                file = scratch / name
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(text)
            unit = scratch / 'main.cc'
            unit.write_text(main)
            binary = scratch / 'frame'
            built = subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-I', str(scratch), '-I', str(FRAME),
                str(unit), str(FRAME / 'ardia/linux/ac_linux_hosted_frame_view.cc'), '-o', str(binary),
            ], capture_output=True, text=True, timeout=30)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=10)
            self.assertEqual(ran.returncode, 0, ran.stderr)


if __name__ == '__main__':
    unittest.main()
