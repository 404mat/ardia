#!/usr/bin/env python3
import argparse
import json
import pathlib
import re
import subprocess
import sys
import tempfile

HELP = """Writes the third-party notices for every crate linked into libptts_ffi.so. Each TREE.txt is the output of
`cargo tree -p ptts-ffi --target <triple> -e normal --prefix none --format "{p}"`, the crates that build links;
METADATA.json (`cargo metadata --format-version 1`) gives each one's licence, repository and folder. Each crate gets
its name, version, licence expression and repository, and the text of its LICENSE, LICENCE, COPYING, COPYRIGHT,
NOTICE and UNLICENSE files, nested ones included, each distinct text written once and referred to by number. A
workspace crate without its own files gets the workspace's; a registry crate packaged without any gets them from its
GitHub repository at the commit its .cargo_vcs_info.json names (fetched with git, without its history), from its
folder or the nearest folder above it that has some. When none of a crate's texts holds the terms of any licence its
expression names (objc2's LICENSE.md only explains its licensing), the standard texts of those licences from the SPDX
licence list at SPDX_TAG are added. --json writes the same as JSON for the
iPhone's Licenses page instead: the crates, each with the numbers of its texts, and the texts in that numbering, with
--revision and --version recorded beside them. Exits 1 when a linked crate is missing from the metadata, its licence
expression names a licence outside ALLOWED, or its repository or the standard texts can't be read."""

ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib",
    "Unicode-3.0", "Unicode-DFS-2016", "CC0-1.0", "Unlicense", "BSL-1.0", "0BSD", "CDLA-Permissive-2.0",
}
FILE_NAMES = re.compile(r"^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)([-._].*)?(?<!\.rs)(?<!\.c)(?<!\.h)(?<!\.py)(?<!\.js)(?<!\.ts)(?<!\.toml)(?<!\.json)$", re.IGNORECASE)
GITHUB = re.compile(r"^https?://github\.com/([^/]+)/([^/#?]+?)(?:\.git)?/?$")
SKIPPED_FOLDERS = {"target", ".git"}
SPDX_TAG = "v3.29.0"
SPDX_REPOSITORY = "https://github.com/spdx/license-list-data.git"
TERMS = {
    "MIT": "permission is hereby granted, free of charge",
    "MIT-0": "permission is hereby granted, free of charge",
    "Apache-2.0": "apache license",
    "Apache-2.0 WITH LLVM-exception": "apache license",
    "BSD-2-Clause": "redistribution and use in source and binary forms",
    "BSD-3-Clause": "redistribution and use in source and binary forms",
    "ISC": "permission to use, copy, modify",
    "0BSD": "permission to use, copy, modify",
    "Zlib": "in no event will the authors be held liable",
    "Unicode-3.0": "unicode",
    "Unicode-DFS-2016": "unicode",
    "CC0-1.0": "cc0",
    "Unlicense": "this is free and unencumbered software",
    "BSL-1.0": "boost software license",
    "CDLA-Permissive-2.0": "community data license agreement",
}
TREE_LINE = re.compile(r"^([A-Za-z0-9_.-]+) v([0-9A-Za-z.+-]+)(?: \(.*\))?$")


def licences(expression):
    text = re.sub(r"\s+WITH\s+", " WITH ", (expression or "").replace("/", " OR "))
    return {part.strip() for part in re.split(r"\s+(?:OR|AND)\s+|[()]", text) if part.strip()}


def licence_files(directory, nested):
    if not directory.is_dir():
        return []
    paths = directory.rglob("*") if nested else directory.iterdir()
    found = sorted(path for path in paths if path.is_file() and FILE_NAMES.match(path.name) and not SKIPPED_FOLDERS & set(path.relative_to(directory).parts[:-1]))
    return [(path.relative_to(directory).as_posix(), path.read_text(errors="replace")) for path in found]


def git(clone, *args):
    done = subprocess.run(["git", "-C", str(clone), *args], capture_output=True, timeout=300)
    if done.returncode != 0:
        raise ValueError(f"git {' '.join(args[:2])} failed: {done.stderr.decode(errors='replace').strip()[-400:]}")
    return done.stdout


def bare_clone(scratch, name):
    clone = pathlib.Path(scratch) / name
    if not clone.is_dir():
        clone.mkdir(parents=True)
        git(clone, "init", "-q", "--bare")
    return clone


def standard_texts(expression, scratch):
    clone = bare_clone(scratch, "spdx")
    if not git(clone, "tag", "--list", SPDX_TAG).strip():
        git(clone, "fetch", "-q", "--depth", "1", "--filter=blob:none", SPDX_REPOSITORY, f"+refs/tags/{SPDX_TAG}:refs/tags/{SPDX_TAG}")
    ids = sorted({part.strip() for licence in licences(expression) for part in licence.split(" WITH ")})
    return [(f"{spdx_id} (standard text, SPDX licence list {SPDX_TAG})", git(clone, "show", f"{SPDX_TAG}:text/{spdx_id}.txt").decode(errors="replace")) for spdx_id in ids]


def holds_terms(expression, files):
    texts = [" ".join(content.lower().split()) for _, content in files]
    return any(TERMS[licence] in text for licence in licences(expression) for text in texts)


