import argparse
import json
import os
from pathlib import Path
import subprocess


def git(*args):
    return subprocess.check_output(["git", *args])


def tracked_entries(commit):
    if git("rev-parse", "HEAD").decode().strip() != commit:
        raise ValueError("the checkout does not match the requested commit")
    git("diff", "--quiet", "HEAD", "--")
    for entry in git("ls-tree", "-r", "-t", "-z", "HEAD").split(b"\0"):
        if not entry:
            continue
        metadata, path = entry.split(b"\t", 1)
        if not metadata.startswith(b"160000 "):
            yield os.fsdecode(path), metadata.decode()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=("restore", "record"))
    parser.add_argument("commit")
    parser.add_argument("receipt", type=Path)
    args = parser.parse_args()
    if args.command == "restore":
        if args.receipt.is_file():
            cached = json.loads(args.receipt.read_text())
            count = 0
            for path, identity in tracked_entries(args.commit):
                previous = cached.get(path)
                if previous and previous[0] == identity:
                    os.utime(path, ns=(previous[1], previous[1]), follow_symlinks=False)
                    count += 1
            print(f"Restored timestamps for {count} unchanged paths")
    else:
        recorded = {path: [identity, os.lstat(path).st_mtime_ns]
                    for path, identity in tracked_entries(args.commit)}
        args.receipt.write_text(json.dumps(recorded, separators=(",", ":")))


if __name__ == "__main__":
    main()
