"""Prints the Chromium version the newest release in an appcast shipped: the Chromium Framework's Info.plist inside
that release's update zip, read with HTTP range requests (a few hundred KB, not the whole zip).

  python3 -I scripts/release/shipped-engine.py <appcast.xml> [--exclude <version>]
  python3 -I scripts/release/shipped-engine.py --zip <file or URL>

Prints "<version> <build> <Chromium version>". Exits 1 when the feed has no release or the zip holds no framework."""
import plistlib
import re
import struct
import sys
import urllib.request
import zlib

FRAMEWORK_PLIST = re.compile(r"^[^/]+\.app/Contents/Frameworks/Chromium Framework\.framework/(Versions/[^/]+/)?Resources/Info\.plist$")
EOCD = b"PK\x05\x06"
ZIP64_LOCATOR = b"PK\x06\x07"


def fail(message):
    sys.exit(f"error: {message}")


class Remote:
    def __init__(self, source):
        self.source = source
        self.local = None if re.match(r"^https?://", source) else open(source, "rb")
        self.size = self._size()

    def _size(self):
        if self.local:
            self.local.seek(0, 2)
            return self.local.tell()
        request = urllib.request.Request(self.source, headers={"Range": "bytes=0-0"})
        with urllib.request.urlopen(request, timeout=60) as answer:
            span = answer.headers.get("Content-Range", "")
        match = re.match(r"bytes 0-0/(\d+)", span)
        if not match:
            fail(f"{self.source} doesn't answer range requests")
        return int(match.group(1))

    def read(self, start, length):
        if length <= 0:
            return b""
        if self.local:
            self.local.seek(start)
            return self.local.read(length)
        request = urllib.request.Request(self.source, headers={"Range": f"bytes={start}-{start + length - 1}"})
        with urllib.request.urlopen(request, timeout=120) as answer:
            data = answer.read()
        if len(data) != length:
            fail(f"asked {self.source} for {length} bytes at {start}, got {len(data)}")
        return data


def central_directory(remote):
    tail_length = min(remote.size, 65536 + 22)
    tail = remote.read(remote.size - tail_length, tail_length)
    at = tail.rfind(EOCD)
    if at < 0:
        fail("no end of central directory: not a zip")
    _, _, _, _, entries, size, offset, _ = struct.unpack("<4sHHHHIIH", tail[at:at + 22])
    if offset == 0xFFFFFFFF or size == 0xFFFFFFFF:
        locator = tail.rfind(ZIP64_LOCATOR, 0, at)
        if locator < 0:
            fail("a zip64 archive without its locator")
        (record_offset,) = struct.unpack("<Q", tail[locator + 8:locator + 16])
        record = remote.read(record_offset, 56)
        size, offset = struct.unpack("<QQ", record[40:56])
    return remote.read(offset, size)


def entries(directory):
    at = 0
    while at + 46 <= len(directory) and directory[at:at + 4] == b"PK\x01\x02":
        method = struct.unpack("<H", directory[at + 10:at + 12])[0]
        compressed, _ = struct.unpack("<II", directory[at + 20:at + 28])
        name_length, extra_length, comment_length = struct.unpack("<HHH", directory[at + 28:at + 34])
        (local_offset,) = struct.unpack("<I", directory[at + 42:at + 46])
        name = directory[at + 46:at + 46 + name_length].decode("utf-8", "replace")
        extra = directory[at + 46 + name_length:at + 46 + name_length + extra_length]
        if compressed == 0xFFFFFFFF or local_offset == 0xFFFFFFFF:
            fields = extra
            while len(fields) >= 4:
                tag, length = struct.unpack("<HH", fields[:4])
                if tag == 1:
                    values = list(struct.unpack(f"<{length // 8}Q", fields[4:4 + length]))
                    if struct.unpack("<I", directory[at + 24:at + 28])[0] == 0xFFFFFFFF:
                        values.pop(0)
                    if compressed == 0xFFFFFFFF:
                        compressed = values.pop(0)
                    if local_offset == 0xFFFFFFFF:
                        local_offset = values.pop(0)
                    break
                fields = fields[4 + length:]
        yield name, method, compressed, local_offset
        at += 46 + name_length + extra_length + comment_length


def entry_bytes(remote, method, compressed, local_offset):
    header = remote.read(local_offset, 30)
    if header[:4] != b"PK\x03\x04":
        fail("a central directory entry points at no local header")
    name_length, extra_length = struct.unpack("<HH", header[26:30])
    data = remote.read(local_offset + 30 + name_length + extra_length, compressed)
    if method == 0:
        return data
    if method == 8:
        return zlib.decompress(data, -15)
    fail(f"compression method {method} isn't read here")


def shipped_chromium(source):
    remote = Remote(source)
    for name, method, compressed, local_offset in entries(central_directory(remote)):
        if FRAMEWORK_PLIST.match(name):
            info = plistlib.loads(entry_bytes(remote, method, compressed, local_offset))
            version = info.get("CFBundleShortVersionString")
            if version:
                return version
    fail(f"{source} holds no Chromium Framework Info.plist")


def newest_release(feed, exclude):
    xml = open(feed, encoding="utf-8").read()
    best = None
    for item in re.findall(r"<item>.*?</item>", xml, re.S):
        short = re.search(r"<sparkle:shortVersionString>([^<]+)<", item)
        build = re.search(r"<sparkle:version>(\d+)<", item)
        enclosure = re.search(r'<enclosure\b[^>]*\burl="([^"]+)"', item)
        if not (short and build and enclosure) or short.group(1) == exclude:
            continue
        row = (int(build.group(1)), short.group(1), enclosure.group(1))
        if best is None or row[0] > best[0]:
            best = row
    return best


def main(argv):
    if len(argv) == 2 and argv[0] == "--zip":
        print(shipped_chromium(argv[1]))
        return
    if not argv or len(argv) not in (1, 3) or (len(argv) == 3 and argv[1] != "--exclude"):
        fail(__doc__)
    best = newest_release(argv[0], argv[2] if len(argv) == 3 else "")
    if not best:
        sys.exit(1)
    build, version, url = best
    print(version, build, shipped_chromium(url))


if __name__ == "__main__":
    main(sys.argv[1:])
