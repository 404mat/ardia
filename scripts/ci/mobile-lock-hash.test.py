import importlib.util
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SCRIPT = Path(__file__).with_name("mobile-lock-hash.py")
SPEC = importlib.util.spec_from_file_location("mobile_lock_hash", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


SAMPLE_LOCK = """version = 4

[[package]]
name = "mobile"
version = "0.3.0"
dependencies = [
 "base64 0.22.1",
 "shared-dep",
]

[[package]]
name = "app"
version = "0.3.0"
dependencies = [
 "base64 0.23.1",
 "desktop-only",
]

[[package]]
name = "base64"
version = "0.22.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aaa111"

[[package]]
name = "base64"
version = "0.23.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "bbb222"

[[package]]
name = "shared-dep"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ccc333"
dependencies = [
 "leaf-dep",
]

[[package]]
name = "leaf-dep"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ddd444"

[[package]]
name = "desktop-only"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "eee555"
"""

SAMPLE_MANIFEST = """[workspace]
resolver = "2"
members = ["crates/mobile", "crates/app"]

[workspace.package]
edition = "2024"

[workspace.lints.clippy]
perf = { level = "deny", priority = -1 }

[workspace.dependencies]
base64 = { version = "0.22", features = ["alloc"] }
desktop-only = "2.0"

[patch."https://github.com/example/desktop"]
desktop-only = { path = "third_party/desktop-only" }

[profile.mobile]
inherits = "release"
opt-level = "s"

[profile.mobile-ci]
inherits = "mobile"
opt-level = 1

[profile.dev-fast]
inherits = "dev"
opt-level = 0

[profile.test.package.app]
opt-level = 2

[profile.test.package.mobile]
opt-level = 1
"""

SAMPLE_TOOLCHAIN = """[toolchain]
channel = "1.100.0"
components = ["rustfmt", "clippy"]
"""


class MobileLockHashTest(unittest.TestCase):
    def test_desktop_lock_churn_does_not_change_hash(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("mobile",)
        )
        edited_desktop = SAMPLE_LOCK.replace('version = "2.0.0"', 'version = "2.1.0"').replace("eee555", "fff666")
        self.assertEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                edited_desktop, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("mobile",)
            ),
        )

    def test_removing_desktop_duplicate_version_keeps_canonical_hash(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("mobile",)
        )
        deduped = """version = 4

[[package]]
name = "mobile"
version = "0.3.0"
dependencies = [
 "base64",
 "shared-dep",
]

[[package]]
name = "base64"
version = "0.22.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aaa111"

[[package]]
name = "shared-dep"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ccc333"
dependencies = [
 "leaf-dep",
]

[[package]]
name = "leaf-dep"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ddd444"
"""
        self.assertEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                deduped, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("mobile",)
            ),
        )

    def test_transitive_mobile_dep_change_changes_hash(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("mobile",)
        )
        bumped_leaf = SAMPLE_LOCK.replace('version = "0.5.0"', 'version = "0.5.1"')
        self.assertNotEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                bumped_leaf, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("mobile",)
            ),
        )
        bumped_checksum = SAMPLE_LOCK.replace("ddd444", "ddd999")
        self.assertNotEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                bumped_checksum, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("mobile",)
            ),
        )

    def test_manifest_desktop_edits_ignored_and_mobile_edits_detected(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("mobile",)
        )
        desktop_manifest = (
            SAMPLE_MANIFEST
            .replace('members = ["crates/mobile", "crates/app"]', 'members = ["crates/mobile", "crates/app", "crates/extra"]')
            .replace('desktop-only = "2.0"', 'desktop-only = "3.0"')
            .replace('[profile.dev-fast]\ninherits = "dev"\nopt-level = 0', '[profile.dev-fast]\ninherits = "dev"\nopt-level = 1')
            .replace('[profile.test.package.app]\nopt-level = 2', '[profile.test.package.app]\nopt-level = 3')
        )
        self.assertEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                SAMPLE_LOCK, desktop_manifest, SAMPLE_TOOLCHAIN, roots=("mobile",)
            ),
        )
        for changed in (
            SAMPLE_MANIFEST.replace('features = ["alloc"]', 'features = ["alloc", "std"]'),
            SAMPLE_MANIFEST.replace('[profile.mobile-ci]\ninherits = "mobile"\nopt-level = 1', '[profile.mobile-ci]\ninherits = "mobile"\nopt-level = 2'),
            SAMPLE_MANIFEST.replace('perf = { level = "deny", priority = -1 }', 'perf = { level = "warn", priority = -1 }'),
            SAMPLE_MANIFEST.replace('edition = "2024"', 'edition = "2021"'),
        ):
            self.assertNotEqual(
                base,
                MODULE.compute_mobile_lock_hash(
                    SAMPLE_LOCK, changed, SAMPLE_TOOLCHAIN, roots=("mobile",)
                ),
            )

    def test_toolchain_change_changes_hash(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("mobile",)
        )
        bumped = SAMPLE_TOOLCHAIN.replace("1.100.0", "1.101.0")
        self.assertNotEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                SAMPLE_LOCK, SAMPLE_MANIFEST, bumped, roots=("mobile",)
            ),
        )

    def test_missing_root_raises(self):
        with self.assertRaisesRegex(ValueError, "missing root crates"):
            MODULE.compute_mobile_lock_hash(SAMPLE_LOCK, roots=("no-such-crate",))

    def test_repo_head_hash_and_fallback_parser_parity(self):
        lock_text = (REPO / "Cargo.lock").read_text(encoding="utf-8")
        manifest_text = (REPO / "Cargo.toml").read_text(encoding="utf-8")
        toolchain_text = (REPO / "rust-toolchain.toml").read_text(encoding="utf-8")
        default_hash = MODULE.compute_mobile_lock_hash(lock_text, manifest_text, toolchain_text)
        fallback_hash = MODULE.compute_mobile_lock_hash(
            lock_text, manifest_text, toolchain_text, use_fallback=True
        )
        self.assertEqual(default_hash, fallback_hash)
        self.assertRegex(default_hash, r"^[0-9a-f]{64}$")
        packages, names = MODULE.closure_packages(MODULE.parse_toml(lock_text))
        self.assertIn("mobile", names)
        self.assertIn("uniffi-bindgen", names)
        self.assertNotIn("app", names)
        self.assertNotIn("gpui", names)
        self.assertGreater(len(packages), 100)

    def test_mobile_root_crates_cover_workflow_crate_paths(self):
        classify = """import { plan } from './scripts/ci/plan.mjs';
const dirs = JSON.parse(process.argv[1]);
console.log(JSON.stringify(dirs.filter(dir => plan(['crates/' + dir + '/src/lib.rs']).mobile)));"""
        crates = [path.parent.name for path in (REPO / "crates").glob("*/Cargo.toml")]
        dirs = json.loads(subprocess.check_output(["node", "--input-type=module", "-e", classify, json.dumps(crates)], cwd=REPO))
        self.assertEqual(set(dirs), set(MODULE.MOBILE_ROOT_CRATES))
        self.assertGreaterEqual(len(dirs), 10)
        for rel in dirs:
            manifest = REPO / "crates" / rel / "Cargo.toml"
            parsed = MODULE.parse_toml(manifest.read_text(encoding="utf-8"))
            crate_name = parsed["package"]["name"]
            self.assertIn(crate_name, MODULE.MOBILE_ROOT_CRATES, f"{manifest} crate {crate_name} missing from MOBILE_ROOT_CRATES")

    def test_mobile_local_closure_covered_by_all_mobile_workflows_and_build_core(self):
        lock_text = (REPO / "Cargo.lock").read_text(encoding="utf-8")
        packages, _ = MODULE.closure_packages(MODULE.parse_toml(lock_text), roots=("mobile", "uniffi-bindgen"))
        local_crates = sorted(pkg["name"] for pkg in packages if not pkg["source"])
        self.assertIn("flight-recorder", local_crates)
        self.assertIn("mobile-ux", local_crates)
        mobile_core = (REPO / ".github/workflows/_mobile.yml").read_text(encoding="utf-8")
        release = (REPO / ".github/workflows/release-mobile.yml").read_text(encoding="utf-8")
        self.assertIn("scripts/mobile/build-core.sh --force --sim-only --profile mobile-ci", mobile_core)
        self.assertIn("uses: ./.github/actions/android-core", mobile_core)
        self.assertIn("lock_hash: ${{ steps.mobile-lock.outputs.hash }}", mobile_core)
        android_core = (REPO / ".github/actions/android-core/action.yml").read_text(encoding="utf-8")
        build_core = (REPO / "scripts/mobile/build-core.sh").read_text(encoding="utf-8")
        self.assertIn("scripts/ci/mobile-lock-hash.py\" --android-sources", android_core)
        self.assertIn("mobile-ci-v2-${{ inputs.lock_hash }}-${{ steps.sources.outputs.hash }}\n", android_core)
        self.assertNotIn("hashFiles", android_core)
        for prefix, source in (("xcframework-ios", release), ("android-prebuilt", release)):
            key = next(line for line in source.splitlines() if f"key: mobile-core-{prefix}" in line)
            self.assertIn("'crates/**'", key)
        for crate_name in local_crates:
            self.assertIn(crate_name, MODULE.MOBILE_ROOT_CRATES)
            self.assertTrue((REPO / "crates" / crate_name / "Cargo.toml").is_file(), crate_name)
            self.assertIn(f"crates/{crate_name}", build_core)

    def android_repo(self, tmp):
        root = Path(tmp)
        for name in MODULE.ANDROID_CORE_FILES:
            self.write(root, name, name)
        self.write(root, "Cargo.toml", '[workspace]\nmembers = ["crates/*", "vendor/shared"]\n')
        self.write_lock(root, '"shared-dep"')
        for folder, name in (("crates/mobile", "mobile"), ("vendor/shared", "shared-dep"), ("crates/app", "app"), ("crates/test-features", "test-features")):
            self.write(root, f"{folder}/Cargo.toml", f'[package]\nname = "{name}"\n')
            self.write(root, f"{folder}/src/lib.rs", "")
        return root

    def write(self, root, name, text):
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def write_lock(self, root, mobile_deps):
        packages = "".join(
            f'\n[[package]]\nname = "{name}"\nversion = "0.3.0"\ndependencies = [{deps}]\n'
            for name, deps in (("mobile", mobile_deps), ("shared-dep", ""), ("app", '"mobile", "test-features"'), ("test-features", ""))
        )
        self.write(root, "Cargo.lock", f"version = 4\n{packages}")

    def sources_hash(self, root):
        result = MODULE.compute_android_sources_hash(root, roots=("mobile",))
        self.assertEqual(result, MODULE.compute_android_sources_hash(root, roots=("mobile",), use_fallback=True))
        return result

    def test_android_sources_ignore_desktop_crates_and_build_leftovers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = self.android_repo(tmp)
            base = self.sources_hash(root)
            for name in ("crates/app/src/lib.rs", "crates/test-features/Cargo.toml", "crates/app/new.rs", "crates/mobile/target/debug/out.rs", "crates/mobile/src/.DS_Store", "README.md"):
                text = '[package]\nname = "test-features"\nversion = "2"\n' if name.endswith(".toml") else "changed"
                self.write(root, name, text)
                self.assertEqual(self.sources_hash(root), base, name)

    def test_android_sources_change_with_every_mobile_input(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = self.android_repo(tmp)
            seen = {self.sources_hash(root)}
            edits = (*MODULE.ANDROID_CORE_FILES, "crates/mobile/src/lib.rs", "vendor/shared/src/lib.rs", "vendor/shared/data.json", "crates/mobile/src/target.rs")
            for count, name in enumerate(edits, 2):
                self.write(root, name, f"changed {name}")
                seen.add(self.sources_hash(root))
                self.assertEqual(len(seen), count, name)
            (root / "vendor/shared/data.json").rename(root / "vendor/shared/moved.json")
            self.assertNotIn(self.sources_hash(root), seen)

    def test_android_sources_follow_a_new_workspace_dependency_of_mobile(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = self.android_repo(tmp)
            self.write_lock(root, '"shared-dep", "test-features"')
            added = self.sources_hash(root)
            self.write(root, "crates/test-features/src/lib.rs", "changed")
            self.assertNotEqual(self.sources_hash(root), added)
            self.write(root, "Cargo.toml", '[workspace]\nmembers = ["crates/*"]\n')
            with self.assertRaisesRegex(ValueError, "outside the workspace members: shared-dep"):
                self.sources_hash(root)

    def test_android_sources_cover_every_file_mobile_crates_include(self):
        crates = [crate.resolve() for crate in MODULE.closure_crate_dirs(REPO)]
        self.assertEqual({crate.name for crate in crates}, set(MODULE.MOBILE_ROOT_CRATES))
        outside = set()
        for crate in crates:
            for source in crate.rglob("*.rs"):
                for target in re.findall(r'\binclude(?:_str|_bytes)?!\s*\(\s*"([^"]+)"', source.read_text(encoding="utf-8")):
                    path = (source.parent / target).resolve()
                    if not any(path.is_relative_to(other) for other in crates):
                        outside.add(path.relative_to(REPO).as_posix())
        self.assertEqual(outside, {"spec/data/tlds.ts", "spec/data/bangList.json"})
        self.assertLessEqual(outside, set(MODULE.ANDROID_CORE_FILES))

    def test_android_sources_cli(self):
        run = lambda *args: subprocess.run([sys.executable, "-IB", str(SCRIPT), "--android-sources", *args], cwd=REPO, text=True, capture_output=True)
        self.assertEqual(run().stdout.strip(), MODULE.compute_android_sources_hash(REPO))
        self.assertNotEqual(run("--rev", "HEAD").returncode, 0)

    def test_profile_package_wildcard_override_changes_hash(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("mobile",)
        )
        with_wildcard = SAMPLE_MANIFEST + '\n[profile.mobile-ci.package."*"]\nopt-level = 1\n'
        self.assertNotEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                SAMPLE_LOCK, with_wildcard, SAMPLE_TOOLCHAIN, roots=("mobile",)
            ),
        )

    def test_cli_works_on_files_and_git_rev(self):
        file_out = subprocess.check_output(
            [sys.executable, "-IB", str(SCRIPT)], cwd=REPO, text=True
        ).strip()
        rev_out = subprocess.check_output(
            [sys.executable, "-IB", str(SCRIPT), "--rev", "HEAD"], cwd=REPO, text=True
        ).strip()
        self.assertEqual(file_out, rev_out)
        with tempfile.TemporaryDirectory() as tmp:
            lock_path = Path(tmp) / "Cargo.lock"
            lock_path.write_text(SAMPLE_LOCK, encoding="utf-8")
            cli_out = subprocess.check_output(
                [
                    sys.executable,
                    "-IB",
                    str(SCRIPT),
                    "--lock",
                    str(lock_path),
                    "--manifest",
                    "",
                    "--toolchain",
                    "",
                    "--roots",
                    "mobile",
                ],
                text=True,
            ).strip()
            expected = MODULE.compute_mobile_lock_hash(SAMPLE_LOCK, roots=("mobile",))
            self.assertEqual(cli_out, expected)


if __name__ == "__main__":
    unittest.main()
