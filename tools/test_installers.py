"""Exercise the native installer with local fixtures."""

import hashlib
import io
import os
import platform
import subprocess
import tarfile
import tempfile
import threading
import unittest
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


WINDOWS = os.name == "nt"
ROOT = Path(__file__).resolve().parents[1]
API = "/repos/suspace-lab/openkart/releases/latest"
RELEASES = "/suspace-lab/openkart/releases"
LATEST = RELEASES + "/latest"


class GitHub(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.requests.append(self.path)
        status, location, body = self.server.routes.get(self.path, (404, None, b""))
        self.send_response(status)
        if location:
            self.send_header("Location", location)
        if self.path == API:
            self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class SourceTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.dest = self.root / "install dir"
        self.dest.mkdir()
        self.target = self.dest / ("openkart.exe" if WINDOWS else "openkart")
        self.target.write_bytes(b"original")
        self.env = dict(os.environ, HOME=temp.name, TMPDIR=temp.name, TEMP=temp.name, TMP=temp.name,
                        OPENKART_VERSION="", OPENKART_INSTALL_DIR=str(self.dest),
                        PATH=temp.name + os.pathsep + os.environ["PATH"])

    def run_source(self, *args):
        if WINDOWS:
            command = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass",
                       "-File", str(ROOT / "install.ps1"), "-FromSource"]
            source = None
        else:
            command = ["/bin/sh", "-s", "--", "--from-source"]
            source = (ROOT / "install.sh").read_bytes()
        result = subprocess.run(command + list(args), input=source, env=self.env,
                                cwd=self.root, capture_output=True, timeout=40)
        self.assertFalse(list(self.root.glob("openkart-*/")))
        return result

    def check_error(self, message, *args):
        result = self.run_source(*args)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(message, b" ".join(result.stderr.split()))
        self.assertEqual(self.target.read_bytes(), b"original")

    def test_release_options_conflict(self):
        self.check_error(b"conflicts", "-Version" if WINDOWS else "--version", "v1")
        self.check_error(b"conflicts", "-BaseUrl" if WINDOWS else "--base-url", "mirror")
        self.env["OPENKART_VERSION"] = "v1"
        self.check_error(b"conflicts")

    @unittest.skipIf(WINDOWS, "POSIX command lookup")
    def test_missing_tools(self):
        self.env["PATH"] = str(self.root)
        self.check_error(b"git is required")
        (self.root / "git").symlink_to("/bin/sh")
        self.check_error(b"cargo is required")

    def test_local_clone(self):
        repo = self.root / "repo"

        def git(*args):
            subprocess.run(["git", "-C", str(repo), *args], env=self.env, check=True)

        repo.mkdir()
        git("init", "-q", "-b", "main")
        git("-c", "user.name=test", "-c", "user.email=test@example.org",
            "commit", "-q", "--allow-empty", "-m", "test")
        self.env.update(GIT_CONFIG_COUNT="1", GIT_CONFIG_KEY_0=f"url.{repo.as_uri()}.insteadOf",
                        GIT_CONFIG_VALUE_0="https://github.com/suspace-lab/openkart.git",
                        GIT_ALLOW_PROTOCOL="file")
        if WINDOWS:
            # Stop before the installer can update the user PATH.
            (self.root / "cargo.cmd").write_text("@exit /b 1\n")
        else:
            cargo = self.root / "cargo"
            cargo.write_text("""#!/bin/sh
set -eu
[ -f .git/shallow ]
[ "$*" = "build --release --locked -p openkart-cli -p openkart-direct --bin openkart --bin direct-server --target ${13} --target-dir ../target" ]
mkdir -p "../target/${13}/release"
printf '%s\\n' '#!/bin/sh' 'echo "mock $1"' > "../target/${13}/release/openkart"
cp "../target/${13}/release/openkart" "../target/${13}/release/direct-server"
exit "$BUILD_STATUS"
""")
            cargo.chmod(0o755)
        self.env["BUILD_STATUS"] = "1"
        self.check_error(b"could not build OpenKart")
        if not WINDOWS:
            self.env["BUILD_STATUS"] = "0"
            result = self.run_source("--install-dir", str(self.dest))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(b"Installed mock --version", result.stdout)
            self.assertEqual((self.dest / "direct-server").stat().st_mode & 0o777, 0o755)
            self.assertEqual(self.target.stat().st_mode & 0o777, 0o755)


class InstallerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), GitHub)
        cls.addClassCleanup(cls.server.server_close)
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()
        cls.addClassCleanup(cls.server.shutdown)
        cls.host = f"http://127.0.0.1:{cls.server.server_port}"

    def check_install(self, api=403, page=302, location=RELEASES + "/tag/v1.2",
                      error=None, pinned=""):
        self.server.requests = []
        self.server.routes = {
            API: (api, None, b'{\n  "tag_name": "v2.0"\n}'),
            LATEST: (page, self.host + location if location else None, b""),
        }
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            target = root / ("openkart.exe" if WINDOWS else "openkart")
            target.write_bytes(b"original")
            script = root / ("install.ps1" if WINDOWS else "install.sh")
            source = (ROOT / script.name).read_text(encoding="utf-8")
            for domain in ("https://api.github.com", "https://github.com"):
                source = source.replace(domain, self.host)
            script.write_text(source, encoding="utf-8")
            command = ["sh"]
            if WINDOWS:
                command = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]
            env = dict(os.environ, OPENKART_VERSION=pinned, OPENKART_INSTALL_DIR=directory,
                       NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
            result = subprocess.run(command + [str(script)], env=env, capture_output=True, timeout=40)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(target.read_bytes(), b"original")
            expected = [] if pinned else [API]
            if not pinned and api != 200:
                expected.append(LATEST)
            stderr = b" ".join(result.stderr.split())
            if error:
                self.assertIn(error.encode(), stderr)
            else:
                # Stop at a missing manifest. Never install or change the Windows PATH.
                tag = pinned or ("v2.0" if api == 200 else "v1.2")
                expected.append(f"{RELEASES}/download/{tag}/SHA256SUMS.txt")
                self.assertIn(b"could not download", stderr)
            self.assertEqual(self.server.requests, expected, result.stderr)

    def test_release_preflight(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            if WINDOWS:
                # A real console executable lets PowerShell observe both stdout and exit code.
                source = root / "version.cs"
                source.write_text("""
using System;
public class VersionProbe {
    public static int Main(string[] args) {
        if (args.Length != 1 || args[0] != "--version") return 2;
        Console.WriteLine(Environment.GetEnvironmentVariable("TEST_VERSION"));
        return int.Parse(Environment.GetEnvironmentVariable("TEST_EXIT"));
    }
}
""")
                subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command",
                                "Add-Type -Path version.cs -OutputAssembly probe.exe "
                                "-OutputType ConsoleApplication"], cwd=root, check=True)
                player = (root / "probe.exe").read_bytes()
            else:
                player = b'#!/bin/sh\n[ "$1" = --version ] || exit 2\necho "$TEST_VERSION"\nexit "$TEST_EXIT"\n'

            for mode in ("nonzero", "empty", "checksum", "pair", "legacy"):
                with self.subTest(mode=mode):
                    self.check_archive(root / mode, player, mode)

    def check_archive(self, root, player, mode):
        dest = root / "install dir"
        dest.mkdir(parents=True)
        tmp = root / "temp"
        tmp.mkdir()
        suffix = ".exe" if WINDOWS else ""
        cli = dest / ("openkart" + suffix)
        server = dest / ("direct-server" + suffix)
        cli.write_bytes(b"old CLI")
        server.write_bytes(b"old server")
        programs = {cli.name: player}
        if mode != "legacy":
            programs[server.name] = b"new server"

        stream = io.BytesIO()
        if WINDOWS:
            name = "openkart-v1.2-x86_64-pc-windows-msvc.zip"
            with zipfile.ZipFile(stream, "w") as archive:
                for filename, contents in programs.items():
                    archive.writestr(filename, contents)
            command = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass",
                       "-File", str(ROOT / "install.ps1"), "-NoPath", "-BaseUrl", self.host]
        else:
            target = "x86_64-unknown-linux-gnu"
            if platform.system() == "Darwin":
                arch = "aarch64" if platform.machine() in ("arm64", "aarch64") else "x86_64"
                target = arch + "-apple-darwin"
            prefix = "openkart-v1.2-" + target
            name = prefix + ".tar.gz"
            with tarfile.open(fileobj=stream, mode="w:gz") as archive:
                for filename, contents in programs.items():
                    entry = tarfile.TarInfo(prefix + "/" + filename)
                    entry.size = len(contents)
                    archive.addfile(entry, io.BytesIO(contents))
            command = ["sh", str(ROOT / "install.sh"), "--base-url", self.host]

        data = stream.getvalue()
        digest = "0" * 64 if mode == "checksum" else hashlib.sha256(data).hexdigest()
        self.server.requests = []
        self.server.routes = {
            "/SHA256SUMS.txt": (200, None, f"{digest}  {name}\n".encode()),
            "/" + name: (200, None, data),
        }
        env = dict(os.environ, HOME=str(root), TEMP=str(tmp), TMP=str(tmp), TMPDIR=str(tmp),
                   OPENKART_VERSION="v1.2", OPENKART_INSTALL_DIR=str(dest),
                   TEST_EXIT="127" if mode == "nonzero" else "0",
                   TEST_VERSION="  " if mode == "empty" else "openkart 1.2",
                   NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
        if WINDOWS:
            # Python may inherit PowerShell Core's module path from the CI shell.
            # Let Windows PowerShell discover its own Get-FileHash and Expand-Archive.
            env.pop("PSMODULEPATH", None)
        result = subprocess.run(command, env=env, cwd=root, capture_output=True, timeout=40)
        self.assertEqual(self.server.requests, ["/SHA256SUMS.txt", "/" + name], result.stderr)
        self.assertEqual(set(dest.iterdir()), {cli, server})
        self.assertFalse(list(tmp.glob("openkart-*")))
        if mode in ("pair", "legacy"):
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(cli.read_bytes(), player)
            self.assertEqual(server.read_bytes(), b"new server" if mode == "pair" else b"old server")
        else:
            self.assertEqual((cli.read_bytes(), server.read_bytes()), (b"old CLI", b"old server"))
            self.assertNotEqual(result.returncode, 0)
            message = b"SHA-256 mismatch" if mode == "checksum" else b"could not report"
            self.assertIn(message, b" ".join(result.stderr.split()))

    def test_api_and_pinned_version(self):
        self.check_install(api=200)
        self.check_install(pinned="v3.0-beta.1")

    def test_rate_limit(self):
        self.check_install(api=403)
        self.check_install(api=429, page=307)

    def test_no_stable_release(self):
        self.check_install(api=404, location=RELEASES, error="no stable")
        self.check_install(page=200, location=None, error="HTTP 200")

    def test_fail_closed(self):
        self.check_install(page=500, location=None, error="OPENKART_VERSION")
        self.check_install(location="/another/repo/releases/tag/v1", error="unexpected")
        self.check_install(location=RELEASES + "/tag/v1/extra", error="invalid release tag")
        self.check_install(location=RELEASES + "/tag/v1?query", error="invalid release tag")
        self.check_install(pinned="..", error="invalid release tag")


if __name__ == "__main__":
    unittest.main()
