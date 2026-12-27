"""Exercise release uploads and publication against a simulated GitHub CLI. No network or credentials."""

import hashlib
import io
import json
import subprocess
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

import release_upload as upload

TAG = "v1.2.3"
COMMIT = "a" * 40
PACKAGE = "pfip-macos-x86_64.tar.gz"


class DraftTests(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.directory = root / "dist"
        self.directory.mkdir()
        for name in upload.PACKAGES:
            (self.directory / name).write_bytes(name.encode())
        sums = "".join(
            f"{hashlib.sha256(name.encode()).hexdigest()}  {name}\n"
            for name in upload.PACKAGES if name != "SHA256SUMS"
        )
        (self.directory / "SHA256SUMS").write_text(sums, encoding="utf-8")
        self.notes = root / "notes.md"
        self.notes.write_text("Notas da versão.\n", encoding="utf-8")
        self.release = {
            "id": 42, "draft": True, "prerelease": False, "tag_name": TAG,
            "name": "PFIP 1.2.3", "body": "Notas da versão.", "assets": [],
        }
        self.publish_calls = 0
        self.commit = COMMIT
        self.exists = True
        self.sent = []
        self.deleted = []
        self.created = 0
        self.lose_creation_response = False
        self.sleep = self.enterContext(patch.object(upload.time, "sleep"))
        self.enterContext(patch.object(upload, "gh", side_effect=self.gh))
        self.enterContext(redirect_stdout(io.StringIO()))

    def add(self, name):
        data = (self.directory / name).read_bytes()
        self.release["assets"].append({
            "id": 100 + len(self.release["assets"]), "name": name, "state": "uploaded",
            "size": len(data), "digest": "sha256:" + hashlib.sha256(data).hexdigest(),
        })

    def gh(self, *args):
        if args == ("api", "repos/{owner}/{repo}/commits/refs%2Ftags%2Fv1.2.3", "--jq", ".sha"):
            return self.commit + "\n"
        if args[:3] == ("api", "--method", "PATCH"):
            self.assertEqual(args[3:], (upload.RELEASES + "/42", "-F", "draft=false"))
            self.assertTrue(self.release["draft"])
            self.assertCountEqual([a["name"] for a in self.release["assets"]], upload.PACKAGES)
            self.publish_calls += 1
            self.publish()
            return json.dumps(self.release)
        if args[:2] == ("api", "--paginate"):
            return json.dumps(self.release) if self.exists else ""
        if args[:2] == ("release", "create"):
            self.assertFalse(self.exists)
            self.assertIn("--draft", args)
            self.assertIn("--verify-tag", args)
            self.assertEqual(args[2], TAG)
            self.exists = True
            self.created += 1
            if self.lose_creation_response:
                raise subprocess.TimeoutExpired("gh", 90)
            return ""
        if args == ("api", upload.RELEASES + "/42"):
            self.assertTrue(self.exists)
            return json.dumps(self.release)
        if args[:3] == ("api", "--method", "DELETE"):
            asset_id = int(args[3].split("/")[-1])
            self.deleted.append(asset_id)
            self.release["assets"] = [a for a in self.release["assets"] if a["id"] != asset_id]
            return ""
        self.assertEqual(args[:3], ("release", "upload", TAG))
        self.assertEqual(len(args), 4)
        name = Path(args[3]).name
        self.sent.append(name)
        self.send(name)
        return ""

    def send(self, name):
        self.add(name)

    def publish(self):
        self.release["draft"] = False

    def run_release(self):
        upload.upload(TAG, self.directory, publish_commit=COMMIT, notes_file=self.notes)

    def test_new_draft_and_completed_rerun(self):
        self.exists = False
        upload.upload(TAG, self.directory)
        upload.upload(TAG, self.directory)
        self.assertEqual(self.created, 1)
        self.assertEqual(self.sent, list(upload.PACKAGES))
        self.assertEqual(self.publish_calls, 0)
        self.assertTrue(self.release["draft"])
        self.sleep.assert_not_called()

    def test_partial_draft_retries_only_the_missing_file(self):
        self.add("SHA256SUMS")

        def send(name):
            if name == PACKAGE and self.sent.count(name) == 1:
                raise subprocess.CalledProcessError(1, "gh", stderr="HTTP 408")
            self.add(name)

        self.send = send
        upload.upload(TAG, self.directory)
        self.assertEqual(self.sent, [*upload.PACKAGES[:-1], PACKAGE])
        self.sleep.assert_called_once_with(5)
        self.assertEqual(self.deleted, [])

    def test_lost_create_and_upload_responses_do_not_duplicate_anything(self):
        self.exists = False
        self.lose_creation_response = True

        def send(name):
            self.add(name)
            raise subprocess.TimeoutExpired("gh", 90)

        self.send = send
        upload.upload(TAG, self.directory)
        upload.upload(TAG, self.directory)
        self.assertEqual(self.created, 1)
        self.assertEqual(self.sent, list(upload.PACKAGES))

    def test_lookup_timeout_does_not_trigger_creation(self):
        with patch.object(upload, "find_release", side_effect=[subprocess.TimeoutExpired("gh", 90), 42]):
            upload.upload(TAG, self.directory)
        self.assertEqual(self.created, 0)
        self.assertEqual(self.sent, list(upload.PACKAGES))
        self.sleep.assert_called_once_with(5)

    def test_timeout_after_success_on_the_last_attempt(self):
        def send(name):
            if name != PACKAGE:
                self.add(name)
                return
            if self.sent.count(name) == 5:
                self.add(name)
            raise subprocess.TimeoutExpired("gh", 90)

        self.send = send
        upload.upload(TAG, self.directory)
        self.assertEqual(self.sent.count(PACKAGE), 5)

    def test_only_empty_starter_is_replaced(self):
        self.release["assets"].append({"id": 7, "name": PACKAGE, "state": "starter", "size": 0})
        upload.upload(TAG, self.directory)
        self.assertEqual(self.deleted, [7])
        self.assertEqual(self.sent, list(upload.PACKAGES))

    def test_uploaded_mismatch_is_never_overwritten(self):
        self.add(PACKAGE)
        self.release["assets"][0]["digest"] = "sha256:" + "0" * 64
        with self.assertRaisesRegex(SystemExit, PACKAGE):
            upload.upload(TAG, self.directory)
        self.assertEqual(self.sent, [])
        self.assertEqual(self.deleted, [])

    def test_published_release_is_untouched(self):
        self.release["draft"] = False
        with self.assertRaisesRegex(SystemExit, "publicada"):
            upload.upload(TAG, self.directory)
        self.assertEqual(self.sent, [])
        self.assertEqual(self.deleted, [])

    def test_publication_during_upload_stops_remaining_writes(self):
        def send(name):
            self.add(name)
            self.release["draft"] = False

        self.send = send
        with self.assertRaisesRegex(SystemExit, "publicad[ao]"):
            upload.upload(TAG, self.directory)
        self.assertEqual(self.sent, [upload.PACKAGES[0]])

    def test_upload_completed_elsewhere_is_skipped(self):
        def send(name):
            self.add(name)
            if name == upload.PACKAGES[0]:
                self.add(PACKAGE)

        self.send = send
        upload.upload(TAG, self.directory)
        self.assertNotIn(PACKAGE, self.sent)

    def test_nonempty_starter_is_never_deleted(self):
        self.release["assets"].append({"id": 7, "name": PACKAGE, "state": "starter", "size": 1})
        with self.assertRaisesRegex(SystemExit, PACKAGE):
            upload.upload(TAG, self.directory)
        self.assertEqual(self.sent, [])
        self.assertEqual(self.deleted, [])

    def test_missing_asset_after_apparent_success_fails_after_five_attempts(self):
        self.send = lambda name: None if name == PACKAGE else self.add(name)
        with self.assertRaisesRegex(SystemExit, "5 tentativas"):
            upload.upload(TAG, self.directory)
        self.assertEqual(self.sent, [*upload.PACKAGES, *([PACKAGE] * 4)])
        self.assertEqual([call.args[0] for call in self.sleep.call_args_list], [5, 10, 20, 40])

    def test_publish_after_all_assets_and_rerun_without_writes(self):
        self.exists = False
        self.run_release()
        self.run_release()
        self.assertFalse(self.release["draft"])
        self.assertEqual(self.sent, list(upload.PACKAGES))
        self.assertEqual(self.publish_calls, 1)
        self.assertEqual(self.created, 1)

    def test_publication_response_lost_after_github_accepted(self):
        def publish():
            self.release["draft"] = False
            raise subprocess.TimeoutExpired("gh", 90)

        self.publish = publish
        self.run_release()
        self.assertEqual(self.publish_calls, 1)
        self.assertEqual(self.sent, list(upload.PACKAGES))

    def test_timeout_before_publication_retries_only_publication(self):
        def publish():
            if self.publish_calls == 1:
                raise subprocess.TimeoutExpired("gh", 90)
            self.release["draft"] = False

        self.publish = publish
        self.run_release()
        self.assertEqual(self.publish_calls, 2)
        self.assertFalse(self.release["draft"])
        self.assertEqual(self.sent, list(upload.PACKAGES))

    def test_publication_requires_confirmation(self):
        self.publish = lambda: None
        with self.assertRaisesRegex(SystemExit, "5 tentativas"):
            self.run_release()
        self.assertTrue(self.release["draft"])
        self.assertEqual(self.publish_calls, 5)
        self.assertEqual(self.sent, list(upload.PACKAGES))

    def test_missing_upload_never_publishes(self):
        self.send = lambda name: None if name == "SHA256SUMS" else self.add(name)
        with self.assertRaisesRegex(SystemExit, "5 tentativas"):
            self.run_release()
        self.assertEqual(self.publish_calls, 0)

    def test_moved_tag_stops_publication_after_last_upload(self):
        def send(name):
            self.add(name)
            if name == "SHA256SUMS":
                self.commit = "b" * 40

        self.send = send
        with self.assertRaisesRegex(SystemExit, "tag"):
            self.run_release()
        self.assertEqual(self.publish_calls, 0)

    def test_edited_draft_cannot_be_published(self):
        for key, value in [("body", "Privado"), ("name", "Outro título"), ("prerelease", True)]:
            with self.subTest(key=key), patch.dict(self.release, {key: value}), self.assertRaises(SystemExit):
                self.run_release()
        self.assertEqual(self.publish_calls, 0)

    def test_published_release_with_missing_files_is_never_modified(self):
        self.release["draft"] = False
        with self.assertRaises(SystemExit):
            self.run_release()
        self.assertEqual(self.sent, [])
        self.assertEqual(self.publish_calls, 0)

    def test_damaged_local_package_fails_before_upload(self):
        (self.directory / PACKAGE).write_bytes(b"damaged")
        with self.assertRaisesRegex(SystemExit, "SHA256SUMS"):
            self.run_release()
        self.assertEqual(self.sent, [])
        self.assertEqual(self.publish_calls, 0)

    def test_changed_notes_after_last_upload_block_publication(self):
        def send(name):
            self.add(name)
            if name == "SHA256SUMS":
                self.release["body"] = "Notas ainda em revisão."

        self.send = send
        with self.assertRaisesRegex(SystemExit, "notas"):
            self.run_release()
        self.assertEqual(self.publish_calls, 0)

    def test_mismatched_post_publication_response_is_not_success(self):
        def publish():
            self.release["draft"] = False
            self.release["assets"].pop()

        self.publish = publish
        with self.assertRaisesRegex(SystemExit, "arquivos diferentes"):
            self.run_release()
        self.assertEqual(self.publish_calls, 1)

    def test_hash_mismatch_prevents_publication(self):
        self.add(PACKAGE)
        self.release["assets"][0]["digest"] = "sha256:" + "0" * 64
        with self.assertRaisesRegex(SystemExit, PACKAGE):
            self.run_release()
        self.assertEqual(self.publish_calls, 0)
        self.assertEqual(self.deleted, [])


if __name__ == "__main__":
    unittest.main()
