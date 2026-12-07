#!/usr/bin/env python3
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

REPO = pathlib.Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / 'scripts/engine'))
import series_base  # noqa: E402

BEFORE_SHARED_HOOKS = 'a731b756aab2738181fa52260e1960caa0a8b57b'

OLD_LAYER = '''#!/usr/bin/env bash
set -euo pipefail
src=$CHROMIUM_SRC
mkdir -p "$src/ardia"
printf 'owned\\n' > "$src/ardia/owned.h"
python3 - "$src/hooked.cc" <<'PY'
import sys
path = sys.argv[1]
text = open(path).read()
if "g_hook(url)" not in text:
    open(path, "w").write(text.replace("  Run(url);\\n", "  if (!g_hook(url)) Run(url);\\n"))
PY
'''

NEW_LAYER = '''#!/usr/bin/env bash
set -euo pipefail
src=$CHROMIUM_SRC
mkdir -p "$src/ardia"
printf 'owned\\n' > "$src/ardia/owned.h"
'''

HOOK_PATCH = '''--- a/hooked.cc
+++ b/hooked.cc
@@ -1,3 +1,3 @@
 void Open(const char* url, bool gesture) {
-  Run(url);
+  if (!g_hook(url, gesture)) Run(url);
 }
'''

STEADY_PATCH = '''--- a/steady.cc
+++ b/steady.cc
@@ -1 +1 @@
-steady
+steady, patched
'''


class WarmTreeMovesToANewSeries(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.temp.name)

    def tearDown(self):
        self.temp.cleanup()

    def make_repo(self, name, platform, layer, hook_patch):
        repo = self.root / name
        here = repo / 'engine/patches'
        (here / 'build').mkdir(parents=True)
        shutil.copy2(REPO / 'engine/patches/series.py', here / 'series.py')
        for module in ('pathguard.py', 'target_config.py'):
            shutil.copy2(REPO / 'engine/patches/build' / module, here / 'build' / module)
        guard = here / 'build/pathguard.py'
        guard.write_text(guard.read_text().replace(
            "return os.path.realpath(os.path.join(pwd.getpwuid(os.getuid()).pw_dir, 'chromium-build'))",
            f'return {str(self.root / "protected-unused")!r}'))
        game = here / 'build/game-resource.sh'
        game.write_text('#!/usr/bin/env bash\nexit 0\n')
        game.chmod(0o755)
        ci = repo / 'scripts/engine/ci'
        ci.mkdir(parents=True)
        for module in ('sync_tree.py', 'series_inventory.py'):
            shutil.copy2(REPO / 'scripts/engine/ci' / module, ci / module)
        (here / 'steady.patch').write_text(STEADY_PATCH)
        lines = [f'chromium steady.patch {platform}']
        if hook_patch:
            (here / 'hook.patch').write_text(HOOK_PATCH)
            lines.append('chromium hook.patch')
        lines.append(f'layer engine/core {platform}')
        (here / 'series').write_text('\n'.join(lines) + '\n')
        script = repo / 'engine/core/apply.sh'
        script.parent.mkdir(parents=True)
        (repo / 'engine/core/src/ardia').mkdir(parents=True)
        script.write_text(layer)
        script.chmod(0o755)
        return repo

    def base(self):
        base = self.root / 'base'
        base.mkdir()
        (base / 'hooked.cc').write_text('void Open(const char* url, bool gesture) {\n  Run(url);\n}\n')
        (base / 'steady.cc').write_text('steady\n')
        return base

    def env(self, platform, cpu, tree, base):
        return dict(os.environ, CHROMIUM_SRC=str(tree), AC_SERIES_BASE=str(base), AC_TARGET_OS=platform,
                    AC_TARGET_CPU=cpu, AC_CHROMIUM_BUILD=str(self.root / 'build'))

    def series(self, repo, env, *args):
        return subprocess.run([sys.executable, str(repo / 'engine/patches/series.py'), *args], env=env,
                              capture_output=True, text=True)

    def check_platform(self, platform, cpu):
        base = self.base()
        old = self.make_repo('old', platform, OLD_LAYER, hook_patch=False)
        new = self.make_repo('new', platform, NEW_LAYER, hook_patch=True)
        tree = self.root / 'tree'
        tree.mkdir()
        for rel in ('hooked.cc', 'steady.cc'):
            shutil.copy2(base / rel, tree / rel)
        platform_args = ('--platform', platform, '--cpu', cpu)
        env = self.env(platform, cpu, tree, base)
        warm = self.series(old, env, 'materialize', '--until', 'engine/core', str(self.root / 'old-series'),
                           *platform_args)
        self.assertEqual(warm.returncode, 0, warm.stdout + warm.stderr)
        for rel in ('hooked.cc', 'steady.cc', 'ardia/owned.h'):
            (tree / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(self.root / 'old-series' / rel, tree / rel)
        self.assertIn('  if (!g_hook(url)) Run(url);\n', (tree / 'hooked.cc').read_text())
        past = time.time() - 3600
        os.utime(tree / 'steady.cc', (past, past))

        applied = self.series(new, env, 'apply', *platform_args)
        self.assertNotEqual(applied.returncode, 0, 'series.py apply took the warm tree, so this test no longer models the move')

        synced = subprocess.run([sys.executable, '-I', str(new / 'scripts/engine/ci/sync_tree.py'), '--src', str(tree),
                                 '--base', str(base), *platform_args], env=env, capture_output=True, text=True)
        self.assertEqual(synced.returncode, 0, synced.stdout + synced.stderr)
        self.assertEqual((tree / 'hooked.cc').read_text(),
                         'void Open(const char* url, bool gesture) {\n  if (!g_hook(url, gesture)) Run(url);\n}\n')
        self.assertEqual((tree / 'steady.cc').read_text(), 'steady, patched\n')
        self.assertAlmostEqual((tree / 'steady.cc').stat().st_mtime, past, delta=1)
        checked = self.series(new, env, 'check', *platform_args)
        self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)

    def test_a_mac_tree_built_before_a_hook_moved_from_apply_sh_into_a_patch(self):
        self.check_platform('mac', 'arm64')

    def test_a_linux_tree_built_before_a_hook_moved_from_apply_sh_into_a_patch(self):
        self.check_platform('linux', 'x64')

    def test_a_fresh_tree_gets_the_whole_series_as_series_py_apply_gave_it(self):
        for platform, cpu in (('mac', 'arm64'), ('linux', 'x64')):
            with self.subTest(platform=platform):
                self.tearDown()
                self.setUp()
                base = self.base()
                new = self.make_repo('new', platform, NEW_LAYER, hook_patch=True)
                tree = self.root / 'tree'
                tree.mkdir()
                for rel in ('hooked.cc', 'steady.cc'):
                    shutil.copy2(base / rel, tree / rel)
                env = self.env(platform, cpu, tree, base)
                synced = subprocess.run([sys.executable, '-I', str(new / 'scripts/engine/ci/sync_tree.py'), '--src',
                                         str(tree), '--base', str(base), '--platform', platform, '--cpu', cpu],
                                        env=env, capture_output=True, text=True)
                self.assertEqual(synced.returncode, 0, synced.stdout + synced.stderr)
                self.assertEqual((tree / 'steady.cc').read_text(), 'steady, patched\n')
                self.assertEqual((tree / 'ardia/owned.h').read_text(), 'owned\n')
                self.assertIn('g_hook(url, gesture)', (tree / 'hooked.cc').read_text())

    def test_the_warm_build_paths_bring_the_tree_to_the_series_with_sync_tree(self):
        step = (REPO / 'engine/patches/build/apply-chromium-patches.sh').read_text()
        self.assertIn('scripts/engine/ci/sync_tree.py', step)
        self.assertNotIn('series" apply', step)
        build = (REPO / 'scripts/agent/engine-build').read_text()
        self.assertIn('scripts/engine/ci/sync_tree.py', build)
        self.assertNotIn('series.py" check', build)



