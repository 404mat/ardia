#!/usr/bin/env python3
"""Which engine trees an Engine CI run builds.

  plan.py --event pull_request --base <sha>    tree= and build= (Linux-runner platforms whose key differs from the
                                               base's), mac=, generation=
  plan.py --event push|schedule|workflow_dispatch [--only <platform>]
                                               every Linux-runner tree to mount, the ones whose key isn't published
                                               yet to build; with --only, needed=true|false for one platform
  plan.py --generation-only                    value=<chromium version>-<digest of the Helium pins>

It fails when a key can't be computed where it should be, so no platform is silently left out.
"""

import argparse
import hashlib
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[3]
KEY = ROOT / "engine" / "engine-key.sh"
TREE_PLATFORMS = {"linux-x64": "linux", "win-x64": "win"}


def git(*args):
    return subprocess.run(["git", "-C", str(ROOT), *args], check=True, capture_output=True, text=True).stdout.strip()


def key(platform, commit):
    p = subprocess.run([str(KEY), "--platform", platform, commit], capture_output=True, text=True)
    return p.stdout.strip() if p.returncode == 0 else None


def generation():
    env = (ROOT / "engine/patches/build/env.sh").read_text()
    chromium = re.search(r'CHROMIUM_VERSION="?([0-9.]+)', env).group(1)
    digest = hashlib.sha256()
    for path in ["engine/patches/build/helium-pins.ini", "scripts/windows/engine/helium-pins.ini"]:
        f = ROOT / path
        digest.update(path.encode() + b"\0" + (f.read_bytes() if f.exists() else b"") + b"\0")
    return f"{chromium}-{digest.hexdigest()[:12]}"


def published(platform, k):
    if platform == "macos":
        table = ROOT / "packages/ardiacore/prebuilt-engines.tsv"
    elif platform == "linux":
        table = ROOT / "packages/ardiacore/prebuilt-engines-linux.tsv"
    else:
        return json.loads((ROOT / "scripts/windows/engine/prebuilt.json").read_text()).get("key") == k
    return any(line.split("\t", 1)[0] == k for line in table.read_text().splitlines() if not line.startswith("#"))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--event", default="")
    p.add_argument("--base", default="")
    p.add_argument("--only", default="")
    p.add_argument("--generation-only", action="store_true")
    a = p.parse_args()
    gen = generation()
    if a.generation_only:
        print(f"value={gen}")
        return
    head = git("rev-parse", "HEAD")
    wanted = {}
    for name, platform in [("mac-arm64", "macos"), ("linux-x64", "linux"), ("win-x64", "win")]:
        if a.only and name != a.only:
            continue
        head_key = key(platform, head)
        if a.event == "pull_request":
            if not re.fullmatch(r"[0-9a-f]{40}", a.base):
                sys.exit("plan: a pull request needs --base")
            base_key = key(platform, a.base)
            if head_key is None and base_key is not None:
                sys.exit(f"plan: the {platform} engine key of {head} can't be computed (engine/engine-key.sh)")
            wanted[name] = head_key is not None and base_key != head_key
        else:
            if head_key is None:
                sys.exit(f"plan: the {platform} engine key of main can't be computed (engine/engine-key.sh)")
            wanted[name] = not published(platform, head_key)
    if a.only:
        print(f"needed={'true' if wanted.get(a.only) else 'false'}")
        return
    build = [n for n in TREE_PLATFORMS if wanted.get(n)]
    tree = build if a.event == "pull_request" else list(TREE_PLATFORMS)
    print(f"tree={json.dumps(tree)}")
    print(f"build={json.dumps(build)}")
    print(f"mac={'true' if wanted.get('mac-arm64') else 'false'}")
    print(f"generation={gen}")


if __name__ == "__main__":
    main()
