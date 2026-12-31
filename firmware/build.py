"""Build Horco firmware from three matching vendor images without flashing a device."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile

from elftools.elf.elffile import ELFFile

from firmware import OUTPUT, PROTOCOL_VERSION, ROOT

HERE = Path(__file__).resolve().parent
DIGESTS = {
    "V208_APP.bin": "4544d2fc513b899c153d1307d9f490d44b359ba9670d613dbf1a55807dc6aad2",
    "V208_IAP_APP.bin": "0b0af149e1f3490856b700fbf2b904b5816a1338e81bd5b6c5f0205d51342e79",
    "V305_APP.bin": "430fb781d85edddb01a5882883a606f68257f6d4fc71b2dda96b3d124e84bb0d",
}
# Addresses in the MCU's zero-based Flash alias. All replaced calls are 4 bytes.
CALLS = {
    208: {0xb3fa: ("init", 0x56f2), 0xbd84: ("register_usb", 0xdaee),
          0xacfe: ("spi_in", 0x5748), 0xadf2: ("spi_in", 0x5748)},
    305: {0x5620: ("init", 0x25be), 0x5a68: ("register_usb", 0x6b8),
          0x5254: ("spi_in", 0x1df0), 0x5b5e: ("main305", 0x45f6),
          0x2902: ("dap_in", 0x1c9c), 0x4764: ("dap_in", 0x1c9c)},
}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def linker():
    if path := shutil.which("ld.lld"):
        return [path]
    rustc = shutil.which("rustc")
    if rustc:
        sysroot = subprocess.check_output([rustc, "--print", "sysroot"], text=True).strip()
        for tool in (Path(sysroot) / "lib/rustlib").glob("*/bin/rust-lld*"):
            if tool.is_file():
                return [str(tool), "-flavor", "gnu"]
    raise SystemExit("Install LLVM lld or put rustc on PATH")


def jump(pc, target, rd=1):
    off = target - pc
    if off % 2 or not -(1 << 20) <= off < (1 << 20):
        raise ValueError("JAL out of range")
    bits = ((off >> 20 & 1) << 31 | (off >> 1 & 1023) << 21 |
            (off >> 11 & 1) << 20 | (off >> 12 & 255) << 12)
    return struct.pack("<I", bits | (rd << 7) | 0x6f)


def compile_extension(chip, origin, work):
    obj, asm, elf = (work / name for name in ("control.o", "entry.o", "control.elf"))
    flags = ["clang", "--target=riscv32-unknown-elf", "-march=rv32imac_zicsr_zifencei",
             "-mabi=ilp32", "-msmall-data-limit=0", "-mno-relax", "-ffreestanding",
             "-fno-builtin", "-fno-stack-protector", "-Oz", "-Wall", "-Wextra",
             "-Werror", f"-DCHIP={chip}", f"-DVERSION={PROTOCOL_VERSION}", "-c"]
    for src, dst in (("control.c", obj), ("entry.S", asm)):
        subprocess.run([*flags, HERE / src, "-o", dst], check=True)
    script = work / "layout.ld"
    script.write_text(f"""ENTRY(init)
