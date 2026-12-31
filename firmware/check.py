"""Execute generated firmware in RAM, never open a USB device."""
import argparse
import hashlib
import json
from pathlib import Path
import struct

import unicorn as uc
from unicorn import riscv_const as rv

from firmware import OUTPUT, PROTOCOL_VERSION
from firmware.build import DIGESTS

END = 0x1ff00
MAGIC = b"\x9dDS1"
REPLY = b"\x9dDS2"
OLD = 0x11223344
NEW = 0x12345678
TOKEN = 0x1234


def load_images(folder):
    manifest = json.loads((folder / "manifest.json").read_text(encoding="utf-8"))
    if manifest["version"] != PROTOCOL_VERSION:
        raise ValueError("unsupported firmware version")
    hashes = manifest["sha256"]
    if (manifest["input_sha256"] != DIGESTS or not isinstance(hashes, dict)
            or hashes.keys() != DIGESTS.keys()):
        raise ValueError("unexpected firmware image set")
    images = {}
    for name, digest in hashes.items():
        data = (folder / name).read_bytes()
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"SHA-256 mismatch: {name}")
        images[name] = data
    if images["V208_IAP_APP.bin"][8192:] != images["V208_APP.bin"]:
        raise ValueError("inconsistent V208 images")
    return {208: (manifest["208"], images["V208_IAP_APP.bin"]),
            305: (manifest["305"], images["V305_APP.bin"])}


def frame(op=1, addr=NEW, token=TOKEN, rate=0x30):
    return MAGIC + bytes([PROTOCOL_VERSION, op, 2, rate]) + struct.pack("<II", addr, token)


