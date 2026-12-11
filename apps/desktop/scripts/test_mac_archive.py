"""Regression checks for macOS release archive validation."""
from pathlib import Path
import plistlib
import struct
import tempfile
import unittest
import zipfile
from unittest.mock import patch

from mac_archive import CONTENTS, DIRECTORY_LIMIT, NOTICES, validate_archive


class MacArchive(unittest.TestCase):
    def make_archive(self, path, identity, arm_cpu=0x0100000C, notices=NOTICES):
        intel = 0x01000007
        header = struct.pack(">12I", 0xCAFEBABE, 2, intel, 3, 48, 32, 0, arm_cpu, 0, 80, 32, 0)
        slices = b"".join(struct.pack("<8I", 0xFEEDFACF, cpu, 0, 2, 0, 0, 0, 0) for cpu in (intel, arm_cpu))
        with zipfile.ZipFile(path, "w") as archive:
            binary = zipfile.ZipInfo(CONTENTS + "MacOS/zack-desktop")
            binary.create_system = 3
            binary.external_attr = 0o100755 << 16
            archive.writestr(binary, header + slices)
            archive.writestr(CONTENTS + "Info.plist", plistlib.dumps(identity))
            archive.writestr(CONTENTS + "Resources/Zack.icns", b"fixture")
            for name in notices:
                archive.writestr(CONTENTS + "Resources/" + name, b"fixture")
            archive.writestr(CONTENTS + "_CodeSignature/CodeResources", b"fixture")

    def test_accepts_expected_bundle_and_rejects_the_wrong_checkout(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "mac.zip"
            identity = {"ZackCommit": "expected", "ZackUpdateVersion": "0.1.42"}
            self.make_archive(path, identity)
            validate_archive(path, identity)
            with self.assertRaisesRegex(SystemExit, "wrong bundle version, commit or run"):
                validate_archive(path, {**identity, "ZackCommit": "different"})

    def test_rejects_bundle_without_its_notices(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "mac.zip"
            self.make_archive(path, {}, notices=NOTICES[1:])
            with self.assertRaisesRegex(SystemExit, "unexpected bundle members"):
                validate_archive(path, {})

    def test_rejects_archive_with_no_arm64_slice(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "mac.zip"
            self.make_archive(path, {}, arm_cpu=0x01000007)
            with self.assertRaisesRegex(SystemExit, "missing Intel or ARM64 slice"):
                validate_archive(path, {})

    def test_bounds_directory_before_opening_zip(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "mac.zip"
            size = DIRECTORY_LIMIT + 1
            path.write_bytes(bytes(size) + struct.pack("<4s4H2IH", b"PK\x05\x06", 0, 0, 1, 1, size, 0, 0))
            with patch("mac_archive.zipfile.ZipFile") as open_zip:
                with self.assertRaisesRegex(SystemExit, "oversized ZIP directory"):
                    validate_archive(path, {})
                open_zip.assert_not_called()

    def test_rejects_zip64_override_before_opening_zip(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "mac.zip"
            locator = b"PK\x06\x07" + bytes(16)
            path.write_bytes(locator + struct.pack("<4s4H2IH", b"PK\x05\x06", 0, 0, 1, 1, len(locator), 0, 0))
            with patch("mac_archive.zipfile.ZipFile") as open_zip:
                with self.assertRaisesRegex(SystemExit, "ZIP64"):
                    validate_archive(path, {})
                open_zip.assert_not_called()


if __name__ == "__main__":
    unittest.main()
