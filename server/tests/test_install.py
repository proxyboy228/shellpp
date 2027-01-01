"""Run with python3 -B server/tests/test_install.py. Docker via SHELLPP_TEST_DEPLOY=docker."""

import contextlib
import http.client
import io
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import unittest

SERVER = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SERVER))
import install
from deploy.status import docker


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return str(sock.getsockname()[1])


class Installation(unittest.TestCase):
    def test_release_installer_requires_local_image(self):
        with tempfile.TemporaryDirectory() as temp:
            package = Path(temp) / "package"
            (package / "deploy").mkdir(parents=True)
            shutil.copyfile(SERVER / "install.py", package / "install.py")
            shutil.copyfile(install.TEMPLATES / "status.py", package / "deploy" / "status.py")
            cmd = [sys.executable, "-B", "install.py", "https://sync.example.com",
                   "--recipient", "age1" + 58 * "a", "--dir", str(Path(temp) / "instance")]
            result = subprocess.run(cmd, cwd=package, capture_output=True, timeout=10)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn(b"--image", result.stderr)

    def test_validate_before_docker(self):
        valid = ["https://sync.example.com", "--recipient", "age1" + 58 * "a"]
        for url in ("http://example.org", "https://x/\nADMIN=1", "https://user@host",
                    "https://../x", "https://x:0", "https://x:99999", "https://x:8080"):
            with self.subTest(url=url), self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                install.options([url, *valid[1:]])
        for extra in (["--project", "x\nY=z"], ["--recipient", "private"],
                      ["--subnet", "0.0.0.0/24"], ["--dir", str(SERVER)],
                      ["--image", "x$y"], ["--caddy", "internal", "--listen", "0.0.0.0"]):
            with self.subTest(extra=extra), self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                install.options(valid + extra)
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaises(RuntimeError):
                install.check_new(install.options(valid + ["--dir", folder]))
            public = install.options(valid + ["--dir", folder, "--caddy", "public"])
            install.add_caddy(public, public.subnet[-2])
            self.assertIn("reverse_proxy server:8080", (Path(folder) / "Caddyfile").read_text())
            proxy = json.loads((Path(folder) / "docker-compose.override.yml").read_text())["services"]["caddy"]
            self.assertEqual(["80:80", "443:443"], proxy["ports"])
            self.assertRegex(proxy["image"], r"^caddy:[\w.-]+@sha256:[0-9a-f]{64}$")

    @unittest.skipUnless(os.getenv("SHELLPP_TEST_DEPLOY") == "docker", "needs Docker")
    def test_new_install(self):
        project = "shellpp-install-" + secrets.token_hex(6)
        tools = f"shellpp-backup:{project}"
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "install"
            docker(install.TEMPLATES, "build", "-t", tools, "-f", "backup.Dockerfile", ".")
            # A disposable age identity, passed only over pipes. No key in
            # a command line, log or deployment directory.
            identity = docker(SERVER, "run", "--rm", "--network", "none", "--entrypoint",
                              "sh", tools, "-ec", "age-keygen 2>/dev/null", quiet=True)
            recipient = next(line.split()[-1].decode() for line in identity.splitlines()
                             if line.startswith(b"# public key:"))
            api, https = port(), port()
            cmd = [sys.executable, "-B", str(SERVER / "install.py"), f"https://localhost:{https}",
                   "--recipient", recipient, "--caddy", "internal", "--dir", str(path),
                   "--project", project, "--port", api, "--subnet", f"10.219.{secrets.randbelow(254)}.0/24"]
            if os.getenv("SHELLPP_TEST_INSTALL_IMAGE"):
                cmd.extend(["--image", os.environ["SHELLPP_TEST_INSTALL_IMAGE"]])

            def compose(*args):
                return docker(path, "compose", "-p", project, *args, quiet=True, timeout=90)

            def status():
                return subprocess.run([sys.executable, "-B", "status.py"], cwd=path, timeout=60).returncode

            try:
                subprocess.run(cmd, check=True, timeout=1200)
                self.assertEqual(status(), 0)
                backup = next((path / "backups").glob("*.sql.age"))
                self.assertTrue(backup.read_bytes().startswith(b"age-encryption.org/v1"))
                self.assertTrue(compose("exec", "-T", "server", "shellpp-server", "admin", "user",
                                        "invite", "--uses", "1", "--days", "7").strip())
                ca = compose("exec", "-T", "caddy", "cat", "/data/caddy/pki/authorities/local/root.crt")
                context = ssl.create_default_context(cadata=ca.decode("ascii"))
                for endpoint, expected in (("/readyz", 200), ("/v1/server", 200), ("/metrics", 404)):
                    client = http.client.HTTPSConnection("localhost", int(https), context=context, timeout=10)
                    try:
                        client.request("GET", endpoint)
                        response = client.getresponse()
                        self.assertEqual(response.status, expected)
                        if endpoint == "/v1/server":
                            self.assertEqual(json.loads(response.read())["registration"], "invite")
                    finally:
                        client.close()
                for directory in (path, Path(temp) / "other"):
                    with self.assertRaises(RuntimeError):
                        install.check_new(install.options(cmd[3:] + ["--dir", str(directory)]))
                compose("stop", "backup")
                self.assertEqual(status(), 1)
                # Exercise the exact restore sequence in README.ru.md,
                # checking the very first scheduled backup contains the schema.
                dump = subprocess.run(
                    ["docker", "run", "-i", "--rm", "--network", "none", "-v",
                     f"{backup}:/dump.age:ro", "--entrypoint", "age", tools,
                     "-d", "-i", "-", "/dump.age"],
                    input=identity, stdout=subprocess.PIPE, check=True, timeout=30,
                ).stdout
                self.assertTrue(b"CREATE TABLE public.users " in dump)
                compose("stop", "server")
                pg = ["exec", "-T", "postgres"]
                compose(*pg, "createdb", "-U", "shellpp", "shellpp_restore")
                psql = [*pg, "psql", "-U", "shellpp", "-v", "ON_ERROR_STOP=1"]
                subprocess.run(["docker", "compose", "-p", project, *psql,
                                "--single-transaction", "shellpp_restore"], cwd=path, input=dump,
                               check=True, timeout=30, stdout=subprocess.DEVNULL)
                compose(*psql, "-d", "postgres",
                        "-c", "ALTER DATABASE shellpp RENAME TO shellpp_before_restore",
                        "-c", "ALTER DATABASE shellpp_restore RENAME TO shellpp")
                compose("run", "--rm", "--no-deps", "migrate")
                compose("run", "--rm", "--no-deps", "server", "admin", "restored")
                compose("start", "server", "backup")
                self.assertEqual(status(), 0)
            finally:
                # The random project belongs to this test only.
                if (path / ".env").exists():
                    compose("down", "--volumes", "--timeout", "3")
                tags = [tools] if "--image" in cmd else [tools, f"shellpp-server:{project}"]
                for tag in tags:
                    with contextlib.suppress(subprocess.CalledProcessError):
                        docker(SERVER, "image", "rm", tag, quiet=True)


if __name__ == "__main__":
    unittest.main(verbosity=2)
