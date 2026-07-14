import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import maintain


class ManifestTests(unittest.TestCase):
    def test_current_manifest_is_valid_json(self):
        manifest = maintain.load_manifest()
        self.assertEqual(manifest["schema"], 1)
        self.assertEqual(manifest["upstream"]["tag"], "v0.19.0")
        self.assertEqual(
            [layer["id"] for layer in manifest["layers"][:2]],
            ["observer-ordering-v1", "mediated-access-v2"],
        )

    def test_discover_ignores_prereleases_and_drafts(self):
        manifest = maintain.load_manifest()
        payload = [
            {"tag_name": "v0.20.0-rc.1", "prerelease": True, "draft": False},
            {"tag_name": "v0.20.0", "prerelease": False, "draft": False},
            {"tag_name": "v0.21.0", "prerelease": False, "draft": True},
        ]
        with mock.patch.object(maintain, "fetch_releases", return_value=payload):
            result = maintain.discover(manifest, url="unused")
        self.assertEqual(result["latest"]["tag"], "v0.20.0")
        self.assertTrue(result["update_available"])

    def test_version_rejects_non_release_branches(self):
        with self.assertRaises(maintain.MaintenanceError):
            maintain.version("main")

    def test_current_stack_verifies(self):
        result = maintain.verify(maintain.load_manifest(), allow_dirty=True)
        self.assertEqual(result["state"], "green")
        self.assertGreaterEqual(len(result["commits"]), 5)


if __name__ == "__main__":
    unittest.main()
