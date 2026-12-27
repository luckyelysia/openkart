"""Exercise Ring splitting on disposable copies of the public example."""
from importlib.util import module_from_spec, spec_from_file_location
import json
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

spec = spec_from_file_location("leaves", Path(__file__).with_name("content-test-leaves.py"))
leaves = module_from_spec(spec)
spec.loader.exec_module(leaves)


def snapshot(root):
    return {p.relative_to(root): p.read_bytes() if p.is_file() else None for p in root.rglob("*")}


class SplitTest(unittest.TestCase):
    def setUp(self):
        example = Path(__file__).resolve().parents[1] / "docs/content-v1/example"
        self.root = Path(self.enterContext(TemporaryDirectory()))
        shutil.copytree(example, self.root, dirs_exist_ok=True)
        self.manifest = self.root / "meta/package.json"
        self.original = json.loads(self.manifest.read_bytes())
        self.deps = self.root / "deps"

    def check_split(self):
        expected = snapshot(self.root)
        leaves.split(self.root)
        pins = []
        expected[Path("deps")] = None
        for kind, owner in (("karts", "example.vehicle"), ("characters", "example.rider")):
            leaf = Path("deps") / owner
            doc = dict(self.original, id=owner, tracks=[], karts=[], characters=[])
            doc[kind] = self.original[kind]
            expected[leaf] = expected[leaf / "meta"] = None
            expected[leaf / "meta/package.json"] = json.dumps(doc).encode()
            for path in list(expected):
                if path.parts[0] == kind:
                    expected[leaf / path] = expected.pop(path)
            pins.append(dict(id=owner, version=doc["version"], sha256=leaves.digest(self.root / leaf)))
        track = dict(self.original, karts=[], characters=[], dependencies=pins)
        expected[Path("meta/package.json")] = json.dumps(track).encode()
        self.assertEqual(snapshot(self.root), expected)

    def check_failure(self, fault):
        before = snapshot(self.root)
        with fault, self.assertRaisesRegex(OSError, "injected"):
            leaves.split(self.root)
        self.assertEqual(snapshot(self.root), before)
        self.check_split()

    def check_rename_failure(self, fail):
        rename = Path.rename

        def fail_second(source, target):
            if fail in (source, target):
                raise OSError("injected")
            return rename(source, target)

        self.check_failure(patch.object(Path, "rename", fail_second))

    def test_second_move(self):
        self.check_rename_failure(self.root / "characters")

    def test_second_publish(self):
        self.check_rename_failure(self.deps / "example.rider")

    def test_second_digest(self):
        self.check_failure(patch.object(leaves, "digest", side_effect=["first", OSError("injected")]))

    def test_final_replace_preserves_existing_deps(self):
        self.deps.mkdir()
        other = self.deps / "keep"
        other.write_bytes(b"caller")
        self.check_failure(patch.object(Path, "replace", side_effect=OSError("injected")))
        self.assertEqual(other.read_bytes(), b"caller")

    def check_preflight(self):
        before = snapshot(self.root)
        with patch.object(leaves, "mkdtemp") as stage, self.assertRaises((ValueError, OSError)):
            leaves.split(self.root)
        stage.assert_not_called()
        self.assertEqual(snapshot(self.root), before)

    def test_missing_second_source(self):
        shutil.rmtree(self.root / "characters")
        self.check_preflight()

    def test_second_target_exists(self):
        (self.deps / "example.rider").mkdir(parents=True)
        self.check_preflight()

    def test_deps_is_file(self):
        self.deps.write_bytes(b"caller")
        self.check_preflight()

    def test_invalid_manifest(self):
        for key, value in (("version", None), ("characters", "pilot"), ("dependencies", [{}])):
            with self.subTest(key=key):
                self.manifest.write_text(json.dumps(dict(self.original, **{key: value})))
                self.check_preflight()
