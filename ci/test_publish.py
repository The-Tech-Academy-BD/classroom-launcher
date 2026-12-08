"""Verify that draft promotion fails closed around GitHub writes."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import publish


TAG = "v0.1.1"
COMMIT = "a" * 40
REF = f"refs/tags/{TAG}"
REPO = "example/classroom"


class PublishTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.dist = Path(self.directory.name)
        self.notes = self.dist / "notes.md"
        self.notes.write_text("Native release notes", encoding="utf-8")
        assets = self.dist / "assets"
        assets.mkdir()
        self.dist = assets
        for variant in publish.VARIANTS:
            path = self.dist / f"TTA-Classroom-0.1.1-{variant}.zip"
            with zipfile.ZipFile(path, "w") as archive:
                archive.writestr("README.txt", variant)
        self.env = patch.dict(os.environ, {"GITHUB_REPOSITORY": REPO, "GITHUB_EVENT_NAME": "push"})
        self.env.start()
        self.addCleanup(self.env.stop)

    def test_checksummed_exact_assets(self):
        hashes = publish.verify_archives(self.dist, TAG)
        sums = self.dist / "SHA256SUMS.txt"
        self.assertEqual(hashes.pop(sums.name), publish.digest(sums))
        self.assertEqual(dict(line.split()[::-1] for line in sums.read_text().splitlines()), hashes)

    def test_wrong_asset_sets_are_denied(self):
        root = self.dist / "TTA-Classroom-0.1.1-windows-x64.zip"
        root.rename(self.dist / "unexpected.zip")
        with self.assertRaisesRegex(ValueError, "Unexpected downloads"):
            publish.verify_archives(self.dist, TAG)

    def test_duplicate_draft_is_denied_before_any_tag_or_asset_write(self):
        with patch.object(publish, "validate_source", return_value=(TAG, COMMIT, self.notes)), \
             patch.object(publish, "api", return_value=[[], [{"tag_name": TAG, "draft": True}]]) as api, \
             patch.object(publish, "verify_tag") as tag:
            with self.assertRaisesRegex(ValueError, "already has a release or draft"):
                publish.publish(self.dist)
            tag.assert_not_called()
            api.assert_called_once_with(f"repos/{REPO}/releases?per_page=100", paginate=True)

    def test_source_validation_accepts_only_pinned_main_dispatch_or_matching_tag(self):
        matching_tag = f"v{publish.version()}"
        for event, ref, sha, accepted in (
            ("workflow_dispatch", "refs/heads/main", COMMIT, True),
            ("push", f"refs/tags/{matching_tag}", COMMIT, True),
            ("workflow_dispatch", "refs/heads/unreviewed", COMMIT, False),
            ("push", "refs/tags/v90.90.90", COMMIT, False),
            ("workflow_dispatch", "refs/heads/main", "b" * 40, False),
        ):
            with self.subTest(event=event, ref=ref, sha=sha), patch.dict(os.environ, {
                "GITHUB_SHA": sha, "GITHUB_EVENT_NAME": event, "GITHUB_REF": ref,
            }), patch.object(publish, "command", return_value=COMMIT):
                if accepted:
                    self.assertEqual(publish.validate_source()[:2], (matching_tag, COMMIT))
                else:
                    with self.assertRaises(ValueError):
                        publish.validate_source()

    def test_tag_push_checks_peeled_commit(self):
        with patch.object(publish, "command", return_value=f"{'f' * 40}\t{REF}\n{COMMIT}\t{REF}^{{}}"), \
             patch.object(publish, "api") as api:
            publish.verify_tag(REPO, TAG, COMMIT)
            api.assert_not_called()

    def test_existing_moved_tag_is_never_overwritten(self):
        with patch.object(publish, "command", return_value=f"{'f' * 40}\t{REF}"), \
             patch.object(publish, "api") as api:
            with self.assertRaisesRegex(ValueError, "differs from the built commit"):
                publish.verify_tag(REPO, TAG, COMMIT, create=True)
            api.assert_not_called()

    def test_dispatch_tag_race_accepts_only_expected_commit(self):
        for winner in (COMMIT, "c" * 40):
            with self.subTest(winner=winner), \
                 patch.object(publish, "command", side_effect=["", f"{winner}\t{REF}"]), \
                 patch.object(publish, "api", side_effect=subprocess.CalledProcessError(1, "gh")) as api:
                if winner == COMMIT:
                    publish.verify_tag(REPO, TAG, COMMIT, create=True)
                else:
                    with self.assertRaisesRegex(ValueError, "differs from the built commit"):
                        publish.verify_tag(REPO, TAG, COMMIT, create=True)
                api.assert_called_once_with(
                    f"repos/{REPO}/git/refs", method="POST", payload={"ref": REF, "sha": COMMIT},
                )

    def test_failed_upload_does_not_publish(self):
        with patch.object(publish, "validate_source", return_value=(TAG, COMMIT, self.notes)), \
             patch.object(publish, "verify_tag"), \
             patch.object(publish, "api", side_effect=[[], [], {"id": 1, "draft": True, "tag_name": TAG}]) as api, \
             patch.object(publish, "upload", side_effect=OSError("upload failed")):
            with self.assertRaisesRegex(OSError, "upload failed"):
                publish.publish(self.dist)
            self.assertEqual([call.kwargs.get("method") for call in api.call_args_list], [None, None, "POST"])

    def test_publishes_only_after_all_five_assets_and_second_tag_check(self):
        draft = {"id": 1, "draft": True, "prerelease": True, "tag_name": TAG}
        live = {**draft, "draft": False, "html_url": "https://example.invalid/release"}
        with patch.object(publish, "validate_source", return_value=(TAG, COMMIT, self.notes)), \
             patch.object(publish, "verify_tag") as tag, \
             patch.object(publish, "verify_uploaded_assets") as verify, \
             patch.object(publish, "api", side_effect=[[], [], draft, [[draft]], draft, live]) as api, \
             patch.object(publish, "upload") as upload:
            publish.publish(self.dist)
            self.assertEqual(upload.call_count, 5)
            self.assertEqual(tag.call_count, 2)
            verify.assert_called_once()
            api.assert_called_with(f"repos/{REPO}/releases/1", method="PATCH",
                                   payload={"draft": False, "prerelease": True, "make_latest": "false"})

    def test_new_competing_draft_is_denied_at_promotion(self):
        draft = {"id": 1, "draft": True, "prerelease": True, "tag_name": TAG}
        competing = {**draft, "id": 2}
        with patch.object(publish, "validate_source", return_value=(TAG, COMMIT, self.notes)), \
             patch.object(publish, "verify_tag"), \
             patch.object(publish, "verify_uploaded_assets"), \
             patch.object(publish, "api", side_effect=[[], [], draft, [[draft, competing]]]) as api, \
             patch.object(publish, "upload"):
            with self.assertRaisesRegex(ValueError, "already has a release or draft"):
                publish.publish(self.dist)
            self.assertNotIn("PATCH", [call.kwargs.get("method") for call in api.call_args_list])

    def test_digest_readback_includes_checksum_file(self):
        checksums = publish.verify_archives(self.dist, TAG)
        assets = [
            {"name": name, "state": "uploaded", "digest": f"sha256:{digest}"}
            for name, digest in checksums.items()
        ]
        with patch.object(publish, "api", return_value=assets):
            publish.verify_uploaded_assets(REPO, 1, checksums)
            assets[-1]["digest"] = "sha256:bad"
            with self.assertRaisesRegex(ValueError, "asset names or digests"):
                publish.verify_uploaded_assets(REPO, 1, checksums)


if __name__ == "__main__":
    unittest.main()
