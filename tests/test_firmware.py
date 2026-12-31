"""Exercise the installed commands without vendor binaries or a probe."""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from firmware import PROTOCOL_VERSION, ROOT, build, check


class FirmwareTests(unittest.TestCase):
    def test_commands_are_installed_and_help_needs_no_images(self):
        for name in ("build-fw", "check-fw"):
            with self.subTest(name=name):
                result = subprocess.run([name, "--help"], capture_output=True, check=True)
                self.assertIn(b"data/", result.stdout)

    def test_default_paths(self):
        with (
            patch("sys.argv", ["build-fw"]),
            patch.object(build, "build") as generate,
            patch("sys.stdout"),
        ):
            build.main()
            generate.assert_called_once_with(ROOT / "refrence" / "固件", ROOT / "data")
        with patch("sys.argv", ["check-fw"]), patch.object(check, "load_images") as load:
            load.side_effect = FileNotFoundError("missing manifest")
            with patch("sys.stderr"), self.assertRaises(SystemExit) as failure:
                check.main()
            self.assertNotEqual(failure.exception.code, 0)
            load.assert_called_once_with(ROOT / "data")

    def test_reject_incompatible_or_damaged_images_before_emulation(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        manifest = root / "manifest.json"
        manifest.write_text(json.dumps({"version": PROTOCOL_VERSION - 1}))
        with self.assertRaisesRegex(ValueError, "unsupported firmware version"):
            check.load_images(root)

        manifest.write_text(json.dumps({
            "version": PROTOCOL_VERSION,
            "input_sha256": build.DIGESTS,
            "sha256": build.DIGESTS,
        }))
        (root / "V208_APP.bin").write_bytes(b"damaged")
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            check.load_images(root)
