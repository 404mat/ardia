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


def agreed_times(receipts):
    if not receipts:
        return {}
    agreed = {}
    for path, first in receipts[0].items():
        entries = [receipt.get(path) for receipt in receipts]
        if all(entry and entry[0] == first[0] for entry in entries):
            agreed[path] = [first[0], max(entry[1] for entry in entries)]
    return agreed


def restore_times(commit, cached):
    supports_symlinks = os.utime in os.supports_follow_symlinks
    count = 0
    for path, identity in tracked_entries(commit):
        previous = cached.get(path)
        if not previous or previous[0] != identity:
            continue
        timestamps = (previous[1], previous[1])
        if supports_symlinks:
            os.utime(path, ns=timestamps, follow_symlinks=False)
        elif not os.path.islink(path):
            os.utime(path, ns=timestamps)
        else:
            continue
        count += 1
    return count


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=("restore", "record"))
    parser.add_argument("commit")
    parser.add_argument("receipt", type=Path, nargs="+")
    args = parser.parse_args()
    if args.command == "restore":
        if all(receipt.is_file() for receipt in args.receipt):
            agreed = agreed_times([json.loads(receipt.read_text()) for receipt in args.receipt])
            count = restore_times(args.commit, agreed)
            print(f"Restored timestamps for {count} unchanged paths")
        else:
            missing = ", ".join(str(receipt) for receipt in args.receipt if not receipt.is_file())
            print(f"Restored no timestamps: no receipt at {missing}")
    else:
        if len(args.receipt) != 1:
            parser.error("record takes one receipt")
        args.receipt = args.receipt[0]
        recorded = {path: [identity, os.lstat(path).st_mtime_ns]
                    for path, identity in tracked_entries(args.commit)}
        args.receipt.write_text(json.dumps(recorded, separators=(",", ":")))


if __name__ == "__main__":
    main()
