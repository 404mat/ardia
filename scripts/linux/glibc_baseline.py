import pathlib
import re
import struct
import sys

GLIBC_BASELINE = (2, 28)
SHT_GNU_VERNEED = 0x6ffffffe
_NUMERIC = re.compile(r'GLIBC_(\d+)\.(\d+)(?:\.(\d+))?')


def _text(data, offset):
    end = data.index(b'\x00', offset)
    return data[offset:end].decode('ascii', 'replace')


def version_needs(path):
    data = pathlib.Path(path).read_bytes()
    if data[:4] != b'\x7fELF' or len(data) < 64 or data[4] != 2 or data[5] != 1:
        raise ValueError(f'{path} is not a 64-bit little-endian ELF file')
    shoff, = struct.unpack_from('<Q', data, 0x28)
    shentsize, shnum = struct.unpack_from('<HH', data, 0x3a)
    if shnum == 0:
        raise ValueError(f'{path} has no section headers, so its glibc needs cannot be read')
    try:
        return list(_needs(data, shoff, shentsize, shnum))
    except (struct.error, IndexError, ValueError) as problem:
        raise ValueError(f'{path} has a malformed ELF version table') from problem


def _needs(data, shoff, shentsize, shnum):
    sections = [struct.unpack_from('<IIQQQQIIQQ', data, shoff + index * shentsize) for index in range(shnum)]
    for _, kind, _, _, offset, _, link, count, _, _ in sections:
        if kind != SHT_GNU_VERNEED:
            continue
        strings = sections[link][4]
        entry = offset
        for _ in range(count):
            _, aux_count, file_name, aux, following = struct.unpack_from('<HHIII', data, entry)
            library = _text(data, strings + file_name)
            at = entry + aux
            for _ in range(aux_count):
                _, _, _, name, aux_following = struct.unpack_from('<IHHII', data, at)
                yield library, _text(data, strings + name)
                at += aux_following
            entry += following


def dotted(version):
    return '.'.join(str(part) for part in version)


def required_glibc(path):
    versions = []
    for _, name in version_needs(path):
        if not name.startswith('GLIBC_'):
            continue
        numeric = _NUMERIC.fullmatch(name)
        if numeric is None:
            raise ValueError(f'{path} needs {name}, which glibc {dotted(GLIBC_BASELINE)} does not provide: '
                             f'build it with scripts/linux/build-gpui.sh')
        versions.append(tuple(int(part) for part in numeric.groups() if part is not None))
    return max(versions, default=None)


def check(path, baseline=GLIBC_BASELINE):
    needed = required_glibc(path)
    if needed is not None and needed > baseline:
        raise ValueError(f'{path} needs glibc {dotted(needed)}, newer than the {dotted(baseline)} the Linux packages '
                         f'promise (RHEL 9 has 2.34): build it with scripts/linux/build-gpui.sh')


if __name__ == '__main__':
    if len(sys.argv) < 2 or sys.argv[1] in ('-h', '--help'):
        print(f'usage: glibc_baseline.py <ELF file>...\n\nFails when a file needs a glibc newer than {dotted(GLIBC_BASELINE)} '
              f'or any glibc version tag that is not a plain GLIBC_X.Y.',
              file=sys.stderr if len(sys.argv) < 2 else sys.stdout)
        sys.exit(64 if len(sys.argv) < 2 else 0)
    try:
        for name in sys.argv[1:]:
            check(name)
    except ValueError as problem:
        print(f'glibc_baseline.py: {problem}', file=sys.stderr)
        sys.exit(1)
