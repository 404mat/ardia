import os
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LINUX = ROOT / 'src/ardia/linux'
HEADER = LINUX / 'ac_linux_hosted_frame_view.h'
SOURCE = LINUX / 'ac_linux_hosted_frame_view.cc'
BASE = 'chrome/browser/ui/views/frame/browser_frame_view.cc'

TRAPS_THE_LINUX_HOST_REACHES = (
    'RestoredMirroredFrameBorderInsets',
    'GetInputInsets',
    'GetRestoredClipRegion',
)

TRAP = re.compile(r'^[\w:<>,\s\*&]+?\bBrowserFrameView::(\w+)\([^)]*\)\s*(?:const\s*)?\{\s*NOTREACHED\(\);\s*\}', re.MULTILINE)


def overridden(name):
    header = HEADER.read_text()
    source = SOURCE.read_text()
    declared = re.search(rf'\b{name}\([^)]*\)\s*(?:const\s*)?override;', header)
    defined = re.search(rf'LinuxHostedFrameView::{name}\([^)]*\)\s*(?:const\s*)?\{{(?P<body>[^}}]*)\}}', source)
    return declared is not None and defined is not None and 'NOTREACHED' not in defined.group('body')


class HostedFrameViewTest(unittest.TestCase):
    def test_the_frame_hints_a_compositing_desktop_asks_for_are_answered(self):
        for name in TRAPS_THE_LINUX_HOST_REACHES:
            with self.subTest(name=name):
                self.assertTrue(overridden(name), f'LinuxHostedFrameView must override {name}: BrowserFrameView traps it')

    def test_the_hosted_page_window_is_an_unrounded_opaque_rectangle(self):
        source = SOURCE.read_text()
        self.assertIn('SkRRect::MakeRect(SkRect::MakeWH(width(), height()))', source)
        self.assertNotIn('NOTREACHED', source)

    def test_every_trap_in_the_real_base_class_is_overridden_when_a_tree_is_at_hand(self):
        tree = Path(os.environ.get('CHROMIUM_SRC', ''))
        if not os.environ.get('CHROMIUM_SRC') or not (tree / BASE).exists():
            self.skipTest('set CHROMIUM_SRC to a Chromium tree to check every NOTREACHED in BrowserFrameView')
        traps = TRAP.findall((tree / BASE).read_text())
        self.assertTrue(traps, f'no NOTREACHED virtuals found in {BASE}; the pattern needs updating')
        for name in traps:
            with self.subTest(name=name):
                self.assertTrue(overridden(name), f'LinuxHostedFrameView must override {name}: BrowserFrameView traps it')


if __name__ == '__main__':
    unittest.main()
