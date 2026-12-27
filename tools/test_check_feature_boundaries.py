"""Exercise feature checks using synthetic cargo tree output."""

import io
import runpy
import subprocess
import unittest
from contextlib import redirect_stderr
from pathlib import Path
from unittest.mock import patch

main = runpy.run_path(str(Path(__file__).with_name("check-feature-boundaries.py")))["main"]
CLI = "openkart-cli v1.0.0 (workspace with spaces/cli)|"
CAPTURE = CLI + "capture\nopenkart-runtime v1.0.0|capture\n"
FFI = "openkart-rl-ffi v1.0.0|"
CONTROL = (CLI + "capture,fixture-injection\n"
           "openkart-runtime v1.0.0|capture,fixture-injection\n"
           "openkart-race-host v1.0.0|desktop,fixture-injection (*)\n")


class FeatureBoundariesTest(unittest.TestCase):
    def check(self, outputs, expected=1, args=()):
        results = [subprocess.CompletedProcess([], 0, item) if isinstance(item, str) else item
                   for item in outputs]
        with patch("subprocess.run", side_effect=results) as run, redirect_stderr(io.StringIO()) as err:
            self.assertEqual(main(args), expected, err.getvalue())
        return err.getvalue(), [call.args[0] for call in run.call_args_list]

    def test_independent_trees_exclude_dev_edges(self):
        clean = CAPTURE + "external v1.0.0|test-fixtures\nopenkart-rules v1.0.0|test-fixtures-extra"
        errors, commands = self.check([CLI, clean, FFI], expected=0)
        self.assertEqual(errors, "")
        prefix = ["cargo", "tree", "--locked", "-p"]
        edges = ["-e", "normal,build", "--prefix", "none", "--format", "{p}|{f}"]
        self.assertEqual(commands, [
            prefix + ["openkart-cli"] + edges,
            prefix + ["openkart-cli", "--features", "capture"] + edges,
            prefix + ["openkart-rl-ffi"] + edges,
        ])

    def test_rejects_each_graph_and_collects_repeated_nodes(self):
        leak = "openkart-rules v1.0.0|default,test-fixtures (*)  \r\n"
        errors, _ = self.check([
            CLI + "fixture-injection",
            CAPTURE + "openkart-runtime v1.0.0|capture-fixtures (*)",
            FFI + "\r\n" + leak * 2 + "openkart-rules v1.0.0|default",
        ])
        self.assertEqual(errors.splitlines(), [
            "openkart-cli (default): unexpected openkart-cli/fixture-injection",
            "openkart-cli (capture): unexpected openkart-runtime/capture-fixtures",
            "openkart-rl-ffi (default): unexpected openkart-rules/test-fixtures",
        ])

    def test_missing_or_invalid_graph(self):
        for output in ("", FFI, "openkart-cli v1.0.0", CLI):
            with self.subTest(output=output):
                self.check([CLI, output, FFI])

    def test_failed_command_hides_cargo_output(self):
        for failure in (OSError("private"), subprocess.CalledProcessError(1, "private")):
            errors, _ = self.check([failure, CAPTURE, FFI])
            self.assertEqual(errors, "openkart-cli (default): cargo tree failed\n")

    def test_positive_control_requires_forwarding(self):
        args = ["--positive-control"]
        self.check([CONTROL], expected=0, args=args)
        errors, _ = self.check([CONTROL.split("openkart-race-host")[0]], args=args)
        self.assertIn("missing openkart-race-host/fixture-injection", errors)


if __name__ == "__main__":
    unittest.main()
