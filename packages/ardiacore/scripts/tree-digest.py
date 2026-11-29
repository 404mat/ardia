#!/usr/bin/env python3
"""usage: tree-digest.py <directory>

Prints one SHA-256 over every file under <directory>: its path relative to
<directory>, whether it is a link (and to what) or a file (and whether it is
executable), and its contents. Paths are visited in a fixed order, so the same
tree always gives the same digest, and any changed, added or removed file
changes it whatever its mtime says."""
import hashlib
import os
import stat
import sys

CHUNK = 1 << 20


def file_sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as source:
        for block in iter(lambda: source.read(CHUNK), b""):
            digest.update(block)
    return digest.hexdigest()


def tree_digest(root):
    total = hashlib.sha256()
    for directory, folders, files in os.walk(root):
        folders.sort()
        entries = sorted(files + [name for name in folders if os.path.islink(os.path.join(directory, name))])
        for name in entries:
            path = os.path.join(directory, name)
            relative = os.path.relpath(path, root).encode("utf-8", "surrogateescape")
            info = os.lstat(path)
            if stat.S_ISLNK(info.st_mode):
                record = b"link\0" + os.readlink(path).encode("utf-8", "surrogateescape")
            elif stat.S_ISREG(info.st_mode):
                kind = b"exec" if info.st_mode & 0o111 else b"file"
                record = kind + b"\0" + file_sha256(path).encode()
            else:
                record = b"other"
            total.update(relative + b"\0" + record + b"\n")
    return total.hexdigest()


def main():
    if len(sys.argv) != 2 or sys.argv[1] in ("-h", "--help"):
        print(__doc__.strip(), file=sys.stderr if len(sys.argv) != 2 else sys.stdout)
        sys.exit(0 if len(sys.argv) == 2 else 64)
    root = sys.argv[1]
    if not os.path.isdir(root):
        sys.exit(f"tree-digest.py: {root} is not a directory")
    print(tree_digest(root))


if __name__ == "__main__":
    main()
