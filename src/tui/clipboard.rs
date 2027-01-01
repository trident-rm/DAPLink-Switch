//! Only the system clipboard is acknowledged. An OSC 52 write can be ignored
//! by the terminal, so also offer the user a selectable copy of the path.

#[cfg(unix)]
use std::{
    io,
    process::{Command, Stdio},
};

#[cfg(unix)]
fn write_to(cmd: &mut Command, text: &str) -> io::Result<()> {
    use std::{
        io::Write,
        thread,
        time::{Duration, Instant},
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let result = (|| {
        child.stdin.take().unwrap().write_all(text.as_bytes())?;
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            if let Some(status) = child.try_wait()? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other(status.to_string()))
                };
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(target_os = "linux")]
pub(super) fn system(text: &str) -> Result<(), &'static str> {
    // WSLg exposes the same Wayland/X11 clipboards as a Linux desktop.
    let mut reason = "未找到系统剪贴板工具";
    for (program, args) in [
        ("wl-copy", &["--type", "text/plain;charset=utf-8"][..]),
        ("xclip", &["-selection", "clipboard", "-in"]),
        ("xsel", &["--clipboard", "--input"]),
    ] {
        match write_to(Command::new(program).args(args), text) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) if e.kind() == io::ErrorKind::TimedOut => reason = "系统剪贴板响应超时",
            Err(_) => reason = "系统剪贴板写入失败",
        }
    }
    Err(reason)
}

#[cfg(target_os = "macos")]
pub(super) fn system(text: &str) -> Result<(), &'static str> {
    write_to(
        Command::new("/usr/bin/pbcopy").env("LC_ALL", "en_US.UTF-8"),
        text,
    )
    .map_err(|_| "系统剪贴板写入失败")
}

#[cfg(windows)]
pub(super) fn system(text: &str) -> Result<(), &'static str> {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            Console::GetConsoleWindow,
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
            Ole::CF_UNICODETEXT,
        },
    };
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: the allocation fits the NUL-terminated buffer. Only a successful
    // SetClipboardData transfers ownership to Windows. Close every open handle.
    unsafe {
        let window = GetConsoleWindow();
        if window.is_null() {
            return Err("无法获取控制台窗口");
        }
        let mem = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of_val(wide.as_slice()));
        if mem.is_null() {
            return Err("剪贴板内存不足");
        }
        let dst = GlobalLock(mem).cast::<u16>();
        if dst.is_null() {
            GlobalFree(mem);
            return Err("无法锁定剪贴板内存");
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
        GlobalUnlock(mem);
        if OpenClipboard(window) == 0 {
            GlobalFree(mem);
            return Err("无法打开系统剪贴板");
        }
        let ok = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT.into(), mem).is_null();
        CloseClipboard();
        if !ok {
            GlobalFree(mem);
            return Err("系统剪贴板写入失败");
        }
    }
    Ok(())
}

#[cfg(all(unix, test))]
mod tests {
    use super::*;

    #[test]
    fn helper_receives_exact_text_and_cannot_interpret_the_path() -> std::io::Result<()> {
        use std::process::Command;
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("clipboard");
        let text = "/media/探针 A/'$(echo test)'。";
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "cat > \"$1\"", "test"]).arg(&file);
        write_to(&mut cmd, text)?;
        assert_eq!(std::fs::read_to_string(file)?, text);
        assert!(write_to(&mut Command::new("/usr/bin/false"), text).is_err());
        Ok(())
    }
}
