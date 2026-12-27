"""Split a generated Ring test tree into a track and two pinned leaf packages."""
from contextlib import ExitStack
from hashlib import sha256
import json
from pathlib import Path
from struct import pack
import sys
from tempfile import NamedTemporaryFile, mkdtemp


LEAVES = (("karts", "example.vehicle"), ("characters", "example.rider"))


def digest(root):
    paths = sorted(p for p in root.rglob("*") if p.is_file())
    h = sha256(b"openkart.package/1\0" + pack("<I", len(paths)))
    for path in paths:
        name = path.relative_to(root).as_posix().encode()
        data = path.read_bytes()
        h.update(pack("<I", len(name)) + name + pack("<Q", len(data)) + sha256(data).digest())
    return h.hexdigest()


def require_absent(target):
    if target.exists() or target.is_symlink():
        raise FileExistsError(target)


def preflight(root, manifest, deps):
    sources = [root / kind for kind, _ in LEAVES]
    for directory in (root, manifest.parent, *sources):
        if directory.is_symlink() or not directory.is_dir():
            raise NotADirectoryError(directory)
    if manifest.is_symlink() or not manifest.is_file():
        raise ValueError(f"Expected a regular file: {manifest}")
    if deps.is_symlink() or (deps.exists() and not deps.is_dir()):
        raise NotADirectoryError(deps)
    device = (deps if deps.exists() else root).stat().st_dev
    if any(source.stat().st_dev != device for source in sources):
        raise ValueError("Leaf sources and destination must share a filesystem")
    for _, owner in LEAVES:
        require_absent(deps / owner)

    original = json.loads(manifest.read_bytes())
    if not isinstance(original, dict) or original.get("dependencies") != []:
        raise ValueError("Expected a package with no dependencies")
    for field in ("id", "version"):
        if not isinstance(original.get(field), str) or not original[field].strip():
            raise ValueError(f"Invalid package {field}")
    for field in ("tracks", "karts", "characters"):
        ids = original.get(field)
        if not isinstance(ids, list) or not ids or not all(isinstance(i, str) and i.strip() for i in ids):
            raise ValueError(f"Invalid package {field}")
    return original


def split(root):
    manifest = root / "meta/package.json"
    deps = root / "deps"
    original = preflight(root, manifest, deps)
    track = dict(original, karts=[], characters=[], dependencies=[])
    with ExitStack() as rollback:
        if not deps.exists():
            deps.mkdir()
            rollback.callback(deps.rmdir)

        staged = []
        for kind, owner in LEAVES:
            leaf = Path(mkdtemp(dir=deps))
            rollback.callback(leaf.rmdir)
            meta = leaf / "meta"
            meta.mkdir()
            rollback.callback(meta.rmdir)
            doc = dict(original, id=owner, tracks=[], karts=[], characters=[])
            doc[kind] = original[kind]
            package = meta / "package.json"
            with package.open("x", encoding="utf-8") as output:
                rollback.callback(package.unlink)
                json.dump(doc, output)

            (root / kind).rename(leaf / kind)
            rollback.callback((leaf / kind).rename, root / kind)
            pin = dict(id=owner, version=doc["version"], sha256=digest(leaf))
            track["dependencies"].append(pin)
            staged.append((leaf, deps / owner))

        with NamedTemporaryFile("w", dir=manifest.parent, delete=False, encoding="utf-8") as output:
            pending = Path(output.name)
            rollback.callback(pending.unlink)
            json.dump(track, output)
        pending.chmod(manifest.stat().st_mode)
        for leaf, target in staged:
            leaf.chmod((leaf / "meta").stat().st_mode)
            require_absent(target)
            leaf.rename(target)
            rollback.callback(target.rename, leaf)
        pending.replace(manifest)
        rollback.pop_all()


if __name__ == "__main__":
    split(Path(sys.argv[1]))
