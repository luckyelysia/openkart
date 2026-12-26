"""Run from the repository root with one or more LABEL=Data-directory arguments."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest


def binaries():
    with tempfile.TemporaryDirectory(dir="/tmp") as scratch:
        build = subprocess.check_output(
            ["cargo", "test", "--locked", "--lib", "--no-run", "--message-format=json-render-diagnostics",
             "-p", "openkart-direct", "-p", "openkart-race-host"],
            env=dict(os.environ, OPENKART_GHOST_DIR=scratch), stderr=subprocess.PIPE, text=True)
    result = {}
    for line in build.splitlines():
        msg = json.loads(line)
        if msg.get("executable") and msg["profile"]["test"]:
            result[msg["target"]["name"]] = msg["executable"]
    return result["openkart_direct"], result["openkart_race_host"]


DIRECT = "room::native::tests::item_continuity_cell"
HOST = "world_session::authority::m4c_tests::item_continuity_breakpoints"
LOCK_NA = re.compile(r"lock N/A item\.rho definitions=(36|56|68|76) slotLock=absent")


def check_output(result, test, count, team):
    # Never copy raw diagnostics into the report. Errors can include local paths.
    lines = result.stdout.splitlines()
    summaries = [line for line in lines if line.startswith("test result:")]
    ok = (result.returncode == 0 and lines.count("running 1 test") == 1
          and lines.count(f"test {test} ... ok") == 1 and len(summaries) == 1
          and summaries[0].startswith("test result: ok. 1 passed; 0 failed; 0 ignored; "))
    evidence = []
    if test == DIRECT:
        verified = [line for line in lines if line.startswith("verified ")]
        ok &= verified == ["verified steps=601 pickup=188"]
        if ok:
            evidence.extend(verified)
    else:
        evidence.extend(line for line in lines if line in (
            "registered burst1 #1", "registered cotton1 #11", "practice0 unregistered param=absent"))
        points = []
        lock_sources = []
        for line in lines:
            if line in ("fixture lock outside draw pool", "team lock in draw pool") or LOCK_NA.fullmatch(line):
                lock_sources.append(line)
                evidence.append(line)
            elif line.startswith("lock N/A"):
                ok = False
            elif line.startswith("observed "):
                match = re.fullmatch(r"observed (flight|control|gift|lock) step=([1-9][0-9]*) seat=([1-8])", line)
                if match and int(match[3]) <= count:
                    points.append(match[1])
                    evidence.append(line)
                else:
                    ok = False
        expected = ["flight", "control", "gift"]
        if len(lock_sources) == 1 and LOCK_NA.fullmatch(lock_sources[0]):
            ok &= points == expected
        else:
            ok &= points == expected + ["lock"]
            ok &= lock_sources == ["team lock in draw pool" if team else "fixture lock outside draw pool"]
    if not ok:
        reason = "test or evidence failed"
        if "missing kart item identity" in result.stdout:
            reason = "missing kart item identity"
        elif ('Error: "missing slotLock definition"' in lines
              or "missing slotLock definition" in lines
              or "slotLock: missing story resource" in result.stdout):
            reason = "missing slotLock definition"
        elif result.returncode:
            reason = f"check OPENKART_TEST_DATA and OPENKART_TEST_KART (exit {result.returncode})"
        evidence.append(f"FAILED ({reason})")
        print(f"{test}: {reason}", file=sys.stderr)
    return ok, ", ".join(evidence)


def run(binary, test, env):
    with tempfile.TemporaryDirectory(dir="/tmp") as scratch:
        result = subprocess.run(
            [binary, "--exact", test, "--ignored", "--nocapture"],
            env=dict(env, OPENKART_GHOST_DIR=scratch),
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    return check_output(result, test, int(env["OPENKART_TEST_SEATS"]), env["OPENKART_TEST_TEAM"] == "1")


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
        if not sep or not re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_.-]*", label) or not path:
            parser.error("expected LABEL=PATH")
        env = dict(os.environ, OPENKART_TEST_DATA=str(Path(path).resolve()),
                   OPENKART_TEST_KART=args.kart)
        env.pop("OPENKART_TEST_L1", None)
        if args.l1:
            env["OPENKART_TEST_L1"] = "1"
        for team in (0, 1):
            for count in (2, 8):
                env.update(OPENKART_TEST_TEAM=str(team), OPENKART_TEST_SEATS=str(count))
                ok, replay = run(direct, DIRECT, env)
                complete, points = run(host, HOST, env)
                failed |= not (ok and complete)
                print(label, ("solo", "team")[team], count, replay, points, sep="\t", flush=True)
    return int(failed)


class ReportTests(unittest.TestCase):
    def test_failed_host_does_not_print_path(self):
        from io import StringIO
        from unittest.mock import patch

        path = "/tmp/private/pack"
        direct = subprocess.CompletedProcess([], 0, (
            f"running 1 test\nverified steps=601 pickup=188\ntest {DIRECT} ... ok\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 filtered out\n"))
        host = subprocess.CompletedProcess([], 101, f"lock N/A {path}\n")
        output = StringIO()
        with patch.dict(globals(), binaries=lambda: ("direct", "host")), \
                patch.object(subprocess, "run", side_effect=[direct, host] * 4), \
                patch.object(sys, "argv", ["item_continuity.py", "--kart", "burst1", "219=/tmp"]), \
                patch.object(sys, "stdout", output), patch.object(sys, "stderr", output):
            self.assertEqual(main(), 1)
        self.assertIn("exit 101", output.getvalue())
        self.assertNotIn(path, output.getvalue())


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, subprocess.CalledProcessError, KeyError, ValueError):
        sys.exit("Unable to build or run the continuity tests. Check cargo and OPENKART_TEST_DATA.")
