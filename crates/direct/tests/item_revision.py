"""Check saved direct item rooms using the CLI, operating only on temporary copies.

After building direct-server, pass a revision 50 room followed by one or more
revision 49 rooms from process.py. Use the same P3563 pack as the original runs.
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


def read_room(room, revision):
    recording = (room / "race.okr").read_bytes()
    journal = (room / "results.wal").read_bytes()
    record = json.loads(recording.split(b"\n", 1)[1])
    staged, commit = journal.splitlines(keepends=True)
    pending = json.loads(staged.split(b" ", 1)[1])
    assert record["race"] == pending["race"]
    assert record["agreement"] == pending["manifest"]
    assert record["agreement"]["rules"]["items"]["revision"] == revision
    assert commit == b"commit " + staged.split(b" ", 1)[0] + b"\n"
    return recording, journal, staged


def check(server, data, current, older):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)

        def run(flag, payload, reject=False, expected=None):
            path = root / ("race.okr" if flag == "--verify" else "results.wal")
            path.write_bytes(payload)
            args = [server, flag, path]
            if flag == "--verify":
                args.append(data)
            result = subprocess.run(
                args, capture_output=True, timeout=180,
                env={**os.environ, "OPENKART_GHOST_DIR": str(root / "ghost")},
            )
            assert path.read_bytes() == (payload if expected is None else expected), flag
            if reject:
                assert result.returncode != 0, flag
                assert b"Incompatible rules.items.revision" in result.stderr, result.stderr
                assert b"result=" not in result.stdout, result.stdout
            else:
                assert result.returncode == 0, result.stderr
                assert b"result=" in result.stdout
            return result.stdout

        recording, journal, staged = read_room(current, 50)
        verified = run("--verify", recording)
        assert run("--recover", journal) == verified
        assert run("--recover", staged, expected=journal) == verified
        print(current, "revision 50 playback and recovery OK")
        for room in older:
            recording, committed, staged = read_room(room, 49)
            run("--verify", recording, reject=True)
            for log in (staged, committed, journal + staged, committed + journal):
                run("--recover", log, reject=True)
            print(room, "revision 49 rejected without modification")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without Python optimization")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("current", type=Path)
    parser.add_argument("older", nargs="+", type=Path)
    parser.add_argument("--server", type=Path, default=Path("target/debug/direct-server"))
    args = parser.parse_args()
    check(args.server, os.environ["OPENKART_TEST_P3563_DATA"], args.current, args.older)
