"""Run from the repository root with one or more LABEL=Data-directory arguments."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def binaries():
    with tempfile.TemporaryDirectory(dir="/tmp") as scratch:
        build = subprocess.check_output(
            ["cargo", "test", "--locked", "--lib", "--no-run", "--message-format=json-render-diagnostics",
             "-p", "openkart-direct", "-p", "openkart-race-host"],
            env=dict(os.environ, OPENKART_GHOST_DIR=scratch), text=True)
    result = {}
    for line in build.splitlines():
        msg = json.loads(line)
        if msg.get("executable") and msg["profile"]["test"]:
            result[msg["target"]["name"]] = msg["executable"]
    return result["openkart_direct"], result["openkart_race_host"]


def run(binary, env):
    with tempfile.TemporaryDirectory(dir="/tmp") as scratch:
        result = subprocess.run(
            [binary, "item_continuity_", "--ignored", "--nocapture"],
            env=dict(env, OPENKART_GHOST_DIR=scratch),
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    evidence = re.findall(r"(?m)^(?:verified steps=|observed |fixture |Error: ).*", result.stdout)
    ok = result.returncode == 0 and "1 passed" in result.stdout and bool(evidence)
    if not ok:
        print(result.stdout, file=sys.stderr)
        evidence.append("FAILED")
    return ok, ", ".join(evidence)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("packs", nargs="+", metavar="LABEL=PATH")
    parser.add_argument("--kart", required=True)
    parser.add_argument("--l1", action="store_true", help="use L1 for host fixtures")
    args = parser.parse_args()
    direct, host = binaries()
    failed = False
    print("pack\tmode\tseats\tokr\tbreakpoints", flush=True)
    for pack in args.packs:
        label, sep, path = pack.partition("=")
        if not sep or not label or not path:
            parser.error("expected LABEL=PATH")
        env = dict(os.environ, OPENKART_TEST_DATA=str(Path(path).resolve()),
                   OPENKART_TEST_KART=args.kart)
        env.pop("OPENKART_TEST_L1", None)
        if args.l1:
            env["OPENKART_TEST_L1"] = "1"
        for team in (0, 1):
            for count in (2, 8):
                env.update(OPENKART_TEST_TEAM=str(team), OPENKART_TEST_SEATS=str(count))
                ok, replay = run(direct, env)
                complete, points = run(host, env)
                failed |= not (ok and complete)
                print(label, ("solo", "team")[team], count, replay, points, sep="\t", flush=True)
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
