import pathlib
import subprocess
import tempfile
import unittest

from support import VALUES, compile_and_run

ROOT = pathlib.Path(__file__).resolve().parents[1]
LINUX = ROOT / 'src/ardia/linux'


class SiteControlsHelperTests(unittest.TestCase):
    def test_permissions_data_clearing_and_blocker_state_machine(self):
        with tempfile.TemporaryDirectory(prefix='ardia-site-controls-') as directory:
            include = pathlib.Path(directory) / 'include'
            (include / 'base').mkdir(parents=True)
            (include / 'base/values.h').write_text(VALUES)
            output = compile_and_run(self, 'site-controls', [
                LINUX / 'ac_linux_site_controls.cc', ROOT / 'tests/fixtures/site_controls_scenarios.cc',
            ], extra_includes=[include])
        self.assertIn('site controls scenarios passed', output)

    def test_hiding_rule_agrees_with_the_shared_rule_on_the_hostile_corpus(self):
        with tempfile.TemporaryDirectory(prefix='ardia-hiding-corpus-') as directory:
            include = pathlib.Path(directory) / 'include'
            (include / 'base').mkdir(parents=True)
            (include / 'base/values.h').write_text(VALUES)
            corpus = pathlib.Path(directory) / 'corpus.txt'
            subprocess.run(['node', str(ROOT.parents[1] / 'scripts/security/hiding-rule-corpus.mjs'), str(corpus)],
                           check=True, capture_output=True, text=True, timeout=60)
            output = compile_and_run(self, 'site-controls-corpus', [
                LINUX / 'ac_linux_site_controls.cc', ROOT / 'tests/fixtures/site_controls_scenarios.cc',
            ], args=[str(corpus)], extra_includes=[include])
        self.assertRegex(output, r'hiding rule corpus agreed on \d{3,} filters')

    def test_listing_keeps_legacy_rules_the_write_check_refuses(self):
        with tempfile.TemporaryDirectory(prefix='ardia-hiding-legacy-') as directory:
            include = pathlib.Path(directory) / 'include'
            (include / 'base').mkdir(parents=True)
            (include / 'base/values.h').write_text(VALUES)
            output = compile_and_run(self, 'site-controls-legacy', [
                LINUX / 'ac_linux_site_controls.cc', ROOT / 'tests/fixtures/site_controls_scenarios.cc',
            ], args=['--legacy-listing'], extra_includes=[include])
        self.assertIn('legacy hidden elements listed and removable: 3', output)

    def test_bridge_page_against_a_simulated_ublock_dashboard(self):
        result = subprocess.run(['node', '--test', str(ROOT / 'tests/content_blocker_bridge.test.mjs')],
                                capture_output=True, text=True, timeout=120)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertRegex(result.stdout, r'pass 22\b')


if __name__ == '__main__':
    unittest.main()
