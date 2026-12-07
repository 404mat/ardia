#!/usr/bin/env python3
import importlib.util
import json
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


def clean_git_env(**extra):
    env = {name: value for name, value in os.environ.items() if not name.startswith('GIT_')}
    env.update(extra)
    return env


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
        return clean_git_env(CHROMIUM_SRC=str(tree), AC_SERIES_BASE=str(base), AC_TARGET_OS=platform,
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
            env = clean_git_env(CHROMIUM_SRC=str(scratch / 'no-tree'), AC_SERIES_BASE=str(base),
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


LAYER_SCRIPT = '''#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in
  --paths) printf '%s\\n' chrome/browser/ardia/ ardia/linux/; cat "$here/generated.list"; exit 0 ;;
esac
src=$CHROMIUM_SRC
mkdir -p "$src/chrome/browser/ardia" "$src/ardia/linux"
printf 'stub\\n' > "$src/ardia/linux/stub.h"
rsync -r --delete --checksum "$here/src/chrome/browser/ardia/" "$src/chrome/browser/ardia/"
while read -r rel; do
  [[ -n "$rel" ]] || continue
  mkdir -p "$(dirname "$src/$rel")"
  printf 'generated %s\\n' "$rel" > "$src/$rel"
done < "$here/generated.list"
'''


class StepFourOnAWarmTree(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(os.path.realpath(self.temp.name))

    def tearDown(self):
        self.temp.cleanup()

    def make(self, platform, cpu):
        self.platform, self.cpu = platform, cpu
        self.repo = self.root / 'repo'
        build = self.repo / 'engine/patches/build'
        build.mkdir(parents=True)
        shutil.copy2(REPO / 'engine/patches/series.py', self.repo / 'engine/patches/series.py')
        for name in ('env.sh', 'step-guard.sh', 'pathguard.py', 'target_config.py', 'apply-chromium-patches.sh'):
            shutil.copy2(REPO / 'engine/patches/build' / name, build / name)
        game = build / 'game-resource.sh'
        game.write_text('#!/usr/bin/env bash\nexit 0\n')
        game.chmod(0o755)
        ci = self.repo / 'scripts/engine/ci'
        ci.mkdir(parents=True)
        for name in ('sync_tree.py', 'series_inventory.py'):
            shutil.copy2(REPO / 'scripts/engine/ci' / name, ci / name)
        (self.repo / 'engine/patches/steady.patch').write_text(STEADY_PATCH)
        (self.repo / 'engine/patches/series').write_text(f'chromium steady.patch {platform}\nlayer engine/core {platform}\n')
        self.layer = self.repo / 'engine/core'
        (self.layer / 'src/chrome/browser/ardia').mkdir(parents=True)
        (self.layer / 'apply.sh').write_text(LAYER_SCRIPT)
        (self.layer / 'apply.sh').chmod(0o755)
        self.generated([])
        self.cb = self.root / 'build'
        self.tree = self.cb / 'chromium_git/chromium/src'
        self.tree.mkdir(parents=True)
        (self.tree / 'steady.cc').write_text('steady\n')
        (self.tree / 'chrome/browser').mkdir(parents=True)
        (self.tree / 'chrome/browser/BUILD.gn').write_text('chromium\n')
        git = clean_git_env(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1', GIT_AUTHOR_NAME='t',
                            GIT_AUTHOR_EMAIL='t@e', GIT_COMMITTER_NAME='t', GIT_COMMITTER_EMAIL='t@e',
                            GIT_CEILING_DIRECTORIES=str(self.root))
        for args in (('init', '-q'), ('add', '-A'), ('commit', '-q', '-m', 'chromium')):
            subprocess.run(['git', '-C', str(self.tree), *args], env=git, check=True, capture_output=True)
        (self.root / 'locks').mkdir()

    def generated(self, rels):
        (self.layer / 'generated.list').write_text(''.join(f'{rel}\n' for rel in rels))

    def own(self, files):
        owned = self.layer / 'src/chrome/browser/ardia'
        shutil.rmtree(owned)
        owned.mkdir(parents=True)
        for rel, text in files.items():
            (owned / rel).parent.mkdir(parents=True, exist_ok=True)
            (owned / rel).write_text(text)

    def base(self):
        return self.cb / ('series-base' if self.platform == 'mac' else f'series-base-{self.platform}-{self.cpu}')

    def step_four(self):
        env = {name: value for name, value in os.environ.items()
               if not name.startswith(('AC_', 'CHROMIUM_SRC', 'GIT_'))}
        env.update(AC_CHROMIUM_BUILD=str(self.cb), AC_LOCK_ROOT=str(self.root / 'locks'), AC_TARGET_OS=self.platform,
                   AC_TARGET_CPU=self.cpu, GIT_CEILING_DIRECTORIES=str(self.root))
        return subprocess.run([str(REPO / 'scripts/agent/locked'), 'chromium', '--wait', '60', '--',
                               str(self.repo / 'engine/patches/build/apply-chromium-patches.sh'), '--apply'],
                              env=env, capture_output=True, text=True, timeout=300)

    def check(self, result):
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def each_platform(self, body):
        for platform, cpu in (('mac', 'arm64'), ('linux', 'x64')):
            with self.subTest(platform=platform):
                self.tearDown()
                self.setUp()
                self.make(platform, cpu)
                body()

    def test_a_layer_subdirectory_the_series_drops_goes_with_its_files(self):
        def body():
            self.own({'kept.cc': 'kept\n', 'fixtures/old/one.json': '1\n', 'fixtures/old/two.json': '2\n'})
            self.check(self.step_four())
            self.assertTrue((self.tree / 'chrome/browser/ardia/fixtures/old/one.json').exists())
            self.own({'kept.cc': 'kept\n'})
            self.check(self.step_four())
            self.assertFalse((self.tree / 'chrome/browser/ardia/fixtures').exists())
            self.assertEqual((self.tree / 'chrome/browser/ardia/kept.cc').read_text(), 'kept\n')
            self.assertEqual((self.tree / 'chrome/browser/BUILD.gn').read_text(), 'chromium\n')
            self.check(self.step_four())
        self.each_platform(body)

    def test_a_generated_layer_file_the_series_drops_is_removed_not_put_back_from_the_base(self):
        def body():
            self.own({'kept.cc': 'kept\n'})
            self.generated(['ardia/core/page_script.js'])
            self.check(self.step_four())
            self.check(self.step_four())
            self.assertFalse((self.base() / 'ardia/core/page_script.js').exists())
            self.generated([])
            self.check(self.step_four())
            self.assertFalse((self.tree / 'ardia/core/page_script.js').exists())
        self.each_platform(body)

    def test_a_base_holding_a_generated_layer_file_drops_it_before_the_series_stops_making_it(self):
        def body():
            self.own({'kept.cc': 'kept\n'})
            self.generated(['ardia/core/page_script.js'])
            self.check(self.step_four())
            stale = self.base() / 'ardia/core/page_script.js'
            stale.parent.mkdir(parents=True)
            stale.write_text('generated ardia/core/page_script.js\n')
            self.check(self.step_four())
            self.assertFalse(stale.exists())
            self.generated([])
            self.check(self.step_four())
            self.assertFalse((self.tree / 'ardia/core/page_script.js').exists())
        self.each_platform(body)

    def test_a_tree_whose_layer_directory_links_out_of_it_is_refused_before_anything_is_written(self):
        def body():
            self.own({'kept.cc': 'kept\n'})
            elsewhere = self.root / 'elsewhere'
            elsewhere.mkdir()
            (elsewhere / 'theirs.cc').write_text('theirs\n')
            (self.tree / 'chrome/browser/ardia').symlink_to(os.path.relpath(elsewhere, self.tree / 'chrome/browser'))
            result = self.step_four()
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('symlink out of', result.stdout + result.stderr)
            self.assertEqual(sorted(path.name for path in elsewhere.iterdir()), ['theirs.cc'])
            self.assertEqual((self.tree / 'steady.cc').read_text(), 'steady\n')
            self.assertFalse(self.base().exists(), 'capture-base wrote the base before the write check refused the tree')
        self.each_platform(body)

    def test_a_ledger_temp_name_linked_out_of_the_tree_is_never_written_through(self):
        def body():
            self.own({'kept.cc': 'kept\n'})
            self.check(self.step_four())
            precious = self.root / 'precious.json'
            precious.write_text('precious\n')
            (self.tree.parent / '.ardia-ci-touched.json.tmp').symlink_to(precious)
            self.own({'kept.cc': 'kept\n', 'added.cc': 'added\n'})
            self.check(self.step_four())
            self.assertEqual(precious.read_text(), 'precious\n')
            ledger = self.tree.parent / '.ardia-ci-touched.json'
            self.assertFalse(ledger.is_symlink())
            self.assertIn('chrome/browser/ardia/added.cc', ledger.read_text())
        self.each_platform(body)

    def test_a_direct_upgrade_drops_a_generated_file_whose_declaration_is_already_gone(self):
        def body():
            self.own({'kept.cc': 'kept\n'})
            self.generated(['ardia/core/page_script.js'])
            self.check(self.step_four())
            stale = self.base() / 'ardia/core/page_script.js'
            stale.parent.mkdir(parents=True)
            stale.write_text('generated ardia/core/page_script.js\n')
            self.generated([])
            self.check(self.step_four())
            self.assertFalse(stale.exists())
            self.assertFalse((self.tree / 'ardia/core/page_script.js').exists())
            self.assertEqual((self.tree / 'ardia/linux/stub.h').read_text(), 'stub\n')
            self.assertEqual((self.tree / 'steady.cc').read_text(), 'steady, patched\n')
            self.check(self.step_four())
        self.each_platform(body)

    def test_sync_alone_never_puts_back_a_generated_file_from_a_base_that_holds_it(self):
        def body():
            self.own({'kept.cc': 'kept\n'})
            self.generated(['ardia/core/page_script.js'])
            self.check(self.step_four())
            stale = self.base() / 'ardia/core/page_script.js'
            stale.parent.mkdir(parents=True)
            stale.write_text('generated ardia/core/page_script.js\n')
            self.generated([])
            env = {name: value for name, value in os.environ.items()
                   if not name.startswith(('AC_', 'CHROMIUM_SRC', 'GIT_'))}
            env.update(GIT_CEILING_DIRECTORIES=str(self.root))
            synced = subprocess.run([sys.executable, '-I', str(self.repo / 'scripts/engine/ci/sync_tree.py'), '--src',
                                     str(self.tree), '--base', str(self.base()), '--platform', self.platform,
                                     '--cpu', self.cpu], env=env, capture_output=True, text=True)
            self.check(synced)
            self.assertFalse((self.tree / 'ardia/core/page_script.js').exists())
        self.each_platform(body)

    def sync_alone(self):
        env = {name: value for name, value in os.environ.items()
               if not name.startswith(('AC_', 'CHROMIUM_SRC', 'GIT_'))}
        env.update(GIT_CEILING_DIRECTORIES=str(self.root))
        return subprocess.run([sys.executable, '-I', str(self.repo / 'scripts/engine/ci/sync_tree.py'), '--src',
                               str(self.tree), '--base', str(self.base()), '--platform', self.platform,
                               '--cpu', self.cpu], env=env, capture_output=True, text=True)

    def retire_the_only_output_of_a_layer_root(self, run):
        self.own({'kept.cc': 'kept\n'})
        self.generated(['retired-layer/asset.txt'])
        self.check(self.step_four())
        stale = self.base() / 'retired-layer/asset.txt'
        stale.parent.mkdir(parents=True)
        stale.write_text('generated retired-layer/asset.txt\n')
        self.generated([])
        self.check(run())
        self.assertFalse((self.tree / 'retired-layer/asset.txt').exists())
        self.assertFalse(stale.exists())
        self.check(self.step_four())
        self.assertFalse((self.tree / 'retired-layer/asset.txt').exists())

    def test_step_four_drops_the_last_output_of_a_retired_layer_root(self):
        self.each_platform(lambda: self.retire_the_only_output_of_a_layer_root(self.step_four))

    def test_sync_alone_drops_the_last_output_of_a_retired_layer_root(self):
        self.each_platform(lambda: self.retire_the_only_output_of_a_layer_root(self.sync_alone))

    def interrupt(self, new_files, done):
        ledger = self.tree.parent / '.ardia-ci-touched.json'
        record = json.loads(ledger.read_text())
        record['paths'] = sorted(set(record['paths']) | {f'chrome/browser/ardia/{rel}' for rel in new_files})
        ledger.write_text(json.dumps(record) + '\n')
        self.own(new_files)
        done(self.tree / 'chrome/browser/ardia')

    def test_a_retry_after_a_directory_became_a_file_before_the_ledger_was_written(self):
        def body():
            self.own({'kept.cc': 'kept\n', 'fixtures/old/one.json': '1\n'})
            self.check(self.step_four())

            def done(owned):
                shutil.rmtree(owned / 'fixtures')
                (owned / 'fixtures').write_text('now a file\n')
            self.interrupt({'kept.cc': 'kept\n', 'fixtures': 'now a file\n'}, done)
            self.check(self.step_four())
            self.assertEqual((self.tree / 'chrome/browser/ardia/fixtures').read_text(), 'now a file\n')
            self.check(self.step_four())
        self.each_platform(body)

    def test_a_retry_after_a_file_became_a_directory_before_the_ledger_was_written(self):
        def body():
            self.own({'kept.cc': 'kept\n', 'fixtures': 'a file\n'})
            self.check(self.step_four())

            def done(owned):
                (owned / 'fixtures').unlink()
                (owned / 'fixtures/new').mkdir(parents=True)
                (owned / 'fixtures/new/two.json').write_text('2\n')
            self.interrupt({'kept.cc': 'kept\n', 'fixtures/new/two.json': '2\n'}, done)
            self.check(self.step_four())
            self.assertEqual((self.tree / 'chrome/browser/ardia/fixtures/new/two.json').read_text(), '2\n')
            self.check(self.step_four())
        self.each_platform(body)

    def test_a_generated_file_listed_alone_gives_way_to_a_file_where_its_directory_was(self):
        def body():
            self.own({'kept.cc': 'kept\n'})
            self.generated(['ardia/core/old/page_script.js'])
            self.check(self.step_four())
            self.generated(['ardia/core/old'])
            self.check(self.step_four())
            self.assertEqual((self.tree / 'ardia/core/old').read_text(), 'generated ardia/core/old\n')
            self.generated([])
            self.check(self.step_four())
            self.assertFalse((self.tree / 'ardia/core').exists())
            self.assertEqual((self.tree / 'ardia/linux/stub.h').read_text(), 'stub\n')
        self.each_platform(body)

    def replace_stale_base_directory_with_generated_file(self, run):
        self.own({'kept.cc': 'kept\n'})
        self.generated(['ardia/core/old/page_script.js'])
        self.check(self.step_four())
        stale = self.base() / 'ardia/core/old/page_script.js'
        stale.parent.mkdir(parents=True)
        stale.write_text('generated ardia/core/old/page_script.js\n')
        self.generated(['ardia/core/old'])
        self.check(run())
        self.assertEqual((self.tree / 'ardia/core/old').read_text(), 'generated ardia/core/old\n')
        self.assertFalse((self.base() / 'ardia/core/old').exists())
        self.check(run())

    def test_step_four_replaces_a_stale_base_directory_with_a_generated_file(self):
        self.each_platform(lambda: self.replace_stale_base_directory_with_generated_file(self.step_four))

    def test_sync_alone_replaces_a_stale_base_directory_with_a_generated_file(self):
        self.each_platform(lambda: self.replace_stale_base_directory_with_generated_file(self.sync_alone))

    def test_ledger_rejects_invalid_roots_without_touching_base(self):
        def body():
            self.own({'kept.cc': 'kept\n'})
            self.check(self.step_four())
            ledger = self.tree.parent / '.ardia-ci-touched.json'
            original = json.loads(ledger.read_text())
            for bad in ('.', '..', '/tmp/ardia-bad', 'a/../b', 'a/', 'a//b', ''):
                ledger.write_text(json.dumps({**original, 'roots': [bad]}) + '\n')
                for run in (self.sync_alone, self.step_four):
                    result = run()
                    self.assertNotEqual(result.returncode, 0, bad)
                    self.assertEqual((self.base() / 'steady.cc').read_text(), 'steady\n', bad)
                ledger.write_text(json.dumps({**original, 'layer_paths': [bad]}) + '\n')
                result = self.sync_alone()
                self.assertNotEqual(result.returncode, 0, bad)
                self.assertEqual((self.base() / 'steady.cc').read_text(), 'steady\n', bad)
        self.each_platform(body)

    def test_ledger_rejects_symlinked_roots_in_base_and_tree(self):
        def body():
            self.own({'kept.cc': 'kept\n'})
            self.check(self.step_four())
            ledger = self.tree.parent / '.ardia-ci-touched.json'
            original = json.loads(ledger.read_text())
            elsewhere = self.root / 'elsewhere'
            elsewhere.mkdir()
            (elsewhere / 'keep.txt').write_text('keep\n')
            cases = (
                ('base-outside', self.base() / 'escaped', elsewhere, 'escaped'),
                ('base-inside', self.base() / 'alias', self.base() / 'steady.cc', 'alias'),
                ('base-parent', self.base() / 'link', elsewhere, 'link/sub'),
                ('tree-outside', self.tree / 'escaped', elsewhere, 'escaped'),
                ('tree-inside', self.tree / 'alias', self.tree / 'chrome', 'alias'),
                ('tree-parent', self.tree / 'link', elsewhere, 'link/sub'),
            )
            for name, link_path, target, root_entry in cases:
                link_path.symlink_to(target)
                try:
                    ledger.write_text(json.dumps({**original, 'roots': sorted(set(original['roots']) | {root_entry})}) + '\n')
                    result = self.sync_alone()
                    self.assertNotEqual(result.returncode, 0, name)
                    self.assertEqual((elsewhere / 'keep.txt').read_text(), 'keep\n', name)
                    self.assertEqual((self.base() / 'steady.cc').read_text(), 'steady\n', name)
                    self.assertEqual((self.tree / 'chrome/browser/BUILD.gn').read_text(), 'chromium\n', name)
                finally:
                    link_path.unlink(missing_ok=True)
        self.each_platform(body)

    def test_a_nested_layer_root_under_a_patch_touched_directory_is_cleaned_up_when_retired(self):
        helium_patch = (
            '--- a/helium_services/schema.cc\n'
            '+++ b/helium_services/schema.cc\n'
            '@@ -1 +1 @@\n'
            '-helium\n'
            '+helium, patched\n'
        )

        def body():
            (self.tree / 'helium_services').mkdir()
            (self.tree / 'helium_services/schema.cc').write_text('helium\n')
            (self.repo / 'engine/patches/helium.patch').write_text(helium_patch)
            (self.repo / 'engine/patches/series').write_text(
                f'chromium steady.patch {self.platform}\n'
                f'chromium helium.patch {self.platform}\n'
                f'layer engine/core {self.platform}\n'
            )
            self.own({'kept.cc': 'kept\n'})
            self.generated(['helium_services/ardia/asset.txt'])
            self.check(self.step_four())
            self.assertEqual((self.tree / 'helium_services/schema.cc').read_text(), 'helium, patched\n')
            self.assertEqual((self.base() / 'helium_services/schema.cc').read_text(), 'helium\n')
            self.assertFalse((self.base() / 'helium_services/ardia/asset.txt').exists())
            stale = self.base() / 'helium_services/ardia/asset.txt'
            stale.parent.mkdir(parents=True)
            stale.write_text('generated helium_services/ardia/asset.txt\n')
            self.generated([])
            self.check(self.sync_alone())
            self.assertFalse((self.tree / 'helium_services/ardia/asset.txt').exists())
            self.assertFalse((self.tree / 'helium_services/ardia').exists())
            self.assertFalse(stale.exists())
            self.assertEqual((self.tree / 'helium_services/schema.cc').read_text(), 'helium, patched\n')
            self.assertEqual((self.base() / 'helium_services/schema.cc').read_text(), 'helium\n')
            self.check(self.step_four())
        self.each_platform(body)

    def test_a_legacy_ledger_without_roots_restores_a_dropped_helium_original(self):
        helium_patch = (
            '--- a/components/helium_services/schema.cc\n'
            '+++ b/components/helium_services/schema.cc\n'
            '@@ -1 +1 @@\n'
            '-helium\n'
            '+helium, patched\n'
        )

        def body():
            (self.tree / 'components').mkdir()
            (self.tree / 'components/BUILD.gn').write_text('chromium\n')
            git = clean_git_env(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1', GIT_AUTHOR_NAME='t',
                                GIT_AUTHOR_EMAIL='t@e', GIT_COMMITTER_NAME='t', GIT_COMMITTER_EMAIL='t@e',
                                GIT_CEILING_DIRECTORIES=str(self.root))
            for args in (('add', 'components/BUILD.gn'), ('commit', '-q', '-m', 'components')):
                subprocess.run(['git', '-C', str(self.tree), *args], env=git, check=True, capture_output=True)
            (self.tree / 'components/helium_services').mkdir()
            (self.tree / 'components/helium_services/schema.cc').write_text('helium\n')
            (self.repo / 'engine/patches/helium.patch').write_text(helium_patch)
            (self.repo / 'engine/patches/series').write_text(
                f'chromium steady.patch {self.platform}\n'
                f'chromium helium.patch {self.platform}\n'
                f'layer engine/core {self.platform}\n'
            )
            self.own({'kept.cc': 'kept\n'})
            self.check(self.step_four())
            self.assertEqual((self.base() / 'components/helium_services/schema.cc').read_text(), 'helium\n')
            self.assertEqual((self.tree / 'components/helium_services/schema.cc').read_text(), 'helium, patched\n')
            ledger = self.tree.parent / '.ardia-ci-touched.json'
            record = json.loads(ledger.read_text())
            ledger.write_text(json.dumps({'paths': record['paths']}) + '\n')
            (self.repo / 'engine/patches/helium.patch').unlink()
            (self.repo / 'engine/patches/series').write_text(
                f'chromium steady.patch {self.platform}\n'
                f'layer engine/core {self.platform}\n'
            )
            self.check(self.sync_alone())
            self.assertEqual((self.base() / 'components/helium_services/schema.cc').read_text(), 'helium\n')
            self.assertEqual((self.tree / 'components/helium_services/schema.cc').read_text(), 'helium\n')
            upgraded = json.loads(ledger.read_text())
            self.assertNotIn('components/helium_services', upgraded['roots'])
        self.each_platform(body)

    def swap_layer_dir_to_file_with_sibling_patch(self, run):
        helium_patch = (
            '--- a/helium_services/schema.cc\n'
            '+++ b/helium_services/schema.cc\n'
            '@@ -1 +1 @@\n'
            '-helium\n'
            '+helium, patched\n'
        )
        (self.tree / 'helium_services').mkdir()
        (self.tree / 'helium_services/schema.cc').write_text('helium\n')
        self.own({'kept.cc': 'kept\n'})
        self.generated(['helium_services/generated/asset.txt'])
        self.check(self.step_four())
        ledger = self.tree.parent / '.ardia-ci-touched.json'
        before = json.loads(ledger.read_text())
        self.assertIn('helium_services', before['roots'])
        self.assertIn('helium_services/generated/asset.txt', before['layer_paths'])
        stale = self.base() / 'helium_services/generated/asset.txt'
        stale.parent.mkdir(parents=True)
        stale.write_text('generated helium_services/generated/asset.txt\n')
        (self.repo / 'engine/patches/helium.patch').write_text(helium_patch)
        (self.repo / 'engine/patches/series').write_text(
            f'chromium steady.patch {self.platform}\n'
            f'chromium helium.patch {self.platform}\n'
            f'layer engine/core {self.platform}\n'
        )
        self.generated(['helium_services/generated'])
        self.check(run())
        self.assertEqual((self.tree / 'helium_services/schema.cc').read_text(), 'helium, patched\n')
        self.assertEqual((self.base() / 'helium_services/schema.cc').read_text(), 'helium\n')
        self.assertEqual((self.tree / 'helium_services/generated').read_text(), 'generated helium_services/generated\n')
        self.assertFalse((self.base() / 'helium_services/generated').exists())
        self.check(run())
        after = json.loads(ledger.read_text())
        ledger.write_text(json.dumps({
            'paths': sorted(set(after['paths']) | {'helium_services/generated/asset.txt'}),
            'roots': after['roots'],
            'layer_paths': sorted(set(after['layer_paths']) | {'helium_services/generated/asset.txt'}),
        }) + '\n')
        self.check(run())
        self.assertEqual((self.tree / 'helium_services/generated').read_text(), 'generated helium_services/generated\n')
        self.generated([])
        self.check(run())
        self.assertFalse((self.tree / 'helium_services/generated').exists())
        self.assertEqual((self.tree / 'helium_services/schema.cc').read_text(), 'helium, patched\n')
        self.assertEqual((self.base() / 'helium_services/schema.cc').read_text(), 'helium\n')

    def test_step_four_swaps_a_layer_directory_to_a_file_when_a_sibling_patch_is_added(self):
        self.each_platform(lambda: self.swap_layer_dir_to_file_with_sibling_patch(self.step_four))

    def test_sync_alone_swaps_a_layer_directory_to_a_file_when_a_sibling_patch_is_added(self):
        self.each_platform(lambda: self.swap_layer_dir_to_file_with_sibling_patch(self.sync_alone))

    def test_dropping_a_helium_patch_while_a_layer_writes_a_sibling_keeps_and_restores_the_cached_original(self):
        helium_patch = (
            '--- a/helium_services/schema.cc\n'
            '+++ b/helium_services/schema.cc\n'
            '@@ -1 +1 @@\n'
            '-helium\n'
            '+helium, patched\n'
        )

        def body():
            (self.tree / 'helium_services').mkdir()
            (self.tree / 'helium_services/schema.cc').write_text('helium\n')
            (self.repo / 'engine/patches/helium.patch').write_text(helium_patch)
            (self.repo / 'engine/patches/series').write_text(
                f'chromium steady.patch {self.platform}\n'
                f'chromium helium.patch {self.platform}\n'
                f'layer engine/core {self.platform}\n'
            )
            self.own({'kept.cc': 'kept\n'})
            self.check(self.step_four())
            self.assertEqual((self.base() / 'helium_services/schema.cc').read_text(), 'helium\n')
            self.assertEqual((self.tree / 'helium_services/schema.cc').read_text(), 'helium, patched\n')
            (self.repo / 'engine/patches/helium.patch').unlink()
            (self.repo / 'engine/patches/series').write_text(
                f'chromium steady.patch {self.platform}\n'
                f'layer engine/core {self.platform}\n'
            )
            self.generated(['helium_services/generated/asset.txt'])
            self.check(self.sync_alone())
            self.assertEqual((self.base() / 'helium_services/schema.cc').read_text(), 'helium\n')
            self.assertEqual((self.tree / 'helium_services/schema.cc').read_text(), 'helium\n')
            self.assertEqual((self.tree / 'helium_services/generated/asset.txt').read_text(),
                             'generated helium_services/generated/asset.txt\n')
            ledger = json.loads((self.tree.parent / '.ardia-ci-touched.json').read_text())
            self.assertIn('helium_services/generated', ledger['roots'])
            self.assertNotIn('helium_services', ledger['roots'])
            self.generated([])
            self.check(self.sync_alone())
            self.assertFalse((self.tree / 'helium_services/generated').exists())
            self.assertEqual((self.tree / 'helium_services/schema.cc').read_text(), 'helium\n')
            self.assertEqual((self.base() / 'helium_services/schema.cc').read_text(), 'helium\n')
        self.each_platform(body)

    def test_capture_base_and_sync_refuse_overlapping_src_and_base(self):
        def body():
            self.own({'kept.cc': 'kept\n'})
            self.check(self.step_four())
            env = {name: value for name, value in os.environ.items()
                   if not name.startswith(('AC_', 'CHROMIUM_SRC', 'GIT_'))}
            env.update(CHROMIUM_SRC=str(self.tree), AC_CHROMIUM_BUILD=str(self.cb),
                       AC_TARGET_OS=self.platform, AC_TARGET_CPU=self.cpu,
                       GIT_CEILING_DIRECTORIES=str(self.root))
            overlapping = (self.tree, self.tree / 'nested-base', self.tree.parent)
            for bad_base in overlapping:
                for extra in (['--preflight'], []):
                    synced = subprocess.run(
                        [sys.executable, '-I', str(self.repo / 'scripts/engine/ci/sync_tree.py'),
                         '--src', str(self.tree), '--base', str(bad_base),
                         '--platform', self.platform, '--cpu', self.cpu, *extra],
                        env=env, capture_output=True, text=True,
                    )
                    self.assertNotEqual(synced.returncode, 0, (bad_base, extra))
                captured = subprocess.run(
                    [sys.executable, str(self.repo / 'engine/patches/series.py'), 'capture-base',
                     '--platform', self.platform, '--cpu', self.cpu],
                    env=dict(env, AC_SERIES_BASE=str(bad_base)), capture_output=True, text=True,
                )
                self.assertNotEqual(captured.returncode, 0, bad_base)
                self.assertEqual((self.tree / 'chrome/browser/ardia/kept.cc').read_text(), 'kept\n', bad_base)
        self.each_platform(body)

    def test_a_layer_subdirectory_becomes_a_file_and_a_file_becomes_a_subdirectory(self):
        def body():
            self.own({'kept.cc': 'kept\n', 'fixtures/old/one.json': '1\n'})
            self.check(self.step_four())
            self.own({'kept.cc': 'kept\n', 'fixtures': 'now a file\n'})
            self.check(self.step_four())
            self.assertEqual((self.tree / 'chrome/browser/ardia/fixtures').read_text(), 'now a file\n')
            self.own({'kept.cc': 'kept\n', 'fixtures/new/two.json': '2\n'})
            self.check(self.step_four())
            self.assertEqual((self.tree / 'chrome/browser/ardia/fixtures/new/two.json').read_text(), '2\n')
            self.check(self.step_four())
        self.each_platform(body)

    def test_engine_build_refuses_a_tree_whose_layer_directory_links_out_of_it(self):
        src = self.root / 'build/chromium_git/chromium/src'
        (src / 'out/Release_GN_arm64').mkdir(parents=True)
        (src / 'chrome/browser').mkdir(parents=True)
        elsewhere = self.root / 'elsewhere'
        elsewhere.mkdir()
        (elsewhere / 'theirs.cc').write_text('theirs\n')
        (src / 'chrome/browser/ardia').symlink_to(elsewhere)
        base = self.root / 'build/series-base'
        base.mkdir()
        (self.root / 'locks').mkdir()
        env = {name: value for name, value in os.environ.items()
               if not name.startswith(('AC_', 'CHROMIUM_SRC', 'GIT_'))}
        env.update(CHROMIUM_SRC=str(src), AC_SERIES_BASE=str(base), AC_LOCK_ROOT=str(self.root / 'locks'))
        result = subprocess.run([str(REPO / 'scripts/agent/engine-build'), '--wait', '60'], env=env,
                                capture_output=True, text=True, timeout=300)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('FAILED at "scripts/engine/ci/sync_tree.py"', result.stderr)
        self.assertIn('symlink out of', result.stdout + result.stderr)
        self.assertEqual(sorted(path.name for path in elsewhere.iterdir()), ['theirs.cc'])
        self.assertEqual(sorted(path.name for path in base.iterdir()), [])



class ArdiaRoots(unittest.TestCase):
    def load_series(self):
        sys.path.insert(0, str(REPO / 'engine/patches/build'))
        spec = importlib.util.spec_from_file_location('series_under_test', REPO / 'engine/patches/series.py')
        series = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(series)
        return series

    def make_repo(self, scratch):
        from unittest.mock import patch
        src = pathlib.Path(os.path.realpath(scratch))
        (src / 'chrome').mkdir(parents=True)
        (src / 'chrome/BUILD.gn').write_text('chromium\n')
        env = clean_git_env(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1', GIT_AUTHOR_NAME='t',
                            GIT_AUTHOR_EMAIL='t@e', GIT_COMMITTER_NAME='t', GIT_COMMITTER_EMAIL='t@e',
                            GIT_CEILING_DIRECTORIES=str(src.parent))
        for args in (('init', '-q'), ('add', '-A'), ('commit', '-q', '-m', 'chromium')):
            subprocess.run(['git', '-C', str(src), *args], env=env, check=True, capture_output=True)
        patcher = patch.dict(os.environ, clean_git_env(GIT_CEILING_DIRECTORIES=str(src.parent)), clear=True)
        patcher.start()
        self.addCleanup(patcher.stop)
        return src

    def test_a_directory_a_patch_touches_is_never_an_ardia_only_root(self):
        series = self.load_series()
        with tempfile.TemporaryDirectory() as scratch:
            src = self.make_repo(scratch)
            (src / 'helium_services').mkdir()
            (src / 'helium_services/schema.cc').write_text('helium\n')
            roots = series.ardia_roots(str(src), [('ardia/linux', True), ('chrome/ardia', True)],
                                       known=['helium_services', 'retired-layer', 'chrome'],
                                       patched={'helium_services/schema.cc'})
            self.assertEqual(roots, {'ardia', 'chrome/ardia', 'retired-layer'})

    def test_patch_exclusion_descends_to_eligible_nested_ardia_root(self):
        series = self.load_series()
        with tempfile.TemporaryDirectory() as scratch:
            src = self.make_repo(scratch)
            (src / 'helium_services/ardia').mkdir(parents=True)
            (src / 'helium_services/schema.cc').write_text('helium\n')
            (src / 'helium_services/ardia/asset.txt').write_text('asset\n')
            roots = series.ardia_roots(str(src), [('helium_services/ardia/asset.txt', False)],
                                       patched={'helium_services/schema.cc'})
            self.assertEqual(roots, {'helium_services/ardia'})

    def test_invalid_root_paths_are_rejected(self):
        series = self.load_series()
        with tempfile.TemporaryDirectory() as scratch:
            src = self.make_repo(scratch)
            for bad in ('.', '..', '/tmp', 'a/../b', 'a/', 'a//b', '', 'a\\b'):
                with self.assertRaises(ValueError, msg=bad):
                    series.ardia_only(str(src), [bad])
                with self.assertRaises(ValueError, msg=bad):
                    series.ardia_roots(str(src), [], known=[bad])

    def test_a_cached_original_in_base_prevents_its_directory_from_becoming_an_ardia_only_root(self):
        series = self.load_series()
        with tempfile.TemporaryDirectory() as scratch:
            src = self.make_repo(pathlib.Path(scratch) / 'src')
            base = pathlib.Path(os.path.realpath(scratch)) / 'base'
            (base / 'components/helium_services').mkdir(parents=True)
            (base / 'components/helium_services/schema.cc').write_text('helium\n')
            (src / 'components/helium_services/generated').mkdir(parents=True)
            (src / 'components/helium_services/schema.cc').write_text('helium\n')
            (src / 'components/helium_services/generated/asset.txt').write_text('asset\n')
            roots = series.ardia_roots(str(src), [('components/helium_services/generated/asset.txt', False)],
                                       base=str(base))
            self.assertEqual(roots, {'components/helium_services/generated'})

if __name__ == '__main__':
    unittest.main()