def upstream_files(package, scratch):
    vcs = pathlib.Path(package["manifest_path"]).parent / ".cargo_vcs_info.json"
    match = GITHUB.match(package.get("repository") or "")
    if not vcs.is_file() or not match:
        return []
    info = json.loads(vcs.read_text())
    sha = info.get("git", {}).get("sha1") or ""
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        return []
    owner, repo = match.groups()
    clone = bare_clone(scratch, f"{owner}--{repo}".lower())
    if subprocess.run(["git", "-C", str(clone), "cat-file", "-e", f"{sha}^{{commit}}"], capture_output=True).returncode != 0:
        git(clone, "fetch", "-q", "--depth", "1", "--filter=blob:none", f"https://github.com/{owner}/{repo}.git", sha)
    parts = [part for part in info.get("path_in_vcs", "").split("/") if part]
    for depth in range(len(parts), -1, -1):
        prefix = "".join(f"{part}/" for part in parts[:depth])
        entries = [record.split("\t", 1) for record in git(clone, "ls-tree", "-z", sha, "--", prefix or ".").decode(errors="replace").split("\0") if record]
        paths = sorted(path for meta, path in entries if meta.split()[1] == "blob" and FILE_NAMES.match(path.rsplit("/", 1)[-1]))
        if paths:
            return [(f"{path} ({owner}/{repo} at {sha[:12]})", git(clone, "show", f"{sha}:{path}").decode(errors="replace")) for path in paths]
    return []


def main():
    parser = argparse.ArgumentParser(description=HELP, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", required=True)
    parser.add_argument("--metadata", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--revision")
    parser.add_argument("--version")
    parser.add_argument("trees", nargs="+")
    args = parser.parse_args()
    root = pathlib.Path(args.root).resolve()
    metadata = json.loads(pathlib.Path(args.metadata).read_text())
    by_name = {(p["name"], p["version"]): p for p in metadata["packages"]}
    linked = set()
    for tree in args.trees:
        for line in pathlib.Path(tree).read_text().splitlines():
            line = line.replace(" (*)", "").strip()
            if not line:
                continue
            match = TREE_LINE.match(line)
            if not match:
                print(f"unreadable cargo tree line: {line}", file=sys.stderr)
                return 1
            linked.add((match.group(1), match.group(2)))
    problems = []
    texts = {}
    sections = []
    crates = []
    scratch = tempfile.TemporaryDirectory()
    for name, version in sorted(linked):
        package = by_name.get((name, version))
        if package is None:
            problems.append(f"{name} {version}: not in the metadata")
            continue
        expression = package.get("license") or ""
        named = licences(expression)
        outside = sorted(named - ALLOWED)
        if not named or outside:
            problems.append(f"{name} {version}: {expression or 'no licence expression'}")
            continue
        files = licence_files(pathlib.Path(package["manifest_path"]).parent, nested=True)
        if not files and package.get("source") is None:
            files = licence_files(root, nested=False)
        if not files:
            try:
                files = upstream_files(package, scratch.name)
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                problems.append(f"{name} {version}: its repository's licence files could not be read ({error})")
                continue
        try:
            if not holds_terms(expression, files):
                files = files + standard_texts(expression, scratch.name)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            problems.append(f"{name} {version}: the standard licence texts could not be read ({error})")
            continue
        references = []
        numbers = []
        for label, content in files:
            text = content.strip()
            number = texts.setdefault(text, (len(texts) + 1, label))[0]
            references.append(f"[{number}] {label}")
            numbers.append(number)
        crates.append({"name": name, "version": version, "license": expression, "source": package.get("repository") or "", "texts": numbers})
        lines = [f"{name} {version}", f"Licence: {expression}"]
        if package.get("repository"):
            lines.append(f"Source: {package['repository']}")
        lines.append("Licence texts: " + ", ".join(references))
        sections.append("\n".join(lines))
    if problems:
        print("crates the notices can't cover:\n  " + "\n  ".join(problems), file=sys.stderr)
        return 1
    ordered = sorted(texts.items(), key=lambda item: item[1][0])
    if args.json:
        document = {"revision": args.revision or "", "version": args.version or "", "crates": crates, "texts": [{"file": name, "text": text} for text, (_, name) in ordered]}
        pathlib.Path(args.out).write_text(json.dumps(document, indent=1, ensure_ascii=False) + "\n")
        print(f"third-party notices: {len(crates)} crates, {len(texts)} distinct licence texts, {pathlib.Path(args.out).stat().st_size} bytes")
        return 0
    intro = (
        "Talk to Me on Android speaks through libptts_ffi.so, built from Gradium's xn-ptts "
        "(https://github.com/gradium-ai/xn-ptts, MIT or Apache-2.0). It links the "
        f"{len(sections)} Rust crates below. Each lists its licence and the numbers of its licence texts, "
        "which follow the list, each written once."
    )
    bodies = [f"[{number}] {name}\n\n{text}" for text, (number, name) in ordered]
    divider = "\n\n" + "=" * 80 + "\n\n"
    pathlib.Path(args.out).write_text(intro + divider + "\n\n".join(sections) + divider + divider.join(bodies) + "\n")
    print(f"third-party notices: {len(sections)} crates, {len(texts)} distinct licence texts, {pathlib.Path(args.out).stat().st_size} bytes")
    return 0


if __name__ == "__main__":
    sys.exit(main())
