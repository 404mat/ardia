#!/usr/bin/env python3
"""Brings a built Chromium tree (macOS or Linux) to this checkout's series without touching any path whose type, mode,
symlink target and bytes already match, so siso rebuilds only what the change touched.

  sync_tree.py --src <chromium src> --base <series base> --platform mac|linux [--cpu arm64|x64]

1. Refuses a series with a patch series.py can't inventory (one that deletes, renames, copies or only changes a mode:
   series.py reads only +++ lines, so capture-base and check can't cover it either), and, before it writes anything,
   a tree or base where a directory it would write in is a symlink out of it or reaches the real ~/chromium-build
   without the chromium lock (pathguard.py), so a write never lands in a linked checkout; --preflight stops there,
   for Step 4 to run before capture-base writes the base. The ledger is written through a new temporary file.
2. Adds to the base each file the series now changes that the base lacks and the series never touched on this tree
   (not in the ledger; a seed captures every file its series touched), copied from the tree, where it is still as step
   3 left it. A warm tree's base was captured for the series it was seeded with, so a newer patch's file would
   otherwise come from chromium's git HEAD, which lacks step 3's patches and substitutions.
3. Materializes the whole series from the base into a scratch dir (series.py materialize --until <last step>): every
   touched file, and every file under the layers' own directories, as the series leaves them.
4. Reconciles the tree over the union of what the series touches now, what it touched last time (the ledger,
   .ardia-ci-touched.json beside src) and what sits under the layers' directories: writes a path only when it differs,
   removes what the series no longer makes there, and puts a path the series stopped touching back to the base (or
   chromium's git HEAD), or removes it when neither has it; a path under an Ardia-only root (series.py ardia_roots,
   from the layers' paths and the roots the ledger remembers) is never put back and is dropped from the base, since it
   has no Chromium original. Removals and empty layer directories go before any write, and a path that became a
   directory is never unlinked, so a layer subdirectory can become a file and a file a subdirectory, a retry after
   either stopped half way included, and nothing is left for check to trip on.
5. Runs series.py check (the tree must equal the series from the base, byte for byte), then writes the ledger.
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
sys.path.insert(0, str(REPO / "engine" / "patches" / "build"))
import pathguard  # noqa: E402
import series_inventory  # noqa: E402
from target_config import configuration  # noqa: E402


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


def written_dirs(inventory, previous):
    dirs = set(inventory["dirs"])
    for rel in set(inventory["files"]) | set(previous["paths"] if previous else ()):
        parent = os.path.dirname(rel)
        if parent:
            dirs.add(parent)
    return sorted(dirs)


def is_canonical_rel_path(path):
    if not isinstance(path, str) or not path or "\0" in path or "\\" in path:
        return False
    return all(part not in ("", ".", "..") for part in path.split("/"))


def validate_rel_paths(paths, label):
    if not isinstance(paths, (list, tuple, set)):
        sys.exit(f"sync: {label} must be a list of relative paths")
    validated = []
    for path in paths:
        if not is_canonical_rel_path(path):
            sys.exit(f"sync: invalid path in {label}: {path!r}")
        validated.append(path)
    return validated


def symlink_component(root, rel):
    current = os.path.realpath(root)
    for part in rel.split("/"):
        current = os.path.join(current, part)
        if os.path.islink(current):
            return current
        if not os.path.lexists(current):
            return None
    return None


def require_safe_roots(root, roots, label="roots"):
    validated = validate_rel_paths(list(roots), label)
    if not validated:
        return []
    pathguard.require_tree_writable(str(root), validated, "sync_tree.py")
    for rel in validated:
        link = symlink_component(root, rel)
        if link is not None:
            sys.exit(f"sync: {root} root {rel!r} has symlink component {link}")
    return validated


def load_ledger(ledger):
    if not ledger.exists():
        return None, [], []
    try:
        previous = json.loads(ledger.read_text())
    except (ValueError, OSError) as error:
        sys.exit(f"sync: {ledger}: invalid ledger: {error}")
    if not isinstance(previous, dict) or "paths" not in previous:
        sys.exit(f"sync: {ledger}: ledger must be a JSON object with paths")
    validate_rel_paths(previous["paths"], f"{ledger} paths")
    roots = validate_rel_paths(previous["roots"], f"{ledger} roots") if "roots" in previous else []
    layer_paths = validate_rel_paths(previous["layer_paths"], f"{ledger} layer_paths") if "layer_paths" in previous else []
    return previous, roots, layer_paths


def roots_overlap(a, b):
    a_real, b_real = os.path.realpath(a), os.path.realpath(b)
    if a_real == b_real or a_real.startswith(b_real + os.sep) or b_real.startswith(a_real + os.sep):
        return True
    return pathguard.overlaps(str(a), str(b)) or pathguard.overlaps(str(b), str(a))


def guard_writes(tree, base, inventory, previous, extra_roots=(), extra_layer_paths=()):
    if roots_overlap(tree, base):
        sys.exit(f"sync: {base} overlaps {tree}: use a separate base directory")
    all_roots = sorted(set(inventory.get("roots", [])) | set(extra_roots))
    retired_files = sorted(inventory.get("retired_layer_paths", []))
    retired_parents = sorted(inventory.get("retired_parents", []))
    layer_files = sorted(inventory.get("layer_files", []))
    extra_parents = sorted({
        os.path.dirname(rel)
        for rel in set(retired_files) | set(extra_layer_paths) | set(layer_files)
        if os.path.dirname(rel)
    })
    tree_roots = sorted(set(inventory["dirs"]) | set(all_roots) | set(retired_parents))
    base_roots = sorted(set(all_roots) | set(retired_parents))
    pathguard.require_tree_writable(
        str(tree),
        written_dirs(inventory, previous) + tree_roots + extra_parents + retired_files,
        "sync_tree.py",
    )
    pathguard.require_tree_writable(
        str(base),
        written_dirs({"files": inventory["files"] + retired_files + layer_files, "dirs": base_roots + extra_parents}, None),
        "sync_tree.py",
    )
    require_safe_roots(tree, sorted(set(tree_roots) | set(extra_parents)), "roots")
    require_safe_roots(base, sorted(set(base_roots) | set(extra_parents)), "roots")


def prune_empty_dirs(tree, want, owned):
    validated = require_safe_roots(tree, owned, "owned dirs")
    pruned = []
    for rel_root in validated:
        top = pathlib.Path(tree, rel_root)
        if not real_dir(top):
            continue
        for dirpath, _, _ in sorted(os.walk(top), key=lambda entry: entry[0].count(os.sep), reverse=True):
            rel = str(pathlib.Path(dirpath).relative_to(tree))
            if os.listdir(dirpath) or real_dir(pathlib.Path(want, rel)):
                continue
            os.rmdir(dirpath)
            pruned.append(rel + "/")
    return pruned


def prune_empty_parents(root_dir, files, prunable_parents, want=None):
    allowed = set(require_safe_roots(root_dir, prunable_parents, "retired parents"))
    if not allowed:
        return []
    parents = []
    for rel in validate_rel_paths(list(files), "retired layer paths"):
        parts = rel.split("/")[:-1]
        for n in range(len(parts), 0, -1):
            parent = "/".join(parts[:n])
            if parent in allowed:
                parents.append(parent)
    pruned = []
    for parent in sorted(set(parents), key=lambda p: (p.count("/"), p), reverse=True):
        full = pathlib.Path(root_dir, parent)
        if not real_dir(full):
            continue
        if os.listdir(full) or (want is not None and real_dir(pathlib.Path(want, parent))):
            continue
        os.rmdir(full)
        pruned.append(parent + "/")
    return pruned


def real_dir(path):
    return os.path.isdir(path) and not os.path.islink(path)


def drop_from_base(base, roots, retired_files=(), prunable_parents=(), layer_files=()):
    validated = require_safe_roots(base, roots, "roots")
    validated_files = validate_rel_paths(sorted(set(retired_files) | set(layer_files)), "retired layer paths")
    file_parents = sorted({os.path.dirname(rel) for rel in validated_files if os.path.dirname(rel)})
    if validated_files:
        pathguard.require_tree_writable(str(base), validated_files + file_parents, "sync_tree.py")
        require_safe_roots(base, file_parents, "retired parents")
    dropped = []
    for root in validated:
        top = pathlib.Path(base, root)
        if not real_dir(top):
            if os.path.lexists(top):
                os.unlink(top)
                dropped.append(root)
            continue
        for dirpath, dirnames, names in os.walk(top):
            for name in names + [d for d in dirnames if os.path.islink(os.path.join(dirpath, d))]:
                os.unlink(os.path.join(dirpath, name))
                dropped.append(str(pathlib.Path(dirpath, name).relative_to(base)))
        for dirpath, _, _ in os.walk(top, topdown=False):
            if not os.listdir(dirpath):
                os.rmdir(dirpath)
    for rel in validated_files:
        target = pathlib.Path(base, rel)
        if os.path.lexists(target) and not real_dir(target):
            os.unlink(target)
            dropped.append(rel)
    prune_empty_parents(base, retired_files, prunable_parents)
    return dropped


def under_roots(rel, roots):
    return any(rel == root or rel.startswith(root + "/") for root in roots)


def reconcile(tree, want, inventory, previous, original_of):
    desired = set(inventory["files"]) | files_under(want, inventory["dirs"])
    owned_now = files_under(tree, inventory["dirs"])
    earlier = set(previous["paths"]) if previous else set()
    roots = inventory.get("roots", [])
    retired_layer = set(inventory.get("retired_layer_paths", []))
    changed, removed, restored = [], [], []
    writes, restores = [], []
    for rel in sorted(desired | owned_now | earlier):
        target, wanted = pathlib.Path(tree, rel), pathlib.Path(want, rel)
        if rel in desired or rel in owned_now:
            if rel in desired and os.path.lexists(wanted):
                writes.append(rel)
            elif os.path.lexists(target) and not real_dir(target):
                remove(target)
                removed.append(rel)
            continue
        original = None if (under_roots(rel, roots) or rel in retired_layer) else original_of(rel)
        if original is None:
            if os.path.lexists(target) and not real_dir(target):
                remove(target)
                removed.append(rel)
        else:
            restores.append((rel, original))
    removed += prune_empty_dirs(tree, want, sorted(set(inventory["dirs"]) | set(roots)))
    removed += prune_empty_parents(tree, retired_layer, inventory.get("retired_parents", []), want=want)
    for rel in writes:
        target, wanted = pathlib.Path(tree, rel), pathlib.Path(want, rel)
        if not same(wanted, target):
            place(wanted, target)
            changed.append(rel)
    for rel, original in restores:
        target = pathlib.Path(tree, rel)
        if not same(original, target):
            place(original, target)
            restored.append(rel)
    return {"paths": sorted(desired), "changed": changed, "removed": removed, "restored": restored}


def check_base_target(base, platform, cpu):
    marker = pathlib.Path(base, ".ardia-series-target")
    if not marker.exists():
        return
    try:
        recorded = json.loads(marker.read_text())
    except (ValueError, OSError) as error:
        sys.exit(f"sync: {marker}: invalid base identity: {error}")
    if recorded != {"platform": platform, "cpu": cpu}:
        sys.exit(f"sync: {base} belongs to {recorded}; use a separate base for {platform}/{cpu}")


def tracked_in_git(tree, rel):
    return subprocess.run(
        ["git", "-C", str(tree), "cat-file", "-e", f"HEAD:{rel}"],
        capture_output=True,
    ).returncode == 0


def write_ledger(ledger, paths, roots, layer_paths=(), complete=True):
    record = {"paths": sorted(paths), "roots": sorted(roots), "layer_paths": sorted(layer_paths)}
    if not complete:
        record["complete"] = False
    handle, tmp_ledger = tempfile.mkstemp(prefix=ledger.name + ".", suffix=".tmp", dir=ledger.parent)
    try:
        with os.fdopen(handle, "w") as f:
            f.write(json.dumps(record) + "\n")
        os.replace(tmp_ledger, ledger)
    except BaseException:
        if os.path.lexists(tmp_ledger):
            os.unlink(tmp_ledger)
        raise


def hydrate_base(tree, base, inventory, previous, is_tracked=None):
    earlier = set(previous["paths"]) if previous else set()
    created = set(inventory["created"])
    layer_files = set(inventory.get("layer_files", []))
    hydrated = []
    for rel in inventory["files"]:
        if rel in created or rel in earlier or rel in layer_files or os.path.lexists(pathlib.Path(base, rel)):
            continue
        if under_roots(rel, inventory.get("roots", [])):
            continue
        if is_tracked is not None and not is_tracked(rel):
            continue
        source = pathlib.Path(tree, rel)
        if not os.path.lexists(source) or (source.is_dir() and not source.is_symlink()):
            continue
        place(source, pathlib.Path(base, rel))
        hydrated.append(rel)
    return hydrated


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
    p.add_argument("--preflight", action="store_true",
                   help="only check that every directory the sync would write in is safe to write, and write nothing")
    a = p.parse_args()
    try:
        target = configuration(a.platform, a.cpu)
    except ValueError as error:
        sys.exit(f"sync: {error}")
    target_os, target_cpu = target["AC_TARGET_OS"], target["AC_TARGET_CPU"]
    src, base = pathlib.Path(a.src).resolve(), pathlib.Path(a.base).resolve()
    if roots_overlap(src, base):
        sys.exit(f"sync: {base} overlaps {src}: use a separate base directory")
    ledger = src.parent / ".ardia-ci-touched.json"
    env = dict(os.environ, CHROMIUM_SRC=str(src), AC_SERIES_BASE=str(base), AC_TARGET_OS=target_os,
               AC_TARGET_CPU=target_cpu, AC_CHROMIUM_BUILD=str(src.parents[2]))
    platform_args = ["--platform", target_os, "--cpu", target_cpu]
    previous, known_roots, earlier_layer_paths = load_ledger(ledger)
    try:
        inventory = series_inventory.inventory(target_os, target_cpu, src=str(src),
                                               known_roots=known_roots,
                                               earlier_layer_paths=earlier_layer_paths,
                                               base=str(base))
    except ValueError as error:
        sys.exit(f"sync: {error}")
    for patch in inventory["patches"]:
        text = (REPO / "engine" / "patches" / patch).read_text(encoding="utf-8", errors="surrogateescape")
        if UNSUPPORTED.search(text):
            sys.exit(f"sync: {patch} deletes, renames, copies or changes a mode, which series.py can't inventory")
    check_base_target(base, target_os, target_cpu)
    guard_writes(src, base, inventory, previous, known_roots, earlier_layer_paths)
    pathguard.require_tree_writable(str(src.parent), [ledger.name], "sync_tree.py")
    if a.preflight:
        print(f"sync: {src} and {base} are safe to write")
        return
    had_complete_ledger = previous is not None and previous.get("complete", True)
    dropped = drop_from_base(
        base,
        inventory["roots"],
        retired_files=inventory.get("retired_layer_paths", []),
        prunable_parents=inventory.get("retired_parents", []),
        layer_files=inventory.get("layer_files", []),
    )
    hydrated = hydrate_base(
        src,
        base,
        inventory,
        previous,
        is_tracked=None if had_complete_ledger else (lambda rel: tracked_in_git(src, rel)),
    )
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
        earlier = set(previous["paths"]) if previous else set()
        desired = set(inventory["files"]) | files_under(want, inventory["dirs"])
        patched_set = set(inventory.get("patched", []))
        current_layer_paths = (set(inventory.get("layer_files", [])) | files_under(want, inventory["dirs"])) - patched_set
        write_ledger(
            ledger,
            earlier | desired,
            inventory["roots"],
            set(earlier_layer_paths) | current_layer_paths,
            complete=had_complete_ledger,
        )
        result = reconcile(src, want, inventory, previous, original_of)
    run_series(env, "check", *platform_args)
    write_ledger(ledger, result["paths"], inventory["roots"], current_layer_paths)
    print(f"sync: {len(dropped)} dropped from the base, {len(hydrated)} added to it, {len(result['changed'])} written, "
          f"{len(result['restored'])} put back to the base, {len(result['removed'])} removed")
    for rel in hydrated[:100]:
        print(f"  based {rel}")
    for kind in ("changed", "restored", "removed"):
        for rel in result[kind][:100]:
            print(f"  {kind} {rel}")


if __name__ == "__main__":
    main()
