import pathlib
import re
import sys

GLIBC_BASELINE = (2, 28)
_REQUIRED = re.compile(rb'GLIBC_(\d+)\.(\d+)(?:\.(\d+))?\x00')


def required_glibc(path):
    versions = [tuple(int(part) for part in match.groups() if part is not None)
                for match in _REQUIRED.finditer(pathlib.Path(path).read_bytes())]
    return max(versions, default=None)


def dotted(version):
    return '.'.join(str(part) for part in version)


def check(path, baseline=GLIBC_BASELINE):
    needed = required_glibc(path)
    if needed is not None and needed > baseline:
        raise ValueError(f'{path} needs glibc {dotted(needed)}, newer than the {dotted(baseline)} the Linux packages '
                         f'promise (RHEL 9 has 2.34): build it with scripts/linux/build-gpui.sh')


if __name__ == '__main__':
    if len(sys.argv) < 2 or sys.argv[1] in ('-h', '--help'):
        print(f'usage: glibc_baseline.py <ELF file>...\n\nFails when a file needs a glibc newer than {dotted(GLIBC_BASELINE)}.',
              file=sys.stderr if len(sys.argv) < 2 else sys.stdout)
        sys.exit(64 if len(sys.argv) < 2 else 0)
    try:
        for name in sys.argv[1:]:
            check(name)
    except ValueError as problem:
        print(f'glibc_baseline.py: {problem}', file=sys.stderr)
        sys.exit(1)
