"""Exercise the item checker with synthetic, single-binary libtest output."""

import importlib.util
import io
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import Mock, patch

spec = importlib.util.spec_from_file_location("checker", Path(__file__).with_name("check-item-mode.py"))
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)

spec = importlib.util.spec_from_file_location("matrix", Path(__file__).parent / "item_matrix/matrix.py")
matrix = importlib.util.module_from_spec(spec)
spec.loader.exec_module(matrix)

HOST, ENGINE, DIRECT = "openkart-race-host", "openkart-race-engine", "openkart-direct"
NATIVE = "room::native::tests::"
DIRECT_CASES = [
    NATIVE + "shared_rider_defaults_and_recording_round_trip",
    NATIVE + "shared_rider_changes_authoritative_pickup_and_admission",
    NATIVE + "omitted_box_list_uses_course_markers_and_keeps_item_play_enabled",
    NATIVE + "item_room_transfers_authoritative_view_with_track_markers",
    NATIVE + "native_client_and_automatic_driver_agree_through_team_settlement",
    "room::m6::m7_m6_faults",
]


def output(names):
    lines = "".join(f"test {name} ... ok\n" for name in names)
    return lines + f"test result: ok. {len(names)} passed; 0 failed; 0 ignored;\n"


class ItemCheck(unittest.TestCase):
    def setUp(self):
        self.runs = {
            HOST: checker.REQUIRED_P3563 + checker.REQUIRED_CROSS_PACK,
            ENGINE: checker.REQUIRED_FULL_EXTRA.copy(),
            DIRECT: DIRECT_CASES.copy(),
        }

    def check(self, full=True, failed=None):
        def launch(command, **kwargs):
            self.assertIn("--locked", command)
            package = command[command.index("-p") + 1]
            skips = [command[i + 1] for i, x in enumerate(command) if x == "--skip"]
            self.assertEqual(skips, [] if full else checker.REQUIRED_CROSS_PACK)
            if package == HOST:
                Path(kwargs["env"]["OPENKART_ITEM_REPORT"]).write_text(
                    '{"levels": 1, "items": [], "authoredModelColumns": 1}'
                )
            text = output(self.runs[package])
            if package == failed:
                text = "test broken ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored;"
            return Mock(stdout=text, returncode=int(package == failed))

        with tempfile.TemporaryDirectory() as folder, redirect_stdout(io.StringIO()) as log:
            (Path(folder) / "aaa.pk").touch()
            env = {f"OPENKART_TEST_P{v}_DATA": folder for v in (872, 1141, 1243, 1616, 2626)}
            argv = ["checker", folder] + (["--full"] if full else [])
            with patch.object(checker, "ROOT", Path(folder)), patch.dict(checker.os.environ, env), \
                    patch.object(sys, "argv", argv), patch.object(checker, "subprocess", run=launch):
                checker.main()
            return log.getvalue()

    def test_full_and_single(self):
        self.assertIn("32/32 tests passed", self.check())
        self.runs[HOST] = checker.REQUIRED_P3563
        self.assertIn("12/12 tests passed", self.check(full=False))

    def test_matrix_full_requires_direct(self):
        full = matrix.requirements("full")
        self.assertEqual(len(full), 32)
        self.assertEqual(full, matrix.requirements("cross") + checker.REQUIRED_FULL_EXTRA + DIRECT_CASES)
        with patch.object(checker, "REQUIRED_DIRECT", DIRECT_CASES[:-1]):
            with self.assertRaisesRegex(ValueError, "full required test list"):
                matrix.verify_oracle(matrix.load(), checker_module=checker)

    def test_each_direct_case_required_in_direct(self):
        for name in DIRECT_CASES:
            with self.subTest(name=name), self.assertRaisesRegex(RuntimeError, f"{DIRECT}: {name}"):
                self.runs[DIRECT] = [case for case in DIRECT_CASES if case != name]
                self.runs[ENGINE] = checker.REQUIRED_FULL_EXTRA + [name]
                self.check()

    def test_one_direct_pass_is_insufficient(self):
        self.runs[DIRECT] = DIRECT_CASES[:1]
        self.assertRaisesRegex(RuntimeError, "openkart-direct: room::m6::m7_m6_faults", self.check)

    def test_cross_package_duplicate(self):
        self.runs[HOST].append(DIRECT_CASES[0])
        self.assertRaisesRegex(RuntimeError, "duplicate test", self.check)

    def test_failure_summary(self):
        with self.assertRaisesRegex(SystemExit, "openkart-direct: broken .*26/27 tests passed"):
            self.check(failed=DIRECT)

    def test_interleaved_and_ignored(self):
        text = ("test first ... log\nmore logs\nok\ntest second ... ignored, needs data\n"
                "test result: ok. 1 passed; 0 failed; 1 ignored;")
        self.assertEqual(checker.parse_test_output(text), ({"first": "ok", "second": "ignored"}, 1, 0, 1))

    def test_invalid_results(self):
        text = output(["a"])
        for invalid in ("test a ... ok\n" + text, text.replace("1 passed", "2 passed"),
                        text.replace("result: ok", "result: FAILED"), text + output([])):
            self.assertRaises(RuntimeError, checker.parse_test_output, invalid)


class MatrixOracle(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.doc = matrix.load()
        cls.source = (Path(__file__).resolve().parents[1] / "crates/rules/src/race_items/identity.rs").read_text()

    def verify(self, source):
        return matrix.verify_oracle(self.doc, source, checker)

    def test_as12_raw_example_cannot_supply_definitions(self):
        with self.assertRaisesRegex(ValueError, "items! invocation must appear exactly once"):
            self.verify('const EXAMPLE: &str = r###"' + self.source + '"###;')

    def test_as12_label_does_not_duplicate_invocation(self):
        self.assertEqual(self.verify('const LABEL: &str = "items! {";\n' + self.source),
                         self.verify(self.source))

    def test_as12_literals_and_comments_do_not_change_boundaries(self):
        examples = r"""
            const QUOTE: char = '"';
            const ESCAPE: char = '\'';
            const CLOSE: u8 = b'}';
            const TEXT: &str = "\" pub fn parse(name: &str) //";
            const BYTES: &[u8] = b"pub fn slot_icon(name: &str) /*";
            const RAW: &[u8] = br##""# macro_rules! items {"##;
            const MULTILINE: &str = r#"
} pub const fn slot_id(self)"#;
            /* } /* items! { */ } */ // items! {
        """
        source = self.source.replace("impl Item {", "impl Item {" + examples, 1)
        source = source.replace('"shield"', '/* } */ "shield"').replace('"ghost" =>', '"ghost" /* { */ =>')
        self.assertEqual(self.verify(source), self.verify(self.source))

    def test_shared_icon_cannot_merge_distinct_items(self):
        with self.assertRaisesRegex(ValueError, "item IDs"):
            self.verify(self.source.replace('"cokeRocketWorldCup", 39', '"cokeRocketWorldCup", 30'))
        with self.assertRaisesRegex(ValueError, "shared cola rocket icon"):
            self.verify(self.source.replace("Self::CokeRocket.item_id()", "Self::Rocket.item_id()"))

    def test_as12_real_duplicates_still_fail(self):
        for duplicate in ("items! {}", "macro_rules! items {}", "pub fn parse(name: &str) {}",
                          "pub const fn slot_id(self) {}", "pub fn slot_icon(name: &str) {}"):
            with self.subTest(duplicate=duplicate), self.assertRaisesRegex(ValueError, "exactly once"):
                self.verify(self.source + "\n" + duplicate)


if __name__ == "__main__":
    unittest.main()
