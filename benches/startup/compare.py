#!/usr/bin/env python3
"""Compares JSON results from the startup benchmark. The first file is the baseline.

usage: compare.py [--phase total] [--metric instructions|ms|allocations] base.json new.json...
"""
import argparse
import json
from pathlib import Path


def load(path):
    rows = json.loads(Path(path).read_text())
    return {(row["case"], row["phase"]): row for row in rows}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--phase", help="only this phase")
    parser.add_argument("--metric", default="instructions")
    parser.add_argument("files", nargs="+")
    args = parser.parse_args()

    base, *others = [load(path) for path in args.files]
    names = [Path(path).stem for path in args.files]
    scale = {"instructions": 1e6, "allocations": 1e3}.get(args.metric, 1)
    unit = {"instructions": "Minstr", "allocations": "thousands"}.get(args.metric, "ms")
    print(f"{args.metric} in {unit}")
    print(f"{'case':<18} {'phase':<8}" + "".join(f"{name[:18]:>20}" for name in names))

    for (case, phase), row in base.items():
        if phase == "bytecode":
            for name, other in zip(names[1:], others):
                new = other.get((case, phase))
                if new and new["hash"] != row["hash"]:
                    print(f"{case:<18} BYTECODE DIFFERS in {name}")
            continue
        if args.phase and phase != args.phase:
            continue
        line = f"{case:<18} {phase:<8}{row[args.metric] / scale:>20.2f}"
        for other in others:
            new = other.get((case, phase))
            if new is None:
                line += f"{'-':>20}"
                continue
            ratio = row[args.metric] / max(new[args.metric], 1e-9)
            line += f"{new[args.metric] / scale:>11.2f} ({ratio:5.2f}x)"
        print(line)


if __name__ == "__main__":
    main()
