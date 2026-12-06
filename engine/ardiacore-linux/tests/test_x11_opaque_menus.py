import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PATCHES = ROOT.parent / 'patches'
PATCH = PATCHES / 'chromium-linux-x11-opaque-menus.patch'
MENU_CONFIG_LINUX = 'ui/views/controls/menu/menu_config_linux.cc'

MENU_CONFIG_LINUX_158 = '''// Copyright 2015 The Chromium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

#include "ui/views/controls/menu/menu_config.h"

#include "ui/ozone/public/ozone_platform.h"

namespace views {

void MenuConfig::InitPlatform() {
  use_bubble_border = true;
}

}  // namespace views
'''

MENU_CONFIG_STUB = '''#pragma once
namespace views {
struct MenuConfig {
  void InitPlatform();
  bool use_bubble_border = false;
  int corner_radius = 8;
  int auxiliary_corner_radius = 4;
  int touchable_corner_radius = 12;
};
}
'''

OZONE_STUB = '''#pragma once
#include <cstdlib>
#include <cstring>
namespace ui {
struct OzonePlatform {
  static bool RunningOnX11ForTest() {
    const char* platform = std::getenv("STUB_OZONE_PLATFORM");
    return platform && std::strcmp(platform, "x11") == 0;
  }
};
}
'''

REPORT = '''#include <cstdio>
#include "ui/views/controls/menu/menu_config.h"
int main() {
  views::MenuConfig config;
  config.InitPlatform();
  std::printf("%d %d %d %d\\n", config.use_bubble_border, config.corner_radius, config.auxiliary_corner_radius,
              config.touchable_corner_radius);
  return 0;
}
'''


class X11OpaqueMenuTests(unittest.TestCase):
    def test_the_patch_is_linux_only_and_listed_once(self):
        steps = [line.split() for line in (PATCHES / 'series').read_text().splitlines() if line.startswith('chromium ')]
        names = [step[1] for step in steps]
        self.assertEqual(names.count(PATCH.name), 1)
        self.assertEqual(steps[names.index(PATCH.name)], ['chromium', PATCH.name, 'linux'])

    def patched_menu_config(self, directory):
        source = Path(directory) / MENU_CONFIG_LINUX
        source.parent.mkdir(parents=True)
        source.write_text(MENU_CONFIG_LINUX_158)
        result = subprocess.run(['git', 'apply', '--whitespace=nowarn', str(PATCH)], cwd=directory,
                                capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        return source

    def test_the_patch_applies_to_the_chromium_158_menu_config(self):
        if shutil.which('git') is None:
            self.skipTest('git is unavailable')
        with tempfile.TemporaryDirectory(prefix='ardia-menus-') as directory:
            patched = self.patched_menu_config(directory).read_text()
            self.assertIn('use_bubble_border = !ui::OzonePlatform::RunningOnX11ForTest();', patched)
            self.assertNotIn('use_bubble_border = true;', patched)

    def run_menu_config(self, platform):
        if shutil.which('git') is None:
            self.skipTest('git is unavailable')
        compiler = os.environ.get('CXX', 'c++')
        if shutil.which(compiler) is None:
            self.skipTest(f'{compiler} is unavailable')
        with tempfile.TemporaryDirectory(prefix='ardia-menus-') as directory:
            source = self.patched_menu_config(directory)
            stubs = Path(directory) / 'stubs'
            (stubs / 'ui/views/controls/menu').mkdir(parents=True)
            (stubs / 'ui/ozone/public').mkdir(parents=True)
            (stubs / 'ui/views/controls/menu/menu_config.h').write_text(MENU_CONFIG_STUB)
            (stubs / 'ui/ozone/public/ozone_platform.h').write_text(OZONE_STUB)
            report = Path(directory) / 'report.cc'
            report.write_text(REPORT)
            binary = Path(directory) / 'report'
            subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-I', str(stubs), str(source),
                            str(report), '-o', str(binary)], check=True, text=True, timeout=180)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30,
                                    env={**os.environ, 'STUB_OZONE_PLATFORM': platform})
            self.assertEqual(result.returncode, 0, result.stderr)
            return [int(field) for field in result.stdout.split()]

    def test_x11_menus_have_no_bubble_border_and_square_corners(self):
        self.assertEqual(self.run_menu_config('x11'), [0, 0, 0, 12])

    def test_wayland_menus_keep_the_bubble_border_and_their_corners(self):
        self.assertEqual(self.run_menu_config('wayland'), [1, 8, 4, 12])


if __name__ == '__main__':
    unittest.main()
