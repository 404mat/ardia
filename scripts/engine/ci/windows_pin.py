#!/usr/bin/env python3
"""The scripts/windows/engine/prebuilt.json Engine CI's two Windows engines of one key make, or why it can't be made yet.

  windows_pin.py --key <win key> --tag <release> --release-json <file> --repo <checkout> --out <prebuilt.json>

The release must be a published prerelease holding ardia-chromium-win-x64.zip and ardia-chromium-win-arm64.zip as
complete uploads with SHA-256 digests, each with the .published.json publish.sh uploads last naming that digest
(their contents come in as <file>.x64 and <file>.arm64 beside --release-json), and its target commit must be one
whose Windows engine key is --key. The Chromium version is read at that commit, not from the checkout. Prints written=true, or written=false and reason=.
"""

import argparse
import json
import pathlib
import re
import subprocess
import sys

CPUS = ("x64", "arm64")


def refuse(reason):
    print(f"written=false\nreason={reason}")
    sys.exit(0)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--key", required=True)
    p.add_argument("--tag", required=True)
    p.add_argument("--release-json", required=True)
    p.add_argument("--repo", required=True)
    p.add_argument("--out", required=True)
    a = p.parse_args()
    if not re.fullmatch(r"[0-9a-f]{40}", a.key) or a.tag != f"windows-engine-{a.key[:12]}":
        sys.exit("windows_pin: bad --key or --tag")
    release = json.loads(pathlib.Path(a.release_json).read_text())
    if not isinstance(release, dict) or release.get("prerelease") is not True or release.get("draft") is not False:
        refuse(f"{a.tag} isn't a published prerelease")
    assets = {asset.get("name"): asset for asset in release.get("assets") or [] if isinstance(asset, dict)}
    engines = {}
    for cpu in CPUS:
        name = f"ardia-chromium-win-{cpu}.zip"
        asset = assets.get(name) or {}
        digest = asset.get("digest") or ""
        if asset.get("state") != "uploaded" or not asset.get("size") or not re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
            refuse(f"{a.tag} has no finished {name} yet")
        marker = pathlib.Path(f"{a.release_json}.{cpu}")
        try:
            recorded = json.loads(marker.read_text()).get("sha256")
        except (OSError, ValueError, AttributeError):
            recorded = None
        if recorded != digest.removeprefix("sha256:"):
            refuse(f"{a.tag}'s {name}.published.json doesn't name its digest")
        engines[cpu] = {"asset": name, "sha256": digest.removeprefix("sha256:")}
    source = release.get("target_commitish") or ""
    if not re.fullmatch(r"[0-9a-f]{40}", source):
        refuse(f"{a.tag} doesn't name its source commit")
    keyed = subprocess.run([f"{a.repo}/engine/engine-key.sh", "--platform", "win", source], capture_output=True, text=True)
    if keyed.returncode != 0 or keyed.stdout.strip() != a.key:
        refuse(f"the Windows key of {source[:12]} isn't {a.key[:12]}")
    pins = subprocess.run(["git", "-C", a.repo, "show", f"{source}:scripts/windows/engine/helium-pins.ini"],
                          capture_output=True, text=True)
    version = re.search(r"^\[chromium\]\s*\n(?:.*\n)*?version\s*=\s*(\S+)", pins.stdout, re.M) if pins.returncode == 0 else None
    if not version:
        refuse(f"scripts/windows/engine/helium-pins.ini at {source[:12]} names no Chromium version")
    pin = {"release": a.tag, "chromium": version.group(1), "source": source, "key": a.key, **engines}
    lines = ["{"] + [f'  "{k}": {json.dumps(pin[k])},' for k in ("release", "chromium", "source", "key")]
    lines += [f'  "x64": {json.dumps(engines["x64"]).replace("{", "{ ").replace("}", " }")},',
              f'  "arm64": {json.dumps(engines["arm64"]).replace("{", "{ ").replace("}", " }")}', "}"]
    pathlib.Path(a.out).write_text("\n".join(lines) + "\n")
    print("written=true")


if __name__ == "__main__":
    main()
