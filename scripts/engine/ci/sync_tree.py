#!/usr/bin/env python3
"""Brings a built Chromium tree (macOS or Linux) to this checkout's series without touching any path whose type, mode,
symlink target and bytes already match, so siso rebuilds only what the change touched.

  sync_tree.py --src <chromium src> --base <series base> --platform mac|linux [--cpu arm64|x64]

1. Refuses a series with a patch series.py can't inventory (one that deletes, renames, copies or only changes a mode:
   series.py reads only +++ lines, so capture-base and check can't cover it either).
2. Captures newly touched files from the seeded tree when the base lacks them, then materializes the whole series
   into a scratch dir (series.py materialize --until <last step>).
3. Reconciles the tree over the union of what the series touches now, what it touched last time (the ledger,
   .ardia-ci-touched.json beside src) and what sits under the layers' directories: writes a path only when it differs,
   removes what the series no longer makes there, and puts a path the series stopped touching back to the base (or
   chromium's git HEAD), or removes it when neither has it.
4. Runs series.py check (the tree must equal the series from the base, byte for byte), then writes the ledger.
"""

import argparse
import filecmp
import json
import os
import pathlib
import re
import shutil
import stat
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
SERIES = REPO / "engine" / "patches" / "series.py"
UNSUPPORTED = re.compile(r"^(?:\+\+\+ /dev/null(?:\s|$)|(?:rename|copy) (?:from|to) |(?:old|new) mode )", re.M)

sys.path.insert(0, str(HERE))
import series_inventory  # noqa: E402


def files_under(root, rel_dirs):
    found = set()
    for rel in rel_dirs:
        top = pathlib.Path(root, rel)
        if not top.is_dir() or top.is_symlink():
            continue
        for dirpath, dirnames, names in os.walk(top):
            for name in names + [d for d in dirnames if os.path.islink(os.path.join(dirpath, d))]:
                found.add(str(pathlib.Path(dirpath, name).relative_to(root)))
    return found


def same(a, b):
    if not os.path.lexists(a) or not os.path.lexists(b):
        return os.path.lexists(a) == os.path.lexists(b)
    sa, sb = os.lstat(a), os.lstat(b)
    if stat.S_IFMT(sa.st_mode) != stat.S_IFMT(sb.st_mode):
        return False
    if stat.S_ISLNK(sa.st_mode):
        return os.readlink(a) == os.readlink(b)
    if not stat.S_ISREG(sa.st_mode):
        return False
    return (sa.st_mode & 0o7777) == (sb.st_mode & 0o7777) and sa.st_size == sb.st_size and filecmp.cmp(a, b, shallow=False)


def place(source, target):
    target = pathlib.Path(target)
    if target.is_dir() and not target.is_symlink():
        sys.exit(f"sync: {target} is a directory where the series puts a file; reseed the tree")
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_name(f".{target.name}.ci-sync")
    if os.path.lexists(tmp):
        os.unlink(tmp)
    if os.path.islink(source):
        os.symlink(os.readlink(source), tmp)
    else:
        shutil.copyfile(source, tmp)
        os.chmod(tmp, os.stat(source).st_mode & 0o7777)
    os.replace(tmp, target)


def remove(target):
    if os.path.lexists(target):
        if os.path.isdir(target) and not os.path.islink(target):
            sys.exit(f"sync: {target} is a directory where the series expects none; reseed the tree")
        os.unlink(target)


def capture_new_bases(tree, base, inventory, previous):
    earlier = set(previous["paths"]) if previous else set()
    layer_dirs = tuple(f"{rel}/" for rel in inventory["dirs"])
    for rel in sorted(set(inventory["files"]) - set(inventory["created"]) - earlier):
        seeded, original = tree / rel, base / rel
        if not rel.startswith(layer_dirs) and os.path.lexists(seeded) and not os.path.lexists(original):
            place(seeded, original)


