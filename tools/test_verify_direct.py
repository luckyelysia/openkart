"""Offline checks for the Direct acceptance driver."""

import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


DIRECT = (
    "room::m6::event", "room::display::frame", "room::record::save", "room::native::tests::frame",
    "room::soak::room_deadlines_do_not_average_away_a_slow_room", "wal::tests::m5_wal_restart",
    "room::tests::spectator_never_inherits_a_driver_input_stream",
    "room::tests::m5_spectator_cannot_drive", "room::soak::m5_room_isolation", "room::soak::m5_100_races",
)
HOST = ("world_session::lap", "host::session::inputs::tick", "tests::performance_build_completes_a_lap")
DESKTOP = (
    "world_session::authority::m2_authority::display_resolves_course_markers_before_comparing_layout",
    "world_session::m2_checkpoint::direct_results_keep_each_drivers_fastest_completed_lap",
)

FAKE_CARGO = """#!/bin/sh
set -eu
echo "$*" >> calls
case " $* " in
    *" --list "*)
        case "$*" in
            "test --locked --release -p openkart-rl --test pack -- --ignored "*) suite=pack ;;
            "test --locked --release -p openkart-direct --lib -- --include-ignored "*) suite=direct ;;
            "test --locked --release -p openkart-race-host --lib -- --include-ignored "*) suite=host ;;
            "test --locked --release -p openkart-race-host --features desktop --lib -- --ignored --exact "*) suite=desktop ;;
            *) exit 91 ;;
        esac
        cat "$suite"
        echo "diagnostic only: test"
        echo "unrelated: benchmark"
        echo "0 tests, 1 benchmark"
        exit "$LIST_STATUS" ;;
    *" --no-run "*|*" build "*) exit 0 ;;
    *" --test-threads=1 "*) echo "$*" >> runs ;;
    *) exit 92 ;;
esac
case "$*" in *capacity*) echo "CAP accepted_rooms=2 ok" ;; esac
exit "$RUN_STATUS"
"""


class VerifyDirectTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "tools").mkdir()
        shutil.copy(Path(__file__).with_name("verify-direct.sh"), self.root / "tools")
        (self.root / "aaa.pk").touch()
        (self.root / "tmp").mkdir()
        self.env = dict(os.environ, PATH=temp.name + os.pathsep + os.environ["PATH"],
                        TMPDIR=str(self.root / "tmp"), OPENKART_TEST_P3563_DATA=temp.name,
                        OPENKART_MIN_ROOMS="1", PYTHONOPTIMIZE="", REAL_PYTHON=sys.executable,
                        LIST_STATUS="0", RUN_STATUS="0")
        for name, script in {
            "git": "#!/bin/sh\n", "rustc": "#!/bin/sh\n", "cargo": FAKE_CARGO,
            "python3": '#!/bin/sh\nif [ "$1" = -c ]; then exec "$REAL_PYTHON" "$@"; fi\n',
        }.items():
            path = self.root / name
            path.write_text(script)
            path.chmod(0o755)
        self.suites = dict(pack=("replay",), direct=DIRECT, host=HOST, desktop=DESKTOP)

    def verify(self, expected, *args, **env):
        for suite, names in self.suites.items():
            (self.root / suite).write_text("".join(f"{name}: test\n" for name in names))
        (self.root / "calls").write_text("")
        (self.root / "runs").write_text("")
        result = subprocess.run(["bash", "tools/verify-direct.sh", *args], cwd=self.root,
                                env={**self.env, **env}, capture_output=True, text=True, timeout=20)
        self.assertEqual(result.returncode, expected, result.stderr)
        self.assertEqual(list((self.root / "tmp").iterdir()), [])
        self.runs = (self.root / "runs").read_text().splitlines()
        self.calls = (self.root / "calls").read_text()
        return result.stderr

    def test_each_filter_is_required_in_its_package(self):
        for suite, other in (("direct", "host"), ("host", "direct")):
            for missing in self.suites[suite]:
                with self.subTest(missing=missing):
                    self.suites[suite] = tuple(n for n in self.suites[suite] if n != missing)
                    self.suites[other] += (missing,)
                    self.assertIn("Missing Direct acceptance test", self.verify(1))
                    self.assertEqual(len(self.runs), 1)
                    self.suites.update(direct=DIRECT, host=HOST)

    def test_desktop_requires_both_exact_ignored_names(self):
        for missing in DESKTOP:
            with self.subTest(missing=missing):
                self.suites["desktop"] = tuple(n + "_other" if n == missing else n for n in DESKTOP)
                self.assertIn(missing, self.verify(1))
                self.assertEqual(len(self.runs), 2)

    def test_empty_pack(self):
        self.suites["pack"] = ()
        self.assertIn("openkart-rl", self.verify(1))
        self.assertFalse(self.runs)

    def test_cargo_status_is_preserved(self):
        self.verify(17, LIST_STATUS="17")
        self.assertFalse(self.runs)
        self.verify(19, RUN_STATUS="19")
        self.assertEqual(len(self.runs), 1)

    def test_full_run(self):
        self.verify(0)
        self.assertEqual(len(self.runs), 9)
        self.assertIn("--test pack -- --ignored", self.runs[0])
        self.assertIn("-p openkart-direct -p openkart-race-host --lib", self.runs[1])
        self.assertIn("--include-ignored", self.runs[1])
        filters = self.runs[1].split(" -- ")[1].split()
        for name in DIRECT + HOST:
            self.assertTrue(any(f in name for f in filters), name)
        self.assertIn("--features desktop --lib -- --ignored --exact", self.runs[2])
        for name in DESKTOP:
            self.assertIn(name, self.runs[2].split())
        self.assertEqual(sum("m5_capacity" in r for r in self.runs), 3)
        self.assertEqual(sum("m5_dynamic_capacity" in r for r in self.runs), 3)

    def test_optimized_python_only_allows_capacity(self):
        self.assertIn("assertions", self.verify(1, PYTHONOPTIMIZE="1"))
        self.assertFalse(self.calls)
        self.verify(0, "--capacity", PYTHONOPTIMIZE="1")
        self.assertNotIn("--list", self.calls)
        self.assertEqual(len(self.runs), 6)
