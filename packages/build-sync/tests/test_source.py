"""Run the setup checks on small checkouts and extracted trees."""

import contextlib
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import source


class SourceTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def git(self, *args):
        return subprocess.check_output(["git", "-C", self.root, *args], text=True).strip()

    def repository(self):
        self.git("init", "-q")
        self.git("config", "user.name", "Example")
        self.git("config", "user.email", "author@example.org")
        self.git("config", "commit.gpgsign", "false")
        self.git("commit", "-qm", "first", "--allow-empty")
        self.git("tag", "--no-sign", "v1")

    def test_release(self):
        """´test:integration:test-release´"""
        self.repository()
        head = self.git("rev-parse", "HEAD")
        facts = dict(source.checkout(self.root, "v1", ""))
        self.assertEqual((facts["commit"], facts["state"]), (head, "clean"))
        for key in ("head", "ref"):
            self.assertTrue(Path(facts[key]).is_file())
        self.git("checkout", "-q", "--detach")
        self.assertNotIn("ref", dict(source.checkout(self.root, "v1", "")))

    def test_wrong_tag(self):
        """´test:integration:test-wrong-tag´"""
        self.repository()
        for tag in ("absent", "v1~0"):
            with self.subTest(tag=tag), self.assertRaisesRegex(SystemExit, "Fetch the release tag"):
                dict(source.checkout(self.root, tag, ""))
        self.git("commit", "-qm", "second", "--allow-empty")
        with self.assertRaisesRegex(SystemExit, "clean checkout HEAD"):
            dict(source.checkout(self.root, "v1", ""))

    def test_dirty_release(self):
        """´test:integration:test-dirty-release´"""
        self.repository()
        (self.root / "extra").touch()
        for staged in (False, True):
            if staged:
                self.git("add", "extra")
            with self.assertRaisesRegex(SystemExit, "clean checkout HEAD"):
                dict(source.checkout(self.root, "v1", ""))

    def test_archive(self):
        """´test:integration:test-archive´"""
        with self.assertRaisesRegex(SystemExit, "tools_source_commit"):
            dict(source.checkout(self.root, "", ""))
        with self.assertRaisesRegex(SystemExit, "clean Git checkout"):
            dict(source.checkout(self.root, "v1", "abc"))
        self.assertEqual(dict(source.checkout(self.root, "", "abc")), {"commit": "abc", "state": "unknown"})

    def test_revision(self):
        """´test:integration:test-revision´"""
        pin = "a" * 40
        manifest = self.root / "Cargo.toml"
        lock = self.root / "Cargo.lock"
        profile = "superloop-publication-profile"
        dependency = ' = { git = "https://example.org/lint", rev = "%s" }\n'
        first = "[workspace.dependencies]\n" + profile + dependency % pin
        manifest.write_text(first.replace(pin, "main"))
        with self.assertRaisesRegex(SystemExit, "full linter commit"):
            source.revision(self.root)
        manifest.write_text(first + "checker" + dependency % ("b" * 40))
        with self.assertRaisesRegex(SystemExit, "same commit"):
            source.revision(self.root)
        manifest.write_text(first)
        package = f'[[package]]\nname = "{profile}"\nsource = "git+https://example.org/lint?rev={pin}#{pin}"\n'
        lock.write_text(package)
        self.assertEqual(source.revision(self.root), pin)
        lock.write_text(package * 2)
        with self.assertRaisesRegex(SystemExit, "resolve once"):
            source.revision(self.root)
        lock.write_text(package + package.replace(profile, "checker").replace("#a", "#b"))
        with self.assertRaisesRegex(SystemExit, "lock sources"):
            source.revision(self.root)

    def test_checker(self):
        """´test:integration:test-checker´"""

        with mock.patch.dict(os.environ, clear=True), self.assertRaisesRegex(SystemExit, "Set SUPERLOOP_LINTER_BINARY"):
            list(source.facts(self.root, "", "abc", "cargo"))
        identity = dict(repository="superloop-lint", source_state="release", source_commit="a")
        source.check_identity({"identity": identity}, "a")
        for key, wrong in (("repository", "another"), ("source_state", "dirty"), ("source_commit", "b")):
            with self.assertRaisesRegex(SystemExit, f"{key}='{wrong}', expected"):
                source.check_identity({"identity": identity | {key: wrong}}, "a")

    def test_paths(self):
        """´test:integration:test-paths´"""
        manifest = self.root / "public-set.toml"
        row = '[[include.rows]]\npattern = "*"\n'
        manifest.write_text(row)
        (self.root / "a:b ").touch()
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            source.emit(source.publication(self.root))
        self.assertIn("include :a:b \n", out.getvalue())
        for count in (0, 2):
            manifest.write_text(row * count)
            with self.assertRaisesRegex(SystemExit, "a:b "):
                list(source.publication(self.root))
        (self.root / "a\nb").touch()
        with self.assertRaisesRegex(SystemExit, r"a\\nb"):
            list(source.publication(self.root))

    def test_cargo_facts(self):
        """´test:integration:test-cargo-facts´"""
        metadata = {
            "target_directory": "/build:here",
            "packages": [{"manifest_path": "/packages/one/Cargo.toml", "version": "2.0.0"}],
        }
        self.assertEqual(list(source.cargo_facts(metadata)), [("target", "/build:here"), ("version", "one:2.0.0")])


if __name__ == "__main__":
    unittest.main()
