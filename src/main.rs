mod cli;
mod config;
mod control;
mod engine;
mod files;
mod profiles;
mod tui;
mod usb;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
compile_error!("Supported platforms: Windows, Linux/WSL, macOS.");

use anyhow::{ensure, Context, Result};
use clap::{ColorChoice, Parser};
use cli::Cli;
use std::{env, ffi::OsString, path::PathBuf, process::ExitCode};

fn data_dir() -> Result<PathBuf> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = PathBuf::from(env::var_os(key).with_context(|| format!("缺少 {key}。"))?);
    ensure!(home.is_absolute(), "{key} 必须是绝对路径。");
    Ok(home.join(".daplink-switch"))
}

fn json_error(message: &str) {
    println!("{}", serde_json::json!({"Ok":false, "Message":message}));
}

fn set_color(color: ColorChoice) {
    match color {
        ColorChoice::Auto => anstream::ColorChoice::Auto,
        ColorChoice::Always => anstream::ColorChoice::Always,
        ColorChoice::Never => anstream::ColorChoice::Never,
    }
    .write_global();
}

// Help, version and invalid invocations return before clap can construct Cli.
// Only recover output preferences here, never a command or a device selector.
fn print_clap(mut error: clap::Error, args: &[OsString], json: bool) -> ExitCode {
    // clap's spelling suggestions also consider options hidden from help.
    use clap::error::{ContextKind, ContextValue};
    if matches!(error.get(ContextKind::SuggestedArg),
        Some(ContextValue::String(flag)) if matches!(flag.as_str(), "--demo" | "--demo-multi"))
    {
        error.remove(ContextKind::SuggestedArg);
    }
    if json && error.use_stderr() {
        json_error(error.to_string().trim_end());
    } else {
        let color = args.iter().enumerate().find_map(|(i, arg)| {
            let arg = arg.to_str()?;
            let value = if arg == "--color" {
                args.get(i + 1)?.to_str()?
            } else {
                arg.strip_prefix("--color=")?
            };
            value.parse().ok()
        });
        set_color(if json {
            ColorChoice::Never
        } else {
            color.unwrap_or_default()
        });
        let _ = error.print();
    }
    ExitCode::from(error.exit_code() as u8)
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let json = args.iter().any(|s| s == "--json");
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(error) => return print_clap(error, &args, json),
    };
    set_color(cli.color);
    match cli.run() {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            let msg = format!("{e:#}");
            if json {
                json_error(&msg);
            } else {
                cli::print_error(&msg);
            }
            ExitCode::from(2)
        }
    }
}
