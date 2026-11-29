"""Prints one SHA-256 per architecture of a Mach-O file (thin or universal) over what signing doesn't change: every
segment's bytes, with __LINKEDIT taken only up to where the code signature begins. Two builds of one binary, signed
differently, print the same lines; a different binary doesn't.

  python3 -I scripts/release/macho-code-digest.py <binary>

Exits 2 with a message when the file isn't a Mach-O it can read."""
import hashlib
import struct
import sys

FAT_MAGIC = 0xCAFEBABE
FAT_MAGIC_64 = 0xCAFEBABF
MH_MAGIC_64 = 0xFEEDFACF
MH_MAGIC = 0xFEEDFACE
LC_SEGMENT = 0x1
LC_SEGMENT_64 = 0x19
LC_CODE_SIGNATURE = 0x1D
MAX_COMMANDS = 4096


def fail(message):
    print(f"macho-code-digest: {message}", file=sys.stderr)
    sys.exit(2)


def slice_digest(data, offset, size):
    if offset + 32 > len(data) or offset + size > len(data):
        fail("a slice runs past the file")
    (magic,) = struct.unpack_from("<I", data, offset)
    if magic == MH_MAGIC_64:
        cputype, cpusubtype, _, ncmds, sizeofcmds = struct.unpack_from("<iiIII", data, offset + 4)
        header = 32
    elif magic == MH_MAGIC:
        cputype, cpusubtype, _, ncmds, sizeofcmds = struct.unpack_from("<iiIII", data, offset + 4)
        header = 28
    else:
        fail(f"no Mach-O header at {offset}")
    at = offset + header
    if ncmds > MAX_COMMANDS or at + sizeofcmds > offset + size:
        fail("the load commands don't fit the slice")
    segments = []
    signature_at = None
    for _ in range(ncmds):
        cmd, cmdsize = struct.unpack_from("<II", data, at)
        if cmdsize < 8 or at + cmdsize > offset + size:
            fail("a load command runs past the slice")
        if cmd == LC_SEGMENT_64:
            name = data[at + 8:at + 24].rstrip(b"\0").decode("ascii", "replace")
            fileoff, filesize = struct.unpack_from("<QQ", data, at + 40)
            segments.append((name, fileoff, filesize))
        elif cmd == LC_SEGMENT:
            name = data[at + 8:at + 24].rstrip(b"\0").decode("ascii", "replace")
            fileoff, filesize = struct.unpack_from("<II", data, at + 32)
            segments.append((name, fileoff, filesize))
        elif cmd == LC_CODE_SIGNATURE:
            (signature_at,) = struct.unpack_from("<I", data, at + 8)
        at += cmdsize
    digest = hashlib.sha256()
    for name, fileoff, filesize in segments:
        end = fileoff + filesize
        if name == "__LINKEDIT" and signature_at is not None:
            end = min(end, signature_at)
        if name == "__TEXT" and fileoff == 0:
            fileoff = header + sizeofcmds
        if offset + end > offset + size:
            fail(f"segment {name} runs past the slice")
        digest.update(name.encode())
        digest.update(data[offset + fileoff:offset + end])
    return f"{cputype}:{cpusubtype & 0xFFFFFF} {digest.hexdigest()}"


def main(argv):
    if len(argv) != 1:
        print(__doc__, file=sys.stderr)
        sys.exit(64)
    try:
        with open(argv[0], "rb") as handle:
            data = handle.read()
    except OSError as problem:
        fail(f"couldn't read it: {problem}")
    if len(data) < 8:
        fail("too short to be a Mach-O")
    (magic,) = struct.unpack_from(">I", data, 0)
    if magic in (FAT_MAGIC, FAT_MAGIC_64):
        (count,) = struct.unpack_from(">I", data, 4)
        if count > 16:
            fail("too many architectures")
        width = 20 if magic == FAT_MAGIC else 32
        for n in range(count):
            at = 8 + n * width
            if magic == FAT_MAGIC:
                _, _, slice_offset, slice_size, _ = struct.unpack_from(">iiIII", data, at)
            else:
                _, _, slice_offset, slice_size, _, _ = struct.unpack_from(">iiQQII", data, at)
            print(slice_digest(data, slice_offset, slice_size))
    else:
        print(slice_digest(data, 0, len(data)))


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except struct.error as problem:
        fail(f"cut short: {problem}")
