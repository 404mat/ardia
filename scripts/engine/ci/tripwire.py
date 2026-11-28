#!/usr/bin/env python3
"""A main-only seal on a sticky-disk tree: proves the tree a main job starts from is exactly the one the last
successful main job left, every byte of it.

  tripwire.py verify --root R --platform P --generation G --state S    before a main job builds
  tripwire.py seal --root R --platform P --generation G --state S --commit SHA --run ID
                                                                       after its build and package succeeded

The seal is a manifest of every entry under R (path, type, mode, size, mtime_ns, and the sha256 of each file or the
target of each symlink), gzip'd at R/.ardia-ci-seal/manifest.gz, plus an HMAC (TRIPWIRE_KEY, which only the
engine-publish environment holds) over the manifest's sha256, the platform, the generation, the commit and the run.
A mount point under R (the Windows toolchain's ciopfs view) fails both commands: tree.sh release unmounts it first, so
only the backing files are sealed.
verify hashes every file again and fails on any difference, a seal for another platform or generation, or a tree with
no seal; it leaves its table at S so seal re-hashes only what the build changed. An empty disk verifies as cold.
"""

import argparse
import concurrent.futures
import gzip
import hashlib
import hmac
import json
import os
import pathlib
import stat
import sys

SEAL_DIR = ".ardia-ci-seal"
SKIP = {SEAL_DIR, "lost+found"}


def walk(root):
    for dirpath, dirnames, filenames in os.walk(root):
        rel_dir = os.path.relpath(dirpath, root)
        if rel_dir == ".":
            dirnames[:] = [d for d in dirnames if d not in SKIP]
        mounted = [d for d in dirnames if os.path.ismount(os.path.join(dirpath, d))]
        if mounted:
            sys.exit(f"tripwire: {os.path.join(dirpath, mounted[0])} is a mount point; unmount it first (tree.sh release)")
        dirnames.sort()
        links = [d for d in dirnames if os.path.islink(os.path.join(dirpath, d))]
        for name in sorted(filenames + links):
            full = os.path.join(dirpath, name)
            yield os.path.relpath(full, root), full


def sha(full):
    h = hashlib.sha256()
    with open(full, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 22), b""):
            h.update(chunk)
    return h.hexdigest()


def table(root, reuse=None):
    rows, jobs = {}, []
    for rel, full in walk(root):
        st = os.lstat(full)
        kind = stat.S_IFMT(st.st_mode)
        meta = (kind, st.st_mode & 0o7777, st.st_size, st.st_mtime_ns)
        if stat.S_ISLNK(st.st_mode):
            rows[rel] = (*meta, "->" + os.readlink(full))
        elif stat.S_ISREG(st.st_mode):
            old = reuse.get(rel) if reuse else None
            if old and tuple(old[:4]) == meta:
                rows[rel] = tuple(old)
            else:
                rows[rel] = meta
                jobs.append((rel, full))
        else:
            rows[rel] = (*meta, "special")
    with concurrent.futures.ThreadPoolExecutor(max_workers=(os.cpu_count() or 8) * 2) as pool:
        for (rel, _), digest in zip(jobs, pool.map(sha, (f for _, f in jobs), chunksize=32)):
            rows[rel] = (*rows[rel], digest)
    return rows


def encode(rows):
    lines = [json.dumps([rel, *row], ensure_ascii=False) for rel, row in sorted(rows.items())]
    return ("\n".join(lines) + "\n").encode("utf-8", "surrogateescape")


def decode(blob):
    rows = {}
    for line in blob.decode("utf-8", "surrogateescape").splitlines():
        rel, *row = json.loads(line)
        rows[rel] = tuple(row)
    return rows


def signature(key, manifest_sha, platform, generation, commit, run):
    message = json.dumps([1, manifest_sha, platform, generation, commit, run])
    return hmac.new(key, message.encode(), hashlib.sha256).hexdigest()


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("command", choices=["verify", "seal"])
    p.add_argument("--root", required=True)
    p.add_argument("--platform", required=True)
    p.add_argument("--generation", required=True)
    p.add_argument("--state", required=True)
    p.add_argument("--commit", default="")
    p.add_argument("--run", default="")
    a = p.parse_args()
    key = os.environ.get("TRIPWIRE_KEY", "").encode()
    if len(key) < 32:
        sys.exit("tripwire: TRIPWIRE_KEY is missing or short")
    root, seal_dir, state = pathlib.Path(a.root), pathlib.Path(a.root) / SEAL_DIR, pathlib.Path(a.state)

    if a.command == "verify":
        if not (seal_dir / "seal.json").exists():
            if any(e.name not in SKIP for e in root.iterdir()):
                sys.exit("tripwire: the tree has files but no seal: reseed it")
            state.write_text(json.dumps({"cold": True}))
            print("tripwire: empty disk (cold)")
            return
        seal = json.loads((seal_dir / "seal.json").read_text())
        blob = gzip.decompress((seal_dir / "manifest.gz").read_bytes())
        manifest_sha = hashlib.sha256(blob).hexdigest()
        expected = signature(key, manifest_sha, a.platform, a.generation, seal.get("commit", ""), seal.get("run", ""))
        if not hmac.compare_digest(expected, str(seal.get("mac", ""))):
            sys.exit("tripwire: the seal isn't a main job's for this platform and generation: reseed the tree")
        sealed = decode(blob)
        now = table(root)
        if now != sealed:
            diff = sorted(set(now) ^ set(sealed) | {r for r in now.keys() & sealed.keys() if now[r] != sealed[r]})
            sys.exit(f"tripwire: {len(diff)} entries differ from main's run {seal.get('run')} (first: {diff[:5]}): "
                     "something other than a successful main job committed this disk. Reseed it and check "
                     "sticky-disk branch protection")
        state.write_bytes(gzip.compress(encode(now), 1))
        print(f"tripwire: {len(now)} entries match main's run {seal.get('run')} ({seal.get('commit', '')[:12]})")
        return

    reuse = None
    if state.exists() and state.read_bytes()[:2] == b"\x1f\x8b":
        reuse = decode(gzip.decompress(state.read_bytes()))
    rows = table(root, reuse)
    blob = encode(rows)
    manifest_sha = hashlib.sha256(blob).hexdigest()
    seal_dir.mkdir(exist_ok=True)
    (seal_dir / "manifest.gz.tmp").write_bytes(gzip.compress(blob, 6))
    body = {"format": 1, "platform": a.platform, "generation": a.generation, "commit": a.commit, "run": a.run,
            "mac": signature(key, manifest_sha, a.platform, a.generation, a.commit, a.run)}
    (seal_dir / "seal.json.tmp").write_text(json.dumps(body, sort_keys=True) + "\n")
    os.replace(seal_dir / "manifest.gz.tmp", seal_dir / "manifest.gz")
    os.replace(seal_dir / "seal.json.tmp", seal_dir / "seal.json")
    print(f"tripwire: sealed {len(rows)} entries for {a.platform} {a.generation} at {a.commit[:12]}")


if __name__ == "__main__":
    main()