resume208 = 0xc256;
resume_filter = 0x8ace;
SECTIONS {{
  . = {origin};
  .extension : {{ *(.text*) *(.rodata*) }}
  .unsupported : {{ *(.data*) *(.sdata*) *(.bss*) *(.sbss*) }}
  ASSERT(SIZEOF(.unsupported) == 0, "extension must not use vendor static RAM")
}}
""", encoding="ascii")
    subprocess.run([*linker(), "--no-relax", "-T", script, obj, asm, "-o", elf], check=True)
    with elf.open("rb") as file:
        image = ELFFile(file)
        section = image.get_section_by_name(".extension")
        if section["sh_addr"] != origin:
            raise ValueError("extension moved")
        symbols = {s.name: s["st_value"] for s in image.get_section_by_name(".symtab").iter_symbols()
                   if s.name and s["st_info"]["bind"] == "STB_GLOBAL"}
        return section.data(), symbols


def extend(chip, source):
    out = bytearray(source)
    origin = (len(source) + 255) & ~255
    with tempfile.TemporaryDirectory() as tmp:
        code, symbols = compile_extension(chip, origin, Path(tmp))
    out.extend(b"\xff" * (origin - len(out)))
    out.extend(code)
    out.extend(b"\xff" * (-len(out) % 256))
    if len(out) > {208: 0x20000, 305: 0x10000}[chip]:
        raise ValueError("extension would overlap configuration volume")

    def replace(offset, original, new):
        if len(new) != len(original) or out[offset:offset+len(new)] != original:
            raise ValueError(f"invalid instruction or descriptor at {offset:#x}")
        out[offset:offset+len(new)] = new

    for pc, (name, old) in CALLS[chip].items():
        replace(pc, jump(pc, old), jump(pc, symbols[name]))
    if chip == 208:
        replace(0xc252, bytes.fromhex("d8288547"), jump(0xc252, symbols["main208"], 0))
        replace(0x8aca, bytes.fromhex("93073008"), jump(0x8aca, symbols["spi_filter"], 0))
    else:
        # Original addi a0,gp,buf ; c.jal enqueue. Keep both fall-throughs.
        for pc, old, name in ((0x1d80, "138581c1213f", "bulk_in"),
                              (0x1dd2, "138581b5d935", "hid_in")):
            replace(pc, bytes.fromhex(old), jump(pc, symbols[name]) + b"\x01\x00")
    # Reserve 128 bytes above the initial stack. Do not move .data, gp or heap.
    site, offset = {208: (0xeae6, 0x51e), 305: (0x5c90, 0x374)}[chip]
    def sp(imm):
        return struct.pack("<I", (imm << 20) | 0x10113)
    replace(site, sp(offset), sp(offset - 128))
    desc = 0x1566c if chip == 208 else 0x8ae8
    replace(desc + 12, b"\x00\x01", bytes([PROTOCOL_VERSION, 0x41]))
    return bytes(out), symbols


def build(folder, destination):
    inputs = {name: (folder / name).read_bytes() for name in DIGESTS}
    if {k: sha(v) for k, v in inputs.items()} != DIGESTS:
        raise ValueError("unexpected original firmware; refusing to patch")
    if inputs["V208_IAP_APP.bin"][8192:] != inputs["V208_APP.bin"]:
        raise ValueError("inconsistent input images")
    full, s208 = extend(208, inputs["V208_IAP_APP.bin"])
    hs, s305 = extend(305, inputs["V305_APP.bin"])
    if full[:8192] != inputs["V208_IAP_APP.bin"][:8192]:
        raise ValueError("IAP must be unchanged")
    images = {"V208_IAP_APP.bin": full, "V208_APP.bin": full[8192:], "V305_APP.bin": hs}
    target = destination.resolve()
    if any((target / name).resolve() == (folder / name).resolve() for name in inputs):
        raise ValueError("never overwrite original images")
    target.mkdir(parents=True, exist_ok=True)
    for name, data in images.items():
        with tempfile.NamedTemporaryFile(dir=target, delete=False) as file:
            file.write(data)
        Path(file.name).replace(target / name)
    report = {"version": PROTOCOL_VERSION, "input_sha256": DIGESTS,
              "sha256": {k: sha(v) for k, v in images.items()}, "208": s208, "305": s305}
    (target / "manifest.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, default=ROOT / "refrence" / "固件",
                        help="vendor images (default: refrence/固件/)")
    parser.add_argument("--out", type=Path, default=OUTPUT,
                        help="output directory (default: data/)")
    args = parser.parse_args()
    try:
        report = build(args.input, args.out)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(f"Built firmware in {args.out}")
    for name, digest in report["sha256"].items():
        print(f"{digest}  {name}")


if __name__ == "__main__":
    main()
