"""Exercise the real terminal on Linux/macOS using only simulated probes."""

import json
import os
import select
import subprocess
import sys
import termios
import time
from contextlib import contextmanager
from pathlib import Path


@contextmanager
def terminal(exe: Path, *args: str, quit_key: bytes = b"q"):
    master, slave = os.openpty()
    try:
        termios.tcsetwinsize(slave, (24, 90))
        original = termios.tcgetattr(slave)
        app = subprocess.Popen(
            [exe, "--color", "never", *args], stdin=slave, stdout=slave, stderr=slave
        )
        try:
            transcript = bytearray()

            def expect(text: str, keys: bytes = b"") -> None:
                if keys:
                    os.write(master, keys)
                deadline = time.monotonic() + 10
                output = bytearray()
                # Table columns expand with the terminal. Match the cells in order.
                while text.encode() not in b" ".join(output.split()):
                    wait = max(0, deadline - time.monotonic())
                    if not select.select([master], [], [], wait)[0]:
                        raise AssertionError(f"Missing {text!r} in {output!r}")
                    chunk = os.read(master, 65536)
                    transcript.extend(chunk)
                    output.extend(chunk)

            yield expect
            os.write(master, quit_key)
            assert app.wait(timeout=5) == 0
            assert termios.tcgetattr(slave) == original, "Terminal mode not restored"
            while select.select([master], [], [], 0)[0]:
                transcript.extend(os.read(master, 65536))
            for mode in (1000, 1003, 1006, 1004):
                prefix = f"\x1b[?{mode}".encode()
                for suffix in (b"h", b"l"):
                    assert (prefix + suffix in transcript) == ("--no-mouse" not in args)
        finally:
            if app.poll() is None:
                app.kill()
                app.wait()
    finally:
        os.close(master)
        os.close(slave)


def mouse(x: int, y: int, button: int = 0) -> bytes:
    # SGR uses one-based coordinates, 35 for motion, 64/65 for wheel up/down.
    return f"\x1b[<{button};{x};{y}M".encode()


def click(x: int, y: int) -> bytes:
    down = mouse(x, y)
    return down + down[:-1] + b"m"


def main(exe: Path) -> None:
    # Even with a real terminal connected, CLI import must never wait for input.
    master, slave = os.openpty()
    try:
        cli = subprocess.run(
            [exe, "sync", "--stdin", "--json"],
            stdin=slave,
            capture_output=True,
            timeout=5,
        )
        assert cli.returncode == 2 and not cli.stderr
        assert "管道" in json.loads(cli.stdout)["Message"]
    finally:
        os.close(master)
        os.close(slave)

    with terminal(exe, "--demo-multi", "tui", quit_key=click(84, 24)) as expect:
        expect("烧录器主机 共 2 台")
        expect("Bus 1-2 当前 未匹配", click(10, 7))
        expect("目标 Trident 1af12ab4", mouse(20, 16, 65))
        expect("目标 Central 375f0497", mouse(20, 16, 65))
        expect("Bus 1-1 当前 Trident", mouse(10, 5, 64))
        expect("目标 Central 375f0497", mouse(10, 5, 65))
        # A click without any intervening motion applies the clicked row.
        expect("已写入并校验 1af12ab7 2M，模式 master", click(20, 18))
        expect("已写入并校验 1af12ab4 500K，模式 usb", click(30, 24))
        expect("等待粘贴", click(63, 24))
        expect("Bus 1-2 当前 未匹配", click(5, 24))
        expect("目标 Trident 1af12ab4", mouse(25, 14, 65))
        # Even after a long hover, Enter must apply the wheel selection.
        expect("Tele 共享 1af12ab7", mouse(20, 18, 35))
        time.sleep(0.25)
        expect("已写入并校验 1af12ab4 2M，模式 master", b"\r")

    with terminal(exe, "--demo", "--no-mouse") as expect:
        expect("Bus 1-1 当前 Trident")
        expect("请先用 ↑↓", click(10, 14) + b"\r")
        expect("目标 Central 375f0497", b"j")

    with terminal(exe, "--demo", "tui") as expect:
        expect("Bus 1-1 当前 Trident 1af12ab4 2M master")
        expect("目标 Central 375f0497 2M master", b"j")
        expect("https://github.com/trident-rm/DAPLink-Switch/issues/1", b"p")
        expect("导入失败，请重新粘贴", b"\x1b[200~q\rus\r\x1b[201~")
        entry = (
            '# qQuUrRsSpP\n[[profiles]]\nid="manual"\nname="粘贴测试"\n'
            'address="01234567"\nrate="keep"\n'
        ).encode()
        expect("手动导入完成", b"\x1b[200~" + entry + b"\x1b[201~")
        expect("粘贴测试", b"\r")
        expect("请先用 ↑↓", b"\r")

        # Terminals without bracketed paste deliver newlines and shortcuts as keys.
        expect("等待粘贴", b"P")
        expect("按 F2 导入", entry.replace(b"01234567", b"11112222"))
        expect("手动导入完成", b"\x1bOQ")
        expect("11112222", b"\r")
        expect("等待粘贴", b"p")
        expect("按 F2 导入", b"q\ru\rs\r")
        expect("1af12ab4 2M", b"\x1b")

    with terminal(exe, "--demo", "tui", "--busid", "1-9") as expect:
        expect("筛选条件匹配 0 台")
        expect("[central]", b"j")
        expect("请先连接设备", b"\r")
        expect("筛选条件匹配 0 台", b"r")

    if sys.platform == "linux":
        with terminal(exe, "--demo", "--no-auto-mount", quit_key=b"\x03") as expect:
            expect("Bus 1-1 当前 Trident 1af12ab4 2M master")
        with terminal(exe, "tui", "--no-auto-mount", "--demo", quit_key=b"\x1b") as expect:
            expect("Bus 1-1 当前 Trident 1af12ab4 2M master")

    # No subcommand should enter the TUI when both streams are terminals.
    with terminal(exe, "--demo-multi") as expect:
        expect("烧录器主机 共 2 台")
        expect("Bus 1-1 当前 Trident 1af12ab4 2M master", b"\t")
        expect("目标 Central 375f0497 2M master", b"\x1b[B")
        expect("Bus 1-2 当前 未匹配 1af12ab4 500K usb", b"\t")
        expect("请先用 ↑↓", b"\r")
        expect("usb → master", b"j")
        expect("已写入并校验 1af12ab4 2M，模式 master", b"\r")
        expect("已写入并校验 1af12ab4 500K，模式 usb", b"u")
        expect("目标 Central 375f0497 2M", b"\t")
        expect("已写入并校验 375f0497 2M", b"\r")
        expect("已写入并校验 1af12ab4 2M", b"u")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
