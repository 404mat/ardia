import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
try:
    import tomllib
except ImportError:
    tomllib = None
import xml.etree.ElementTree as ET

REPO = Path(__file__).resolve().parents[2]
SUMMARY = re.compile(
    r"^test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; "
    r"(\d+) measured; (\d+) filtered out;",
    re.MULTILINE,
)
MACOS_CFG_ATTR = re.compile(r'#(!?)\[cfg\((?!not\()[^\]]*target_os\s*=\s*"macos"[^\]]*\)\]')
MOD_DECL = re.compile(
    r'#\[cfg\((?!not\()[^\]]*target_os\s*=\s*"macos"[^\]]*\)\]\s*'
    r'(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z0-9_]+)\s*([;{])'
)
PATH_MOD_DECL = re.compile(
    r'#\[path\s*=\s*"([^"]+)"\]\s*'
    r'(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z0-9_]+)\s*;'
)
TEST_FN = re.compile(
    r'((?:#\[[^\]]*\]\s*)+)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z0-9_]+)\s*\('
)
TEST_ATTR = re.compile(r'#\[(?:gpui::)?test\b')
MACOS_HARNESSES = {
    "ardia-app": (
        "applescript_main_thread",
        "hosted_input",
        "native_windows",
        "plugin_offline_page",
        "plugin_page_files",
        "quit_question_attached",
        "webkit_native",
        "webkit_tab_stores",
    ),
    "ardia-engine": (
        "appkit_main_thread",
        "framework_load",
    ),
    "ardia-ui": ("scale", "shots"),
}
NON_MACOS_HARNESSES = {
    "ardia-app": frozenset({"refusal_dialog_attached"}),
    "ardia-app-host": frozenset({"fake_engine"}),
}


def expected_macos_harnesses(packages, *, run_visual=False, run_attached=False, root=REPO):
    harnesses = []
    for package in packages:
        known = set(MACOS_HARNESSES.get(package, ())) | set(NON_MACOS_HARNESSES.get(package, ()))
        actual = manifest_custom_harnesses(package, root=root)
        unknown = sorted(actual - known)
        if unknown:
            raise ValueError(f"{package} has unclassified harness=false test(s): {unknown}")
        missing = sorted(set(MACOS_HARNESSES.get(package, ())) - actual)
        if missing:
            raise ValueError(f"{package} is missing declared macOS harness(es): {missing}")
    if "ardia-app" in packages:
        harnesses += [("ardia-app", name) for name in MACOS_HARNESSES["ardia-app"]]
    if "ardia-engine" in packages:
        harnesses += [("ardia-engine", name) for name in MACOS_HARNESSES["ardia-engine"]]
    if run_visual and "ardia-ui" in packages:
        harnesses += [("ardia-ui", name) for name in MACOS_HARNESSES["ardia-ui"]]
    if run_attached:
        harnesses.append(("gpui_platform", "attached_macos"))
    return harnesses


def invoke(command):
    print("+", *(str(part) for part in command[:12]), flush=True)
    subprocess.run(command, check=True, timeout=2400)


def capture(command, show=False):
    result = subprocess.run(command, text=True, stdout=subprocess.PIPE, timeout=2400)
    if show or result.returncode:
        print(result.stdout, end="", flush=True)
    result.check_returncode()
    return result.stdout


def package_flags(packages):
    flags = [arg for package in packages for arg in ("-p", package)]
    for package in packages:
        if package in {"ardia-state", "ardia-theme"}:
            flags += ["--features", f"{package}/test-hooks"]
    return flags


TOML_HELPER = (
    "import json, sys, tomllib; "
    "json.dump(tomllib.loads(sys.stdin.read()).get('test', []), sys.stdout, default=str)"
)
TOML_CMD = None


