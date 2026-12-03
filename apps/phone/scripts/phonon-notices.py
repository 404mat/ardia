#!/usr/bin/env python3
import argparse
import json
import pathlib
import re
import sys

HELP = """Writes the third-party notices for every crate linked into libptts_ffi.so. Each TREE.txt is the output of
`cargo tree -p ptts-ffi --target <triple> -e normal --prefix none --format "{p}"`, the crates that build links;
METADATA.json (`cargo metadata --format-version 1`) gives each one's licence, repository and folder. Each crate gets
its name, version, licence expression and repository, and the text of its LICENSE, LICENCE, COPYING, NOTICE and
UNLICENSE files, each distinct text written once and referred to by number; a workspace crate without its own files
gets the workspace's. --json writes the same as JSON for the iPhone's Licenses page instead: the crates, each with
the numbers of its texts, and the texts in that numbering, with --revision recorded beside them. Exits 1 when a linked crate is missing from the metadata or its licence expression names a
licence outside ALLOWED."""

ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib",
    "Unicode-3.0", "Unicode-DFS-2016", "CC0-1.0", "Unlicense", "BSL-1.0", "0BSD", "CDLA-Permissive-2.0",
}
FILE_NAMES = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|UNLICENSE)([-._].*)?$", re.IGNORECASE)
TREE_LINE = re.compile(r"^([A-Za-z0-9_.-]+) v([0-9A-Za-z.+-]+)(?: \(.*\))?$")


def licences(expression):
    text = re.sub(r"\s+WITH\s+", " WITH ", (expression or "").replace("/", " OR "))
    return {part.strip() for part in re.split(r"\s+(?:OR|AND)\s+|[()]", text) if part.strip()}


def licence_files(directory):
    if not directory.is_dir():
        return []
    return sorted(path for path in directory.iterdir() if path.is_file() and FILE_NAMES.match(path.name))


def main():
    parser = argparse.ArgumentParser(description=HELP, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", required=True)
    parser.add_argument("--metadata", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--revision")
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
        files = licence_files(pathlib.Path(package["manifest_path"]).parent)
        if not files and package.get("source") is None:
            files = licence_files(root)
        references = []
        numbers = []
        for file in files:
            text = file.read_text(errors="replace").strip()
            number = texts.setdefault(text, (len(texts) + 1, file.name))[0]
            references.append(f"[{number}] {file.name}")
            numbers.append(number)
        crates.append({"name": name, "version": version, "license": expression, "source": package.get("repository") or "", "texts": numbers})
        lines = [f"{name} {version}", f"Licence: {expression}"]
        if package.get("repository"):
            lines.append(f"Source: {package['repository']}")
        lines.append("Licence texts: " + (", ".join(references) if references else f"none in the crate; see the standard {expression} text at https://spdx.org/licenses/"))
        sections.append("\n".join(lines))
    if problems:
        print("crates the notices can't cover:\n  " + "\n  ".join(problems), file=sys.stderr)
        return 1
    ordered = sorted(texts.items(), key=lambda item: item[1][0])
    if args.json:
        document = {"revision": args.revision or "", "crates": crates, "texts": [{"file": name, "text": text} for text, (_, name) in ordered]}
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
