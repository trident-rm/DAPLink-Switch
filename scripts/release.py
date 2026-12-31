"""Check the pushed tag and assemble the four portable distributions."""

import argparse
import hashlib
import json
import re
import subprocess
import time
import tomllib
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

PLATFORMS = ("linux-arm64", "linux-x64", "macos-universal", "windows-x64")
NOTICE_PREFIXES = ("license", "notice", "copying", "copyright")


def check_tag(tag: str, version: str) -> None:
    number = r"(?:0|[1-9][0-9]*)"
    if not re.fullmatch(rf"v{number}\.{number}\.{number}", tag):
        raise ValueError(f"Expected a stable vX.Y.Z tag, got {tag!r}")
    if tag != f"v{version}":
        raise ValueError(f"Tag {tag} differs from Cargo.toml package.version {version}")


def third_party_notices() -> str:
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1"]
    )
    crates = json.loads(metadata)["packages"]
    lines = ["Third-party Rust dependencies (Cargo.lock)", ""]
    texts = {}
    for crate in crates:
        if crate["source"] is None:
            continue
        name = crate["name"]
        version = crate["version"]
        label = f"{name} {version}"
        url = f"https://crates.io/crates/{name}/{version}"
        lines.append(f"{label}  {crate['license']}  {url}")
        # Keep the license files shipped by each crate, grouping identical texts.
        for path in sorted(Path(crate["manifest_path"]).parent.iterdir()):
            if path.name.lower().startswith(NOTICE_PREFIXES) and path.is_file():
                text = path.read_text(encoding="utf-8").strip()
                texts.setdefault(text, []).append(label)
    for text, labels in texts.items():
        lines.extend(["", ", ".join(labels), "", text])
    return "\n".join(lines) + "\n"


def package(tag: str, commit: str, artifacts: Path, output: Path) -> None:
    template = Path("scripts/portable.md.in").read_text(encoding="utf-8")
    with Path("scripts/portable.toml").open("rb") as source:
        instructions = tomllib.load(source)
    common = {
        "VERSION.txt": f"{tag}\n{commit}\n",
        "docs/reference.md": Path("docs/reference.md").read_bytes(),
        "firmware/README.md": Path("firmware/README.md").read_bytes(),
        "docs/THIRD-PARTY-NOTICES.txt": third_party_notices(),
    }
    output.mkdir(parents=True, exist_ok=True)
    timestamp = time.localtime()[:6]
    checksums = []
    for platform in PLATFORMS:
        system = platform.split("-", 1)[0]
        windows = system == "windows"
        binary = "dap.exe" if windows else "dap"
        files = common.copy()
        files["README.md"] = template.format(
            tag=tag,
            platform=platform,
            command=r".\dap.exe" if windows else "./dap",
            **instructions[system],
        )
        path = artifacts / platform / binary
        files[binary] = path.read_bytes()
        if not files[binary]:
            raise ValueError(f"Empty binary: {path}")

        stem = f"daplink-switch-{platform}"
        archive = output / f"{stem}.zip"
        with ZipFile(archive, "w") as zip_file:
            for name, data in sorted(files.items()):
                entry = ZipInfo(f"{stem}-{tag[1:]}/{name}", timestamp)
                # GitHub artifacts lose the original executable bits.
                entry.create_system = 3
                entry.external_attr = (0o100755 if name == binary else 0o100644) << 16
                zip_file.writestr(entry, data, compress_type=ZIP_DEFLATED)
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        checksums.append(f"{digest}  {archive.name}\n")
    (output / "SHA256SUMS.txt").write_text("".join(checksums), encoding="ascii")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("check", "package"))
    parser.add_argument("tag")
    args = parser.parse_args()
    with Path("Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["package"]["version"]
    try:
        check_tag(args.tag, version)
        if args.command == "package":
            commit = subprocess.check_output(
                ["git", "rev-parse", "HEAD"], text=True
            ).strip()
            package(args.tag, commit, Path("target/artifacts"), Path("dist"))
    except ValueError as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