class Core:
    def __init__(self, images, chip, hs=False):
        self.fs = chip == 208
        self.syms, self.rom = images[chip]
        self.u = uc.Uc(uc.UC_ARCH_RISCV, uc.UC_MODE_RISCV32)
        self.irq = 0x88
        self.u.mem_map(0, 0x20000, uc.UC_PROT_READ | uc.UC_PROT_EXEC)
        self.u.mem_write(0, self.rom)
        for a, size in ((0x1ffff000, 0x1000), (0x20000000, 0x10000), (0x40000000, 0x30000),
                        (0x50000000, 0x1000), (0xe000e000, 0x2000)):
            self.u.mem_map(a, size, uc.UC_PROT_READ | uc.UC_PROT_WRITE)
        self.u.mem_write(0x20000000, self.rom[0x15d44:0x15e1c] if self.fs
                         else self.rom[0x8f58:0x9020])
        self.conf = 0x2000604c if self.fs else 0x2000010c
        self.state = 0x2000ff80 if self.fs else 0x20007f80
        self.clock = 0x40000c24 if self.fs else 0xe000f008
        self.set('gp', 0x20000880 if self.fs else 0x20000870)
        start = 0xeae2 if self.fs else 0x5c8c
        self.run(start, start + 8)
        assert self.get("sp") == self.state
        self.set("sp", self.state - 0x200)
        # Execute the installed startup call including the state initializer.
        self.run(0xb3fa if self.fs else 0x5620, 0x56f2 if self.fs else 0x25be)
        self.set("sp", self.state - 0x200)
        self.w(self.conf, 0x13002)
        self.w(self.conf+4, OLD)
        if self.fs:
            # Startup has allocated newlib's random state before the main loop.
            self.w(0x200000bc, 0x20007000)
            self.w(0x20007038, 0x20007080)
            # Peripheral base pointers set by the vendor library at 0x125aa.
            for a, v in [(0x20006244, 0x40024300), (0x2000627c, 0x40024200),
                         (0x200062d0, 0x40025000), (0x20006248, 0x40024100)]:
                self.w(a, v)
            self.w(self.conf+20, int(hs), 1)
            self.w(0x20006288, OLD)
            self.w(0x200062b4, OLD)
            self.set("s1", self.conf)
            self.service()
        else:
            self.w(0x200000cc, 1)
        # Full USB callback registration as executed by the original firmware.
        begin, end, table = (0xbc26, 0xbd94, 0x200023c4) if self.fs else (0x5904, 0x5a76, 0x20004654)
        self.run(begin, end)
        assert self.r(table + 0x274, 1) == 5
        assert self.r(self.r(table + 0x234) + 8) == self.syms["control"]

    def get(self, reg):
        return self.u.reg_read(getattr(rv, "UC_RISCV_REG_" + reg.upper()))

    def set(self, reg, value):
        self.u.reg_write(getattr(rv, "UC_RISCV_REG_" + reg.upper()), value & 0xffffffff)

    def r(self, addr, size=4):
        return int.from_bytes(self.u.mem_read(addr, size), "little")

    def w(self, addr, value, size=4):
        self.u.mem_write(addr, (value % (1 << (8*size))).to_bytes(size, "little"))

    def xw(self, v):
        # QingKe V4 XW byte/halfword opcodes share encodings with RV32D.
        if v & 0xe003 in (0x2000, 0x2002, 0xa000, 0xa002):
            reg = "x" + str(8 + (v >> 7 & 7))
            off = (v >> 7 & 0x18) | (v >> 4 & 6)
            off |= (v >> 7 & 32) if v & 2 else (v >> 12 & 1)
            size, store = (2 if v & 2 else 1), v >> 15
        elif v & 0xf803 == 0x8000:
            reg, off = "sp", v >> 7 & 15
            if v & 32:
                off = (off & 14) | ((off & 1) << 4)
            size, store = (2 if v & 32 else 1), v & 64
        else:
            return False
        target = "x" + str(8 + (v >> 2 & 7))
        addr = (self.get(reg) + off) & 0xffffffff
        if store:
            self.w(addr, self.get(target), size)
        else:
            self.set(target, self.r(addr, size))
        return True

    def run(self, start, stop=END, skip=()):
        self.set("pc", start)
        self.set("ra", END)
        for _ in range(65000):
            p = self.get("pc")
            if p == stop:
                return
            if p in skip:
                self.set("pc", self.get("ra"))
                continue
            if self.r(0xe000e048) == 0xbeef0080:
                assert stop == -1, "unexpected reset"
                return
            assert 0 < p < len(self.rom), hex(p)
            ins = self.r(p)
            if ins & 0xfff0707f in (0x80003073, 0x80002073):
                # QingKe interrupt state CSR is not in the stock RV32 model.
                mask = self.get(f"x{ins >> 15 & 31}")
                rd = ins >> 7 & 31
                if rd:
                    self.set(f"x{rd}", self.irq)
                self.irq = self.irq & ~mask if ins & 4096 else self.irq | mask
                self.set("pc", p + 4)
                continue
            if self.xw(self.r(p, 2)):
                self.set("pc", p + 2)
            else:
                try:
                    self.u.emu_start(p, END, count=1)
                except uc.UcError as e:
                    raise RuntimeError(f"CPU at {p:#x}") from e
        raise RuntimeError(f"instruction limit at {p:#x}")

    def control(self, payload=None, request=0xd7):
        # Invoke the real CherryUSB setup dispatcher and its registered callback.
        base = 0x20007200
        setup = struct.pack("<BBHHH", 0x41 if payload else 0xc1, request, 0x5344, 0, 16)
        self.u.mem_write(base, setup)
        self.w(base + 8, base + 32)
        self.w(base + 12, 16)
        if payload:
            self.u.mem_write(base + 32, payload)
        for reg, value in enumerate([0, base, base+8, base+12]):
            self.set(f"a{reg}", value)
        self.run(0x80b0 if self.fs else 0x2944, skip=(0x725a,) if not self.fs else ())
        if not self.get("a0"):
            return None
        return bytes(self.u.mem_read(self.r(base + 8), self.r(base + 12)))

    def service(self, reset=False, skip=()):
        if self.fs:
            self.set('s1', self.conf)
            self.run(0xc252, -1 if reset else 0xc256, skip)
            if not reset:
                assert self.get("a4") == self.r(self.conf+20, 1) and self.get("a5") == 1
        else:
            self.run(0x5b5e, -1 if reset else 0x45f6)

    def recv(self, message):
        buf = 0x20007505
        self.u.mem_write(buf, message)
        self.set("a0", buf)
        self.set("a1", len(message))
        self.set("a2", len(message))
        pc = 0xacfe if self.fs else 0x5254
        self.run(pc, pc+4)

    def queued(self):
        # Drain just one frame as a DMA transport would. The SPI wires,
        # device clocks and host controller are not simulated.
        base = 0x20002c8c if self.fs else 0x200010c8
        off = 0x1c if self.fs else 0xc
        idx = self.r(base + off - 4)
        assert self.r(base + off) == self.r(base + off + 4) + 1
        start = base + (0x1824 if self.fs else 0x24) + idx * 0xc0
        self.w(base + off - 4, (idx+1) % 32)
        self.w(base + off + 4, self.r(base+off))
        return bytes(self.u.mem_read(start, 16))


def spi_exchange(images):
    # Run the stock message encoders and parsers, substituting memory copies
    # only for the DMA transfer. Try both receive alignments of the V208.
    for pad in (b"", b"\x00"):
        radio, bridge = Core(images, 208, True), Core(images, 305)
        radio.run(0x8a78, 0x8c10)
        hello = bytes(radio.u.mem_read(0x20001e38, 21))
        assert hello[:5] == bytes([32, 21, 1, 16, 16])
        bridge.u.mem_write(0x200007a8, hello)
        bridge.set('a0', len(hello))
        bridge.set('a5', 0)
        bridge.run(0x51ec, 0x5190)
        assert bridge.control(frame()) == b""
        bridge.service()
        bridge.run(0x1642)
        msg = pad + bytes(bridge.u.mem_read(0x20000d80, 21))
        assert msg[len(pad)+5:] == frame()
        radio.u.mem_write(0x20001c38, msg)
        radio.w(0x40020000, 0x20)
        radio.w(0x20000148, len(msg))
        radio.w(0x2000015e, 1, 1)
        radio.w(0x40011008, 0x1000)
        radio.run(0xac24, 0xaccc)
        radio.service()
        assert radio.r(0x20002c98) == 0  # no remote DAP forwarding
        assert radio.queued()[5] == 1
    print("PASS: HS startup report and management over SPI framing, both DMA alignments")


