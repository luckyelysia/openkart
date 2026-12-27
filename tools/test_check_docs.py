"""Check generated command diagnostics without invoking a real CLI."""

import json
import tempfile
import unittest
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
from unittest.mock import patch

spec = spec_from_file_location("check_docs", Path(__file__).with_name("check-docs.py"))
docs = module_from_spec(spec)
spec.loader.exec_module(docs)


def section(name, *flags):
    return f"## `openkart {name}`\n**Usage:** `openkart {name}`\n" + "".join(
        f"* `{flag}`\n" for flag in flags
    )


class CheckDocsTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(patch.object(docs, "ROOT", self.root))
        self.enterContext(patch.object(docs.subprocess, "check_output", self.cli))
        self.reference = self.root / "docs/cli/commands.md"
        self.reference.parent.mkdir(parents=True)
        self.flags = {"run": ["--json", "-v"], "share.make": ["--json"]}
        self.help = {
            ("run",): ["--dry-run", *docs.ROOM_FLAGS],
            ("session",): ["--local-player"],
            ("share", "make"): [],
        }

    def cli(self, argv, text=False):
        self.assertEqual(argv[0], "mock")
        if argv[-1] == "--help":
            self.assertTrue(text)
            return "".join(f"  {flag}\n" for flag in self.help[tuple(argv[1:-1])])
        if argv[1:] == ["schema"]:
            return json.dumps({"commands": [{"path": path} for path in self.flags]}).encode()
        self.assertEqual(argv[1:3], ["schema", "--command"])
        return json.dumps({"flags": [{"name": flag} for flag in self.flags[argv[3]]]}).encode()

    def check(self, markdown):
        self.reference.write_text(markdown, encoding="utf-8")
        return list(docs.check_options("mock"))

    def test_shared_flag_is_valid(self):
        self.assertEqual(self.check(section("run", "--json") + section("share make", "--json")), [])

    def test_duplicates_even_when_sets_match(self):
        repeated = section("share make", "--json") * 2
        errors = self.check(repeated + section("run", "--json", "--json"))
        self.assertEqual(errors, [
            "Duplicate command heading: openkart share make (2 occurrences)",
            "Duplicate option for openkart run: --json (2 occurrences)",
        ])

    def test_sorted_differences_skip_unknown_commands(self):
        self.flags["run"].extend(["--track", "--kart"])
        self.flags.update({"tune": [], "list": []})
        errors = self.check(
            section("z") + section("share make", "--wrong") + section("a")
            + section("run", "--z", "--json", "--a", "--json", "--json")
        )
        self.assertEqual(errors, [
            "Missing command heading: openkart list",
            "Missing command heading: openkart tune",
            "Extra command heading: openkart a",
            "Extra command heading: openkart z",
            "Duplicate option for openkart run: --json (3 occurrences)",
            "Missing option for openkart run: --kart",
            "Missing option for openkart run: --track",
            "Extra option for openkart run: --a",
            "Extra option for openkart run: --z",
            "Missing option for openkart share make: --json",
            "Extra option for openkart share make: --wrong",
        ])

    def test_visibility_usage_and_navigation(self):
        self.help[("session",)].append("--dry-run")
        markdown = "## `openkart run`\n* `--json`\n" + section("share make", "--json")
        self.reference.write_text(markdown, encoding="utf-8")
        for name in ("README.md", "README.zh-CN.md"):
            (self.root / "docs" / name).touch()
        skills = self.root / "crates/cli/skills/openkart"
        skills.mkdir(parents=True)
        for name in ("z.md", "a.md"):
            (skills / name).write_text("[broken](missing.md)")
        self.enterContext(patch.object(docs, "GUIDES", ()))
        self.enterContext(patch.object(docs, "check_workspace", return_value=[]))
        with self.assertRaises(SystemExit) as error:
            docs.main("mock")
        self.assertEqual(str(error.exception).splitlines(), [
            f"{skills.relative_to(self.root) / name} links to a missing target missing.md"
            for name in ("a.md", "z.md")
        ] + [
            f"Unreachable from the documentation index: {self.reference.relative_to(self.root)}",
            "Check --dry-run visibility in session --help",
            "Incorrect usage for openkart run",
        ])


if __name__ == "__main__":
    unittest.main()
