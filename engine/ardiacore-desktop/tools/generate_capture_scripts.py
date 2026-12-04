#!/usr/bin/env python3
import argparse
import pathlib


ROOT = pathlib.Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
TARGET = REPO / 'crates/ardia-app/assets/capture/target.js'
GEOMETRY = ROOT / 'assets/capture_geometry.js'
OUTPUT = ROOT / 'src/ardia/desktop/generated/ac_desktop_capture_scripts.h'


def generated():
    target = TARGET.read_text().strip()
    geometry = GEOMETRY.read_text().strip()
    query = ('(expected, x, y, backing) => {\n'
             f'const geometry = {geometry};\n'
             'if (geometry() !== expected) return { stale: true };\n'
             'let blocks = null;\n'
             'const post = (name, text) => { if (name === "result") blocks = JSON.parse(text); };\n'
             f'({target})(x, y, backing);\n'
             'if (geometry() !== expected) return { stale: true };\n'
             'return { blocks };\n'
             '}')
    guard = 'ARDIA_DESKTOP_GENERATED_AC_DESKTOP_CAPTURE_SCRIPTS_H_'
    chunks = [f'#ifndef {guard}\n#define {guard}\n\nnamespace ardia::desktop_capture {{\n']
    for name, source in [('kGeometryScript', geometry), ('kBlockQueryScript', query)]:
        if ')ardia_capture"' in source:
            raise ValueError('capture script contains the C++ literal delimiter')
        chunks.append(f'\ninline constexpr char {name}[] = R"ardia_capture({source})ardia_capture";\n')
    return ''.join(chunks) + '\n}\n\n#endif\n'


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    text = generated()
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text() != text:
            parser.error('capture scripts are stale; run engine/ardiacore-desktop/tools/generate_capture_scripts.py')
    elif not OUTPUT.exists() or OUTPUT.read_text() != text:
        OUTPUT.parent.mkdir(parents=True, exist_ok=True)
        OUTPUT.write_text(text)


if __name__ == '__main__':
    main()