def pair(images):
    radio, bridge = Core(images, 208, True), Core(images, 305)
    assert bridge.control(frame()) is None
    bridge.recv(radio.queued())
    assert bridge.control() == REPLY + frame(0, OLD, 0)[4:]
    return radio, bridge


def restart(images):
    fs = Core(images, 208)
    assert fs.control() == REPLY + frame(0, OLD, 0)[4:]
    for data in (bytes(16), frame(99), frame(addr=0), frame(token=0)):
        assert fs.control(data) is None
    assert fs.control(frame()) == b""
    assert fs.control(frame()) is None
    fs.service()
    assert fs.control()[5] == 1
    fs.w(fs.clock, 120000)
    fs.service(True)
    radio, bridge = pair(images)
    assert bridge.control(frame()) == b""
    bridge.service()
    assert bridge.control()[5] == 4
    radio.recv(bridge.queued())
    radio.service()
    bridge.recv(radio.queued())
    assert bridge.control()[5] == 1
    for core, delay in ((radio, 120000), (bridge, 220000)):
        core.w(core.clock, delay-1)
        core.service()
        core.w(core.clock, delay)
        core.service(True)
    _, bridge = pair(images)
    assert bridge.control(frame()) == b""
    bridge.service()
    bridge.w(bridge.clock, 1500001)
    bridge.service()
    assert bridge.control()[5] == 3
    print("PASS: FS and HS USB dispatcher, version handshake, invalid/busy requests, reset order and timeout")


def hot(images):
    for rate in (0, 0x10, 0x20, 0x30):
        radio = Core(images, 208)
        radio.w(radio.conf+1, rate, 1)
        assert radio.control(frame(2, rate=rate)) == b""
        radio.service()
        assert radio.r(0x40024108) == NEW and radio.control()[5:8] == bytes([2, 2, rate])
    for hs in (False, True):
        radio, host = pair(images) if hs else (Core(images, 208), None)
        host = host or radio
        assert host.control(frame(2, rate=0x10)) is None
        assert host.control(frame(2)[:6] + b"\x01" + frame(2)[7:]) is None
        assert host.control(frame(2)[:4] + b"\x01" + frame(2)[5:]) is None
        for idx, target in enumerate([NEW, OLD, NEW]):
            req = frame(2, target, TOKEN+idx)
            radio.w(0x20001ba7, 2, 1)
            radio.w(0x20001988, 24)
            assert host.control(req) == b""
            assert host.control()[5] == 4
            if hs:
                host.service()
                radio.recv(host.queued())
            radio.service()
            # Includes the actual RF RX register write at 0x13196, not just
            # the config copies. MMIO is backed by simulated memory.
            for loc in (radio.conf+4, 0x20006288, 0x200062b4, 0x40024108):
                assert radio.r(loc) == target, hex(loc)
            assert radio.r(0x20001ba7, 1) == 0
            assert radio.r(0x2000198c) == 24
            assert radio.irq == 0x88
            assert sorted(radio.u.mem_read(0x20001bac, 37)) == list(range(37))
            if hs:
                reply = radio.queued()
                host.recv(reply[:12] + bytes(4))
                assert host.control()[5] == 4  # stale token
                host.recv(reply)
            assert host.r(host.conf+4) == target
            assert host.control() == REPLY + req[4:]
            assert not radio.r(0xe000e048) and not host.r(0xe000e048)
        # Exercise native RF_RX "busy" return; both sides must fall back.
        radio.w(0x200061c0, 1)
        assert host.control(frame(2, OLD, 0x4321)) == b""
        if hs:
            host.service()
            radio.recv(host.queued())
        radio.service()
        if hs:
            host.recv(radio.queued())
        assert host.control()[5] == 1
        radio.w(radio.clock, 120000)
        radio.service(True)
        if hs:
            host.w(host.clock, 220000)
            host.service(True)
    print("PASS: repeated FS/HS address changes, RF registers, stale replies, RX failure fallback")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, nargs="?", default=OUTPUT,
                        help="directory containing manifest.json and the images (default: data/)")
    args = parser.parse_args()
    if not __debug__:
        parser.error("run without -O")
    try:
        images = load_images(args.folder)
    except (OSError, ValueError, KeyError) as error:
        parser.error(f"{error}. Run build-fw first and check the output directory.")
    restart(images)
    spi_exchange(images)
    hot(images)


if __name__ == "__main__":
    main()
