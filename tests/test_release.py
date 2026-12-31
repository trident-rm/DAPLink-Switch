import hashlib
import tempfile
import unittest
from pathlib import Path
from zipfile import ZipFile

from scripts.release import check_tag, package


class ReleaseTests(unittest.TestCase):
    def test_only_matching_stable_tags(self):
        check_tag("v0.10.2", "0.10.2")
        for tag, version in [
            ("v1.2.3", "1.2.4"),
            ("1.2.3", "1.2.3"),
            ("v1.2", "1.2"),
            ("v1.02.3", "1.02.3"),
            ("v1.2.3-rc.1", "1.2.3-rc.1"),
            ("v1.2.3+build", "1.2.3+build"),
        ]:
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                check_tag(tag, version)


class PackageTests(unittest.TestCase):
    def setUp(self):
        self.binaries = {
            "windows-x64": {"dap.exe": b"cli"},
            "linux-x64": {"dap": b"x64"},
            "linux-arm64": {"dap": b"arm64"},
            "macos-universal": {"dap": b"universal"},
        }
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.output = self.root / "dist"
        for platform, files in self.binaries.items():
            (self.root / platform).mkdir()
            for name, data in files.items():
                (self.root / platform / name).write_bytes(data)

    def test_portable_archives(self):
        package("v1.2.3", "abc123", self.root, self.output)
        sums = []
        for platform, files in sorted(self.binaries.items()):
            stem = f"daplink-switch-{platform}"
            archive = self.output / f"{stem}.zip"
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            sums.append(f"{digest}  {archive.name}")
            prefix = f"{stem}-1.2.3/"
            with ZipFile(archive) as zip_file:
                self.assertEqual(
                    {
                        name
                        for name in zip_file.namelist()
                        if not name.endswith((".md", ".txt"))
                    },
                    {prefix + name for name in files},
                )
                self.assertEqual(
                    zip_file.read(prefix + "VERSION.txt"), b"v1.2.3\nabc123\n"
                )
                readme = zip_file.read(prefix + "README.md").decode()
                reference = zip_file.read(prefix + "docs/reference.md").decode()
                self.assertIn("v1.2.3", readme)
                self.assertIn("按 S", readme)
                self.assertIn("## 交互界面", reference)
                self.assertNotIn("--demo", readme + reference)
                self.assertTrue(zip_file.read(prefix + "firmware/README.md"))
                self.assertIn("firmware/README.md", readme)
                self.assertIn("热切换", readme)
                self.assertIn("重启", readme)
                self.assertIn("ReplugRequired", reference)
                instructions = {
                    "windows": ["双击 `dap.exe`", r".\dap.exe tui"],
                    "linux": ["WSL 2", "sudo", "卸载失败", "--no-auto-mount"],
                    "macos": ["访达", "弹出配置盘"],
                }
                for system, phrases in instructions.items():
                    for phrase in phrases:
                        self.assertEqual(
                            phrase in readme,
                            platform.startswith(system),
                            (platform, phrase),
                        )
                self.assertIn(
                    b"crates.io",
                    zip_file.read(prefix + "docs/THIRD-PARTY-NOTICES.txt"),
                )
                for name, data in files.items():
                    self.assertEqual(zip_file.read(prefix + name), data)
                    mode = zip_file.getinfo(prefix + name).external_attr >> 16
                    self.assertEqual(mode & 0o777, 0o755)
        self.assertEqual(
            (self.output / "SHA256SUMS.txt").read_text().splitlines(), sums
        )

    def test_empty_linux_binary(self):
        (self.root / "linux-arm64/dap").write_bytes(b"")
        with self.assertRaisesRegex(ValueError, "linux-arm64"):
            package("v1.2.3", "abc123", self.root, self.output)

    def test_missing_windows_cli(self):
        (self.root / "windows-x64/dap.exe").unlink()
        with self.assertRaises(FileNotFoundError):
            package("v1.2.3", "abc123", self.root, self.output)