def reconcile(tree, want, inventory, previous, original_of):
    desired = set(inventory["files"]) | files_under(want, inventory["dirs"])
    owned_now = files_under(tree, inventory["dirs"])
    earlier = set(previous["paths"]) if previous else set()
    changed, removed, restored = [], [], []
    for rel in sorted(desired | owned_now | earlier):
        target, wanted = pathlib.Path(tree, rel), pathlib.Path(want, rel)
        if rel in desired or rel in owned_now:
            if rel in desired and os.path.lexists(wanted):
                if not same(wanted, target):
                    place(wanted, target)
                    changed.append(rel)
            elif os.path.lexists(target):
                remove(target)
                removed.append(rel)
            continue
        original = original_of(rel)
        if original is None:
            if os.path.lexists(target):
                remove(target)
                removed.append(rel)
        elif not same(original, target):
            place(original, target)
            restored.append(rel)
    return {"paths": sorted(desired), "changed": changed, "removed": removed, "restored": restored}


def run_series(env, *args):
    p = subprocess.run([sys.executable, "-B", str(SERIES), *args], env=env, capture_output=True, text=True)
    if p.returncode:
        sys.exit(f"series.py {' '.join(args)} failed:\n{p.stdout}{p.stderr}")
    return p.stdout


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--src", required=True)
    p.add_argument("--base", required=True)
    p.add_argument("--platform", choices=["mac", "linux"], required=True)
    p.add_argument("--cpu", choices=["arm64", "x64"])
    a = p.parse_args()
    src, base = pathlib.Path(a.src).resolve(), pathlib.Path(a.base).resolve()
    if not base.is_dir():
        sys.exit(f"sync: no series base at {base}")
    ledger = src.parent / ".ardia-ci-touched.json"
    env = dict(os.environ, CHROMIUM_SRC=str(src), AC_SERIES_BASE=str(base), AC_TARGET_OS=a.platform,
               AC_CHROMIUM_BUILD=str(src.parents[2]))
    platform_args = ["--platform", a.platform] + (["--cpu", a.cpu] if a.cpu else [])
    inventory = series_inventory.inventory(a.platform, a.cpu)
    for patch in inventory["patches"]:
        text = (REPO / "engine" / "patches" / patch).read_text(encoding="utf-8", errors="surrogateescape")
        if UNSUPPORTED.search(text):
            sys.exit(f"sync: {patch} deletes, renames, copies or changes a mode, which series.py can't inventory")
    previous = json.loads(ledger.read_text()) if ledger.exists() else None
    capture_new_bases(src, base, inventory, previous)
    with tempfile.TemporaryDirectory(prefix="ci-sync-") as tmp:
        scratch = pathlib.Path(tmp)
        want = scratch / "want"

        def original_of(rel):
            from_base = base / rel
            if os.path.lexists(from_base):
                return from_base
            shown = subprocess.run(["git", "-C", str(src), "show", f"HEAD:{rel}"], capture_output=True)
            if shown.returncode:
                return None
            out = scratch / "git-head" / rel
            out.parent.mkdir(parents=True, exist_ok=True)
            out.write_bytes(shown.stdout)
            listed = subprocess.run(["git", "-C", str(src), "ls-tree", "HEAD", "--", rel], capture_output=True, text=True).stdout.split()
            os.chmod(out, 0o755 if listed and listed[0] == "100755" else 0o644)
            return out

        run_series(env, "materialize", "--until", inventory["last"], str(want), *platform_args)
        result = reconcile(src, want, inventory, previous, original_of)
    run_series(env, "check", *platform_args)
    tmp_ledger = ledger.with_name(ledger.name + ".tmp")
    tmp_ledger.write_text(json.dumps({"paths": result["paths"]}) + "\n")
    os.replace(tmp_ledger, ledger)
    print(f"sync: {len(result['changed'])} written, {len(result['restored'])} put back to the base, "
          f"{len(result['removed'])} removed")
    for kind in ("changed", "restored", "removed"):
        for rel in result[kind][:100]:
            print(f"  {kind} {rel}")


if __name__ == "__main__":
    main()
