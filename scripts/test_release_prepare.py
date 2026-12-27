"""Exercise version selection and release notes with a local, synthetic Git history."""

import datetime
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import prepare_release as prep
import release

DAY = datetime.date(2026, 12, 27)


class PreparationTests(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.root = root
        self.previous = release.versions()["Cargo.toml"]
        for name in release.versions():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(release.ROOT / name, root / name)
        self.enterContext(patch.object(release, "ROOT", root))
        self.base = "v" + self.previous
        self.changelog = root / "CHANGELOG.md"
        self.history = f"## {self.previous} (2026-12-01)\n\nAnterior.\n"
        self.changelog.write_text("# Mudanças\n\n" + self.history, encoding="utf-8")
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.name", "Synthetic Test")
        self.git("config", "user.email", "test@example.invalid")
        self.git("config", "commit.gpgsign", "false")
        self.git("config", "tag.gpgsign", "false")
        self.git("add", ".")
        self.commit("feat!: previous release")
        self.git("tag", "-a", self.base, "-m", "Previous release")

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.root, encoding="utf-8")

    def commit(self, message):
        self.git("commit", "-q", "--allow-empty", "-m", message)

    def test_auto_and_manual_increments(self):
        for title, kind in [
            ("fix(api): handle empty responses", "patch"),
            ("docs: update documentation", "patch"),
            ("breaking: a label without an explicit marker", "patch"),
            ("feature without a conventional prefix", "patch"),
            ("feat(web): add filter", "minor"),
            ("fix!: remove option", "major"),
            ("feat(api)!: change payload", "major"),
            ("chore: revise format\n\nBREAKING CHANGE: old files are no longer supported", "major"),
            ("fix: remove option\n\nBREAKING-CHANGE: new syntax", "major"),
        ]:
            with self.subTest(title=title):
                self.git("switch", "--detach", "-q", self.base)
                self.commit(title)
                changes = prep.changes_since(self.base)
                self.assertEqual(prep.next_version("v1.9.10", "auto", changes),
                                 {"patch": "1.9.11", "minor": "1.10.0", "major": "2.0.0"}[kind])
        for kind, expected in (("patch", "1.9.11"), ("minor", "1.10.0"), ("major", "2.0.0")):
            self.assertEqual(prep.next_version("v1.9.10", kind, changes), expected)

    def test_body_examples_do_not_act_as_trailers(self):
        self.commit("docs: explain notes\n\nBREAKING CHANGE: example\nRelease-note: example\n\nEnd of example.")
        tag, section = prep.prepare(self.base, "auto", DAY)
        self.assertEqual(tag, "v" + prep.next_version(self.base, "patch", {}))
        self.assertNotIn("example", section)
        self.assertIn("docs: explain notes", section)

    def test_breaking_footer_wins_over_features_and_fixes(self):
        self.commit("feat: add chart")
        self.commit("fix: correct display\n\nBREAKING CHANGE: incompatible\nRelease-note: Use o novo formato.")
        self.commit("docs: update guide")
        tag, section = prep.prepare(self.base, "auto", DAY)
        self.assertEqual(tag, "v" + prep.next_version(self.base, "major", {}))
        self.assertIn("Use o novo formato.", section)
        self.assertIn("### Mudanças incompatíveis", section)

    def test_preview_preserves_files_and_only_reads_commits_after_release(self):
        self.commit("feat(ui): add a chart\n\nInternal context\n\nRelease-note: Novo gráfico.")
        self.git("tag", "v98.0.0")
        self.commit("fix: handle `empty` rows")
        tag, section = prep.prepare(self.base, "auto", DAY)
        self.assertEqual(tag, "v" + prep.next_version(self.base, "minor", {}))
        self.assertIn("### Novidades", section)
        self.assertIn("Novo gráfico.", section)
        self.assertIn("handle `empty` rows", section)
        self.assertIn("### Correções", section)
        self.assertIn(f"/compare/{self.base}...{tag}", section)
        self.assertNotIn("Internal context", section)
        self.assertNotIn("previous release", section)
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_write_keeps_unpublished_notes_history_and_matches_package(self):
        self.changelog.write_text("# Mudanças\n\n## Não publicado\n\nNota manual.\n\n" + self.history,
                                  encoding="utf-8")
        self.git("add", "CHANGELOG.md")
        self.commit("docs: record release note")
        self.commit("fix: correct spelling")
        tag, section = prep.prepare(self.base, "patch", DAY, write=True)
        self.assertIn("Nota manual.", section)
        self.assertNotIn("## Não publicado", section)
        text = self.changelog.read_text(encoding="utf-8")
        self.assertTrue(text.endswith(self.history))
        self.assertEqual(set(release.versions().values()), {tag[1:]})
        self.assertEqual(set(self.git("diff", "--name-only").splitlines()),
                         set(release.versions()) | {"CHANGELOG.md"})
        notes = self.root / "notes.md"
        release.check(tag, notes)
        self.assertEqual(notes.read_text(encoding="utf-8").strip(), section.split("\n\n", 1)[1])
        with self.assertRaises(SystemExit):
            prep.prepare(self.base, "patch", DAY, write=True)
        self.assertEqual(text, self.changelog.read_text(encoding="utf-8"))

    def test_no_commits_and_existing_tag_are_refused(self):
        with self.assertRaisesRegex(SystemExit, "Não há mudanças"):
            prep.prepare(self.base, "auto", DAY, write=True)
        self.commit("fix: example")
        self.git("tag", "v" + prep.next_version(self.base, "patch", {}))
        with self.assertRaisesRegex(SystemExit, "já existe"):
            prep.prepare(self.base, "auto", DAY, write=True)
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_merge_is_not_counted_twice(self):
        self.git("switch", "-q", "-c", "feature")
        self.commit("fix: new entry")
        self.git("switch", "-q", "main")
        self.git("merge", "--no-ff", "-q", "-m", "feat!: merge entry", "feature")
        tag, section = prep.prepare(self.base, "auto", DAY)
        self.assertEqual(tag, "v" + prep.next_version(self.base, "patch", {}))
        self.assertEqual(section.count("new entry"), 1)
        self.assertNotIn("merge entry", section)

    def test_bad_base_and_uncommitted_work_do_not_change_files(self):
        self.commit("feat: example")
        with self.assertRaisesRegex(SystemExit, "inválida"):
            prep.prepare("--all", "auto", DAY, write=True)
        self.changelog.write_text("# Mudanças\n\nEdição local\n\n" + self.history, encoding="utf-8")
        with self.assertRaisesRegex(SystemExit, "alterações locais"):
            prep.prepare(self.base, "auto", DAY, write=True)
        self.assertEqual(self.git("diff", "--name-only").strip(), "CHANGELOG.md")


if __name__ == "__main__":
    unittest.main()
