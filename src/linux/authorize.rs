//! The foreground terminal belongs exclusively to sudo while it authenticates.
use anyhow::{ensure, Context, Result};
use std::{io, process::Command};

pub(crate) fn sudo() -> Result<()> {
    anstream::eprintln!("DAPLink · 自动挂载或卸载配置盘需要 sudo 授权。");
    let status = run(Command::new("/usr/bin/sudo").arg("-v"))?;
    ensure!(status.success(), "sudo 授权失败或已取消。");
    Ok(())
}

fn run(command: &mut Command) -> Result<std::process::ExitStatus> {
    // Ctrl+C should cancel sudo without killing dap and leaving mounts behind.
    // exec resets a caught signal to its default disposition in the child.
    extern "C" fn interrupted(_: libc::c_int) {}
    // SAFETY: both sigaction values are initialized and the handler is a
    // static, async-signal-safe C function. Only the foreground thread changes SIGINT.
    let previous = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = interrupted as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        let mut previous = std::mem::zeroed();
        if libc::sigaction(libc::SIGINT, &action, &mut previous) != 0 {
            return Err(io::Error::last_os_error().into());
        }
        previous
    };
    let status = command.status();
    // SAFETY: previous was filled by the successful sigaction call above.
    if unsafe { libc::sigaction(libc::SIGINT, &previous, std::ptr::null_mut()) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    status.context("无法启动 sudo。")
}