def cached_base(platform):
    try:
        row = series_base.find_row(series_base.identity(platform))
    except series_base.Problem:
        return None
    if row is None:
        return None
    path = os.path.join(series_base.default_cache(), row['asset'])
    if not os.path.exists(path) or series_base.sha256_file(path) != row['sha256']:
        return None
    return path


def in_history(rev):
    return subprocess.run(['git', '-C', str(REPO), 'cat-file', '-e', f'{rev}^{{commit}}'], capture_output=True).returncode == 0


class RealTreeFromBeforeTheSharedHooks(unittest.TestCase):
    def check_platform(self, platform):
        archive = cached_base(platform)
        if archive is None or not in_history(BEFORE_SHARED_HOOKS):
            self.skipTest(f'needs the pinned {platform} series base in {series_base.default_cache()} '
                          f'(series-zero-fuzz.py fetches it) and {BEFORE_SHARED_HOOKS[:12]} in history')
        cpu = series_base.DEFAULT_CPU[platform]
        with tempfile.TemporaryDirectory(prefix=f'warm-{platform}-') as scratch:
            scratch = pathlib.Path(scratch)
            old = scratch / 'old'
            old.mkdir()
            listing = subprocess.run(['git', '-C', str(REPO), 'archive', BEFORE_SHARED_HOOKS, 'engine', 'packages',
                                      'apps/browser/assets'], capture_output=True, check=True).stdout
            subprocess.run(['tar', '-x', '-C', str(old)], input=listing, check=True)
            base = scratch / 'base'
            base.mkdir()
            series_base.extract(archive, str(base))
            tree = scratch / 'tree'
            (scratch / 'no-tree').mkdir()
            last = 'engine/ardiacore' if platform == 'mac' else 'engine/ardiacore-linux'
            env = dict(os.environ, CHROMIUM_SRC=str(scratch / 'no-tree'), AC_SERIES_BASE=str(base),
                       AC_CHROMIUM_BUILD=str(scratch / 'build'), GIT_CEILING_DIRECTORIES=str(scratch))
            warm = subprocess.run([sys.executable, str(old / 'engine/patches/series.py'), 'materialize', '--until', last,
                                   str(tree), '--platform', platform, '--cpu', cpu], env=env, capture_output=True,
                                  text=True)
            self.assertEqual(warm.returncode, 0, warm.stdout + warm.stderr)
            self.assertNotIn('chromium-page-prompt-hooks.patch', (old / 'engine/patches/series').read_text())
            synced = subprocess.run([sys.executable, '-I', str(REPO / 'scripts/engine/ci/sync_tree.py'), '--src',
                                     str(tree), '--base', str(base), '--platform', platform, '--cpu', cpu],
                                    env=dict(env, CHROMIUM_SRC=str(tree)), capture_output=True, text=True)
            self.assertEqual(synced.returncode, 0, synced.stdout + synced.stderr)
            handler = (tree / 'chrome/browser/external_protocol/external_protocol_handler.cc').read_text()
            self.assertIn('    bool has_user_gesture,\n    const std::optional<url::Origin>& initiating_origin,', handler)

    def test_a_mac_tree_moves_to_the_shared_hooks(self):
        self.check_platform('mac')

    def test_a_linux_tree_moves_to_the_shared_hooks(self):
        self.check_platform('linux')

if __name__ == '__main__':
    unittest.main()
