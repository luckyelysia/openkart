"""Check fixture features on independently resolved normal and build edges."""

import argparse
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PRODUCTION = (("openkart-cli", None), ("openkart-cli", "capture"), ("openkart-rl-ffi", None))
CONTROL = ("openkart-cli", "fixture-injection")
FORBIDDEN = {"fixture-injection", "capture-fixtures", "test-fixtures"}


def fixture_features(package, feature):
    command = ["cargo", "tree", "--locked", "-p", package]
    if feature:
        command.extend(["--features", feature])
    command.extend(["-e", "normal,build", "--prefix", "none", "--format", "{p}|{f}"])
    try:
        result = subprocess.run(command, cwd=ROOT, capture_output=True, encoding="utf-8", check=True)
    except (OSError, subprocess.CalledProcessError, UnicodeError):
        raise ValueError("cargo tree failed") from None

    enabled = {}
    for line in result.stdout.splitlines():
        if not line.startswith("openkart-"):
            continue
        node, separator, features = line.rpartition("|")
        if not separator:
            raise ValueError("invalid cargo tree output")
        name = node.split()[0]
        # Cargo may repeat a node with a trailing (*) or a different feature set.
        names = features.rstrip().removesuffix("(*)").split(",")
        enabled.setdefault(name, set()).update(item.strip() for item in names)
    if package not in enabled or (feature and feature not in enabled[package]):
        raise ValueError("missing requested package or feature")
    return {(name, flag) for name, flags in enabled.items() for flag in flags & FORBIDDEN}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--positive-control", action="store_true")
    control = parser.parse_args(argv).positive_control
    graphs = (CONTROL,) if control else PRODUCTION
    failed = False
    for package, feature in graphs:
        label = f"{package} ({feature or 'default'})"
        try:
            found = fixture_features(package, feature)
        except ValueError as error:
            print(f"{label}: {error}", file=sys.stderr)
            failed = True
            continue
        if control:
            for name in ("openkart-cli", "openkart-runtime", "openkart-race-host"):
                if (name, "fixture-injection") not in found:
                    print(f"{label}: missing {name}/fixture-injection", file=sys.stderr)
                    failed = True
        else:
            for name, flag in sorted(found):
                print(f"{label}: unexpected {name}/{flag}", file=sys.stderr)
                failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
