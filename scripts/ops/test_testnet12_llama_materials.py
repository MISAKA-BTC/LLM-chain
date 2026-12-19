import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import testnet12_llama_materials as check


class Materials(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name) / "model"
        self.data = b"A" * (2**20 + 3)
        self.path.write_bytes(self.data)
        self.sha = hashlib.sha256(self.data).hexdigest()
        self.blake = hashlib.blake2b(self.data, key=b"misaka-palw/tir/container-file/v1").hexdigest()

    def test_archived(self):
        result = check.report()
        self.assertEqual(result["archivedClass"]["declared_file_bytes"], 5079273984)
        self.assertFalse(result["originalFileVerified"])

    def test_source_only(self):
        with patch.object(check, "pins", return_value=(
                dict(bytes=len(self.data), sha256=self.sha), {}, "fixture")):
            result = check.report(gguf=self.path)
        self.assertTrue(result["sourceVerified"])
        for key in ("originalFileVerified", "inventoryRecomputed", "executionVerified", "miningAuthorizationChecked"):
            self.assertFalse(result[key])

    def test_container(self):
        self.assertTrue(check.verify(self.path, len(self.data), self.blake, tir=True))
        self.path.write_bytes(self.data[:-1] + b"B")
        with self.assertRaises(ValueError):
            check.verify(self.path, len(self.data), self.blake, tir=True)

    def test_wrong_length(self):
        with self.assertRaises(ValueError):
            check.verify(self.path, 1, self.sha, tir=False)

    def test_link(self):
        link = self.path.with_suffix(".link")
        link.symlink_to(self.path)
        with self.assertRaises(OSError):
            check.verify(link, len(self.data), self.sha, tir=False)

    def test_inconsistent_archive(self):
        original = check.ARCHIVE.read_text()
        with patch.object(check, "ARCHIVE") as archive:
            archive.read_text.return_value = original.replace("5079273984", "5079273985")
            with self.assertRaisesRegex(ValueError, "inconsistent"):
                check.pins()
