#!/usr/bin/env python3
import argparse
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument('--output', type=Path, required=True)
args = parser.parse_args()
args.output.parent.mkdir(parents=True, exist_ok=True)
args.output.write_text('#pragma once\nnamespace ardia { inline constexpr char kArdiaLinuxPageScript[] = ""; }\n')
