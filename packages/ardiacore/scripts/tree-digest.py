#!/usr/bin/env python3
"""usage: tree-digest.py <directory>

Prints one SHA-256 over everything under <directory>: every directory (empty
ones too) and file with its path relative to <directory> and its permission
bits, every file's size and contents, and every symlink's target, read without
following it. Each record is framed with lengths, so no path, target or name
(newlines and NULs included) can be mistaken for another record. Paths are
visited in a fixed order, so the same tree always gives the same digest, and
any changed, added or removed entry changes it whatever its mtime says. Any
entry that can't be read, and anything but a directory, file or symlink, stops
it with an error and no digest."""
import hashlib
import os
import stat
import struct
import sys

CHUNK = 1 << 20
DOMAIN = b"ardia tree-digest v2\0"


class DigestError(Exception):
    pass


def framed(data):
    return struct.pack(">Q", len(data)) + data


def file_record(path, info):
    digest = hashlib.sha256()
    size = 0
    with open(path, "rb") as source:
        for block in iter(lambda: source.read(CHUNK), b""):
            digest.update(block)
            size += len(block)
    if size != info.st_size:
        raise DigestError(f"{os.fsdecode(path)} changed size while it was read")
    return struct.pack(">IQ", stat.S_IMODE(info.st_mode), size) + digest.digest()


def record(root, path):
    relative = os.path.relpath(path, root)
    info = os.lstat(path)
    if stat.S_ISLNK(info.st_mode):
        kind, body = b"l", framed(os.readlink(path))
    elif stat.S_ISDIR(info.st_mode):
        kind, body = b"d", struct.pack(">I", stat.S_IMODE(info.st_mode))
    elif stat.S_ISREG(info.st_mode):
        kind, body = b"f", file_record(path, info)
    else:
        raise DigestError(f"{os.fsdecode(path)} is neither a directory, a file nor a symlink")
    return relative, kind + framed(relative) + body


def raise_walk_error(error):
    raise error


def tree_digest(root):
    root = os.fsencode(root)
    records = [(b".", b"d" + framed(b".") + struct.pack(">I", stat.S_IMODE(os.stat(root).st_mode)))]
    for directory, folders, files in os.walk(root, onerror=raise_walk_error):
        for name in folders + files:
            records.append(record(root, os.path.join(directory, name)))
    records.sort(key=lambda item: item[0])
    total = hashlib.sha256(DOMAIN)
    for _, data in records:
        total.update(framed(data))
    return total.hexdigest()


def main():
    if len(sys.argv) != 2 or sys.argv[1] in ("-h", "--help"):
        print(__doc__.strip(), file=sys.stderr if len(sys.argv) != 2 else sys.stdout)
        sys.exit(0 if len(sys.argv) == 2 else 64)
    root = sys.argv[1]
    if not os.path.isdir(root):
        sys.exit(f"tree-digest.py: {root} is not a directory")
    try:
        digest = tree_digest(root)
    except (OSError, DigestError) as error:
        sys.exit(f"tree-digest.py: {error}")
    print(digest)


if __name__ == "__main__":
    main()
