"""The release only changes the PFIP version, including local Cargo.lock entries."""

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import release


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.object(release, "ROOT", self.root))
        self.cargo = self.root / "Cargo.toml"
        self.lock = self.root / "Cargo.lock"
        self.gleam = self.root / "web/gleam.toml"
        self.claude = self.root / "plugins/pfip/.claude-plugin/plugin.json"
        self.codex = self.root / "plugins/pfip-codex/pfip/.codex-plugin/plugin.json"
        self.original = {
            self.cargo: (
                b'[workspace]\nmembers = ["crates/pfip-cli", "crates/pfip-http"]\n'
                b'[workspace.package]\nversion = "0.1.0" # PFIP\n'
                b'[workspace.dependencies]\nferrous_db = "=0.1.0"\n'
            ),
            self.lock: (
                b'version = 4\n\n'
                b'[[package]]\nname = "pfip-cli"\nversion = "0.1.0"\n'
                b'[[package]]\nname = "ferrous_db"\nversion = "0.1.0"\nsource = "registry+test"\n'
                b'[[package]]\nname = "pfip-http"\nversion = "0.1.0"\n'
                b'[[package]]\nname = "pfip-external"\nversion = "0.1.0"\nsource = "registry+test"\n'
            ),
            self.gleam: b'name = "pfip_web"\r\nversion = "0.1.0"\r\n[dependencies]\r\nexample = "0.1.0"\r\n',
            self.claude: b'{"name":"pfip","version":"0.1.0","extra":"0.1.0"}',
            self.codex: b'{\n  "version": "0.1.0",\n  "name": "pfip"\n}\n',
        }
        for path, data in self.original.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)

    def test_only_project_versions_change_and_nothing_is_written(self):
        updates = release.manifest_updates("0.1.0", "1.0.0")
        self.assertEqual({path: path.read_bytes() for path in self.original}, self.original)
        expected = {path: data.replace(b"0.1.0", b"1.0.0", 1) for path, data in self.original.items()}
        expected[self.lock] = expected[self.lock].replace(
            b'"pfip-http"\nversion = "0.1.0"', b'"pfip-http"\nversion = "1.0.0"'
        )
        self.assertEqual(updates, expected)
        for path, data in updates.items():
            path.write_bytes(data)
        self.assertEqual(set(release.versions().values()), {"1.0.0"})

    def test_refuses_to_edit_a_nested_plugin_version(self):
        data = b'{"dependency":{"version":"0.1.0"},"version":"0.1.0"}'
        self.codex.write_bytes(data)
        with self.assertRaisesRegex(SystemExit, "outros campos"):
            release.manifest_updates("0.1.0", "0.2.0")
        self.assertEqual(self.codex.read_bytes(), data)

    def test_base_version_must_match(self):
        with self.assertRaises(SystemExit):
            release.manifest_updates("0.0.9", "0.1.1")

    def test_inconsistent_files_fail_both_check_and_prepare(self):
        for path, data in self.original.items():
            with self.subTest(path=path):
                path.write_bytes(data.replace(b"0.1.0", b"9.9.9", 1))
                with self.assertRaises(SystemExit):
                    release.check(None, None)
                with self.assertRaises(SystemExit):
                    release.manifest_updates("0.1.0", "0.2.0")
                path.write_bytes(data)

    def test_every_member_must_appear_once_in_lockfile(self):
        for name in (b"pfip-missing", b"pfip-cli", b"foreign"):
            with self.subTest(name=name):
                self.lock.write_bytes(self.original[self.lock].replace(b"pfip-http", name))
                with self.assertRaisesRegex(SystemExit, "Cargo.lock"):
                    release.check(None, None)


if __name__ == "__main__":
    unittest.main()