def resolve_tomllib_cmd():
    global TOML_CMD
    if TOML_CMD is not None:
        return TOML_CMD
    seen = set()
    candidates = []
    for name in (
        sys.executable,
        "python3",
        "python3.14",
        "python3.13",
        "python3.12",
        "python3.11",
        "/opt/homebrew/bin/python3",
        "/usr/local/bin/python3",
    ):
        exe = name if name and os.path.sep in name and os.access(name, os.X_OK) else shutil.which(name)
        if exe and exe not in seen:
            seen.add(exe)
            candidates.append([exe, "-I", "-c", TOML_HELPER])
    if uv := shutil.which("uv"):
        candidates.append([
            uv, "run", "--no-project", "--offline", "--python", ">=3.11",
            "python", "-I", "-c", TOML_HELPER,
        ])
    for cmd in candidates:
        try:
            probe = subprocess.run(cmd, input="", text=True, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        except OSError:
            continue
        if probe.returncode == 0:
            TOML_CMD = cmd
            return cmd
    raise ValueError("parsing Cargo.toml requires Python 3.11+ (tomllib)")


def parse_toml_test_entries(text):
    if tomllib is not None:
        return tomllib.loads(text).get("test", [])
    result = subprocess.run(
        resolve_tomllib_cmd(), input=text, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    if result.returncode != 0:
        raise ValueError(f"failed to parse Cargo.toml via tomllib: {result.stderr.strip()}")
    return json.loads(result.stdout)


def manifest_custom_harnesses(package, root=REPO):
    manifest = root / "crates" / package / "Cargo.toml"
    if not manifest.exists():
        return set()
    return {
        entry["name"]
        for entry in parse_toml_test_entries(manifest.read_text(encoding="utf-8"))
        if entry.get("harness") is False and "name" in entry
    }


def integration_targets(package, *, custom=True):
    manifest = REPO / "crates" / package / "Cargo.toml"
    metadata = json.loads(capture([
        "cargo", "metadata", "--locked", "--no-deps", "--format-version", "1",
        "--manifest-path", str(manifest),
    ]))
    targets = {
        target["name"]
        for item in metadata["packages"] if item["name"] == package
        for target in item["targets"] if "test" in target["kind"] and target["test"]
    }
    if not custom:
        targets -= manifest_custom_harnesses(package)
    return sorted(targets)


def test_flags(targets):
    return [flag for target in targets for flag in ("--test", target)]


INLINE_MOD_DECL = re.compile(r'\b(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z0-9_]+)\s*\{')


def skip_rust_non_code(text, idx):
    length = len(text)
    if text.startswith("//", idx):
        nl = text.find("\n", idx + 2)
        return length if nl == -1 else nl + 1
    if text.startswith("/*", idx):
        idx += 2
        nest = 1
        while idx < length and nest > 0:
            if text.startswith("/*", idx):
                nest += 1
                idx += 2
            elif text.startswith("*/", idx):
                nest -= 1
                idx += 2
            else:
                idx += 1
        return idx
    if text[idx] in {"r", "b"}:
        pos = idx + 1
        if text[idx] == "b" and pos < length and text[pos] == "r":
            pos += 1
        if text[idx] == "r" or pos > idx + 1:
            hashes = 0
            while pos < length and text[pos] == "#":
                hashes += 1
                pos += 1
            if pos < length and text[pos] == '"':
                closing = '"' + ("#" * hashes)
                end = text.find(closing, pos + 1)
                return length if end == -1 else end + len(closing)
        elif pos < length and text[pos] == '"':
            idx = pos
    if text[idx] == '"':
        idx += 1
        while idx < length:
            if text[idx] == "\\":
                idx += 2
            elif text[idx] == '"':
                return idx + 1
            else:
                idx += 1
        return length
    if text[idx] == "'" and idx + 1 < length:
        if text[idx + 1] == "\\":
            end = text.find("'", idx + 2)
            if end != -1 and end - idx <= 12:
                return end + 1
        elif idx + 2 < length and text[idx + 2] == "'" and text[idx + 1] != "'":
            return idx + 3
    return None


def brace_end(text, open_pos):
    depth = 0
    idx = open_pos
    length = len(text)
    while idx < length:
        skipped = skip_rust_non_code(text, idx)
        if skipped is not None:
            idx = skipped
            continue
        ch = text[idx]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return idx + 1
        idx += 1
    return length


def brace_body(text, open_pos):
    return text[open_pos:brace_end(text, open_pos)]


def inline_mod_spans(text):
    spans = []
    for match in INLINE_MOD_DECL.finditer(text):
        open_pos = match.end() - 1
        spans.append((open_pos, brace_end(text, open_pos), match.group(1)))
    return spans


def enclosing_mod_prefix(base_mod, spans, pos):
    parts = [base_mod] if base_mod else []
    for start, end, name in spans:
        if start < pos < end:
            parts.append(name)
    return "::".join(parts)


def module_prefix_for(root, filepath):
    rel = filepath.relative_to(root).with_suffix("")
    parts = list(rel.parts)
    if parts and parts[-1] in {"mod", "lib", "main"}:
        parts = parts[:-1]
    return "::".join(parts)


def resolve_mod_prefixes(root, files):
    prefixes = {filepath.resolve(): module_prefix_for(root, filepath) for filepath in files}
    edges = []
    for filepath in files:
        text = filepath.read_text(encoding="utf-8")
        if "#[path" not in text:
            continue
        owner = filepath.resolve()
        for match in PATH_MOD_DECL.finditer(text):
            rel, name = match.group(1), match.group(2)
            candidate = (filepath.parent / rel).resolve()
            if not candidate.exists():
                alt = (filepath.parent / filepath.stem / rel).resolve()
                if alt.exists():
                    candidate = alt
            if candidate in prefixes:
                edges.append((owner, candidate, name))
    for _ in range(len(edges) + 1):
        changed = False
        for owner, target, name in edges:
            parent = prefixes[owner]
            mapped = f"{parent}::{name}" if parent else name
            if prefixes[target] != mapped:
                prefixes[target] = mapped
                changed = True
        if not changed:
            break
    return prefixes


def scan_macos_source_tree(root):
    prefixes = set()
    direct_tests = set()
    if not root.exists():
        return prefixes, direct_tests
    files = sorted(root.rglob("*.rs"))
    mod_prefixes = resolve_mod_prefixes(root, files)
    for filepath in files:
        text = filepath.read_text(encoding="utf-8")
        if 'target_os = "macos"' not in text:
            continue
        base_mod = mod_prefixes[filepath.resolve()]
        spans = inline_mod_spans(text)
        for match in MACOS_CFG_ATTR.finditer(text):
            if match.group(1) == "!":
                prefixes.add(f"{base_mod}::" if base_mod else "")
                break
        for match in MOD_DECL.finditer(text):
            name = match.group(1)
            owner = enclosing_mod_prefix(base_mod, spans, match.start())
            sub = f"{owner}::{name}::" if owner else f"{name}::"
            prefixes.add(sub)
        if 'cfg!(target_os = "macos")' in text and "macro_rules!" in text:
            prefixes.add(f"{base_mod}::" if base_mod else "")
        for match in TEST_FN.finditer(text):
            attrs, fn_name = match.group(1), match.group(2)
            if not TEST_ATTR.search(attrs):
                continue
            owner = enclosing_mod_prefix(base_mod, spans, match.start())
            if MACOS_CFG_ATTR.search(attrs):
                direct_tests.add((owner, fn_name))
                continue
            open_pos = text.find("{", match.end())
            if open_pos != -1 and 'target_os = "macos"' in brace_body(text, open_pos):
                direct_tests.add((owner, fn_name))
    return prefixes, direct_tests


def discover_macos_selectors(package, root=REPO):
    crate_dir = root / "crates" / package
    src_prefixes, src_tests = scan_macos_source_tree(crate_dir / "src")
    targets = {package.replace("-", "_"): (src_prefixes, src_tests)}
    tests_dir = crate_dir / "tests"
    if tests_dir.exists():
        for entry in sorted(tests_dir.iterdir()):
            if entry.is_dir() and (entry / "main.rs").exists():
                targets[entry.name] = scan_macos_source_tree(entry)
            elif entry.is_file() and entry.suffix == ".rs":
                text = entry.read_text(encoding="utf-8")
                if 'target_os = "macos"' in text:
                    targets[entry.stem] = ({""}, set())
    return targets


def is_macos_selected(target_selectors, target, test_name):
    if target not in target_selectors:
        return False
    prefixes, direct_tests = target_selectors[target]
    if "" in prefixes:
        return True
    if any(test_name.startswith(prefix) for prefix in prefixes):
        return True
    leaf = test_name.rsplit("::", 1)[-1]
    for base_mod, fn_name in direct_tests:
        if leaf != fn_name:
            continue
        if not base_mod or test_name == fn_name or test_name.startswith(base_mod + "::"):
            return True
    return False


def list_nextest(flags):
    data = json.loads(capture(["cargo", "nextest", "list", *flags, "--message-format", "json"]))
    expected, ignored, identities = set(), set(), {}
    for binary_id, suite in data["rust-suites"].items():
        package, target = suite["package-name"], suite["binary-name"]
        for test, details in suite["testcases"].items():
            name = f"{package}/{target}/{test}"
            identities[binary_id, test] = name
            if details["ignored"]:
                ignored.add(name)
            else:
                expected.add(name)
    return data, expected, ignored, identities


def nextest_config(junit, *, serial_bundle_script=False):
    parts = [f"[profile.ci.junit]\npath = {json.dumps(str(junit))}\n"]
    if serial_bundle_script:
        parts.append(
            "[test-groups.serial-bundle-script]\n"
            "max-threads = 1\n\n"
            "[[profile.ci.overrides]]\n"
            'filter = "test(bundle_script::)"\n'
            'test-group = "serial-bundle-script"\n'
        )
    return "\n".join(parts)


def run_nextest(flags, identities, scratch, expr=None, *, serial_bundle_script=False):
    junit = scratch / "junit.xml"
    config = scratch / "nextest.toml"
    config.write_text(nextest_config(junit, serial_bundle_script=serial_bundle_script))
    command = [
        "cargo", "nextest", "run", *flags,
        "--config-file", str(config),
        "--profile", "ci",
        "--no-fail-fast",
        "--status-level", "fail",
        "--no-tests", "fail",
    ]
    if expr:
        command += ["-E", expr]
    invoke(command)
    return {
        identities[case.attrib["classname"], case.attrib["name"]]
        for case in ET.parse(junit).iter("testcase")
        if case.find("failure") is None and case.find("error") is None and case.find("skipped") is None
    }


def check_translate_shim(packages):
    if "ardia-app" not in packages:
        return
    compiled = capture([
        "cargo", "test", "--locked", "-p", "ardia-app", "--lib",
        "--no-run", "--message-format=json-render-diagnostics",
    ])
    builds = [
        message for message in map(json.loads, compiled.splitlines())
        if message["reason"] == "build-script-executed"
        and ("/ardia-app#" in message["package_id"] or "#ardia-app@" in message["package_id"])
    ]
    if not builds or any("translate_shim" not in build["cfgs"] for build in builds):
        raise ValueError("ardia-app must build and link the translation shim on macOS")


def report(expected=(), ignored=(), passed=(), doctests=0, ignored_doctests=0):
    return {
        "expected": sorted(expected),
        "ignored": sorted(ignored),
        "passed": sorted(passed),
        "doctests": doctests,
        "ignored_doctests": ignored_doctests,
    }


def run_linux(packages, output):
    flags = ["--locked", *package_flags(packages), "--lib", "--bins"]
    targets = sorted({name for pkg in packages for name in integration_targets(pkg, custom=False)})
    flags += test_flags(targets)
    _, expected, ignored, identities = list_nextest(flags)
    with tempfile.TemporaryDirectory(prefix="gpui-linux-") as tmp:
        passed = run_nextest(flags, identities, Path(tmp))
    if passed != expected:
        raise ValueError(f"linux: missing {sorted(expected - passed)}, unexpected {sorted(passed - expected)}")
    doc_log = capture(["cargo", "test", "--locked", "--no-fail-fast", *package_flags(packages), "--doc"], show=True)
    doc_results = [tuple(map(int, match)) for match in SUMMARY.findall(doc_log)]
    doctests = sum(row[0] for row in doc_results)
    ignored_doctests = sum(row[2] for row in doc_results)
    result = report(expected, ignored, passed, doctests, ignored_doctests)
    print(
        f"==> linux: {len(result['passed'])} passed, {len(result['ignored'])} ignored, "
        f"{doctests} doctests",
        flush=True,
    )
    output.write_text(json.dumps(result, indent=2) + "\n")


def run_macos(packages, output, *, all_tests=False, run_visual=False, run_attached=False):
    check_translate_shim(packages)
    flags = ["--locked", *package_flags(packages), "--lib", "--bins"]
    targets = sorted({name for pkg in packages for name in integration_targets(pkg, custom=False)})
    flags += test_flags(targets)
    data, expected, ignored, identities = list_nextest(flags)
    nextest_expected = set(expected)

    selectors = {pkg: discover_macos_selectors(pkg) for pkg in packages}
    selected = set()
    by_binary = {}
    for binary_id, suite in data["rust-suites"].items():
        package, target = suite["package-name"], suite["binary-name"]
        for test, details in suite["testcases"].items():
            if details["ignored"]:
                continue
            name = f"{package}/{target}/{test}"
            if all_tests or is_macos_selected(selectors.get(package, {}), target, test):
                selected.add(name)
                by_binary.setdefault(binary_id, []).append(test)

    harnesses = expected_macos_harnesses(packages, run_visual=run_visual, run_attached=run_attached)
    for package, target in harnesses:
        expected.add(f"{package}/{target}/@harness")

    passed = set()
    with tempfile.TemporaryDirectory(prefix="gpui-macos-") as tmp:
        if selected:
            expr = None
            if not all_tests and selected != nextest_expected:
                parts = [
                    f"(binary_id(={bid}) & (" + " | ".join(f"test(={t})" for t in tests) + "))"
                    for bid, tests in by_binary.items()
                ]
                expr = " | ".join(parts)
            passed = run_nextest(flags, identities, Path(tmp), expr=expr, serial_bundle_script=True)
            if passed != selected:
                raise ValueError(f"macos: missing {sorted(selected - passed)}, unexpected {sorted(passed - selected)}")

    for package, target in harnesses:
        invoke(["cargo", "test", "--locked", "-p", package, "--test", target])
        passed.add(f"{package}/{target}/@harness")

    result = report(expected, ignored, passed)
    print(
        f"==> macos: {len(result['passed'])} passed (inventory {len(result['expected'])}, "
        f"{len(result['ignored'])} ignored)",
        flush=True,
    )
    output.write_text(json.dumps(result, indent=2) + "\n")


def verify(macos_path, linux_path=None):
    macos = json.loads(macos_path.read_text())
    linux = json.loads(linux_path.read_text()) if linux_path is not None else None

    macos_expected = set(macos["expected"])
    macos_passed = set(macos["passed"])
    linux_expected = set(linux["expected"]) if linux else set()
    linux_passed = set(linux["passed"]) if linux else set()

    if linux and linux_expected != linux_passed:
        raise ValueError(f"linux missed {sorted(linux_expected - linux_passed)}")

    covered = macos_passed | linux_passed
    missing = macos_expected - covered
    if missing:
        raise ValueError(
            f"macOS inventory has {len(missing)} uncovered test(s) not run on Linux or macOS: "
            f"{sorted(missing)[:15]}"
        )

    offloaded = len(macos_expected & linux_passed)
    macos_only = len(macos_expected - linux_passed)
    doctests = linux["doctests"] if linux else macos["doctests"]
    print(f"Linux passed: {len(linux_passed)} libtests, {doctests} doctests")
    print(f"macOS passed: {len(macos_passed)} tests/harnesses (inventory: {len(macos_expected)})")
    print(
        f"Coverage: {len(covered)}/{len(macos_expected | linux_expected)} passed "
        f"(offloaded to Linux: {offloaded}/{len(macos_expected)}, macOS-only: {macos_only})"
    )


def main():
    parser = argparse.ArgumentParser()
    subparsers = parser.add_subparsers(dest="command", required=True)

    linux_cmd = subparsers.add_parser("linux")
    linux_cmd.add_argument("report", type=Path)
    linux_cmd.add_argument("--crates", required=True)

    macos_cmd = subparsers.add_parser("macos")
    macos_cmd.add_argument("report", type=Path)
    macos_cmd.add_argument("--crates", required=True)
    macos_cmd.add_argument("--all-tests", action="store_true")
    macos_cmd.add_argument("--visual", action="store_true")
    macos_cmd.add_argument("--attached", action="store_true")

    verify_cmd = subparsers.add_parser("verify")
    verify_cmd.add_argument("--macos", type=Path, required=True)
    verify_cmd.add_argument("--linux", type=Path)

    args = parser.parse_args()
    os.chdir(REPO)
    if args.command == "linux":
        run_linux([c for c in args.crates.split(",") if c], args.report.resolve())
    elif args.command == "macos":
        run_macos(
            [c for c in args.crates.split(",") if c],
            args.report.resolve(),
            all_tests=args.all_tests,
            run_visual=args.visual,
            run_attached=args.attached,
        )
    else:
        verify(args.macos.resolve(), args.linux.resolve() if args.linux else None)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        sys.exit(f"GPUI tests: {error}")
